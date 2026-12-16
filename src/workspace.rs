//! A canvas workspace: the Lua document plus the Rust services it drives.
//!
//! Threads: the UI thread applies messages to Lua and reads snapshots. File
//! writes go to the object store's writer thread. Starlark runs, including
//! reading their inputs from storage, happen on the worker pool; the UI
//! thread only queues them and applies finished results in `poll`.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::app::{Msg, RenderSnapshot, RunOutput, RunResult};
use crate::canonical::Sha256Hash;
use crate::cas::BlockPayload;
use crate::content::content_from_payload;
use crate::lua::{LuaStateEngine, RunRequest};
use crate::runtime::{ExecutionJob, ExecutionOutcome, InputTable, OutputTarget, StarlarkWorker};
use crate::store::ObjectStore;

const STARLARK_WORKERS: usize = 2;

pub struct Workspace {
    // Field order is drop order: Lua releases its store handle first, then
    // the workers stop, then the store finishes its queued writes.
    lua: LuaStateEngine,
    worker: StarlarkWorker,
    store: Arc<ObjectStore>,
    /// Worker request id -> Code block id, for runs still in flight.
    running: HashMap<u64, u64>,
}

impl Workspace {
    /// Open a workspace whose objects live in `root/.objects/`.
    pub fn open(root: impl AsRef<Path>) -> Result<Self, String> {
        let store = Arc::new(
            ObjectStore::open(root).map_err(|error| format!("could not open .objects: {error}"))?,
        );
        let lua = LuaStateEngine::new(Arc::clone(&store)).map_err(|error| error.to_string())?;
        let worker = StarlarkWorker::new(store.cas(), STARLARK_WORKERS);
        Ok(Self {
            lua,
            worker,
            store,
            running: HashMap::new(),
        })
    }

    /// Apply UI messages, then queue any runs they requested.
    pub fn apply(&mut self, messages: &[Msg]) -> Result<(), String> {
        self.lua
            .apply_messages(messages)
            .map_err(|error| error.to_string())?;
        self.dispatch_runs()
    }

    /// Apply runs that have finished. Never blocks.
    pub fn poll(&mut self) -> Result<(), String> {
        let mut finished = Vec::new();
        loop {
            match self.worker.try_recv() {
                Ok(Some(outcome)) => finished.extend(self.finish(outcome)),
                Ok(None) => break,
                Err(_) => {
                    let stopped = self.fail_all_running("the Starlark workers stopped");
                    self.apply_results(stopped)?;
                    return Err("the Starlark workers stopped".into());
                }
            }
        }
        self.apply_results(finished)
    }

    /// Block until every run in flight has finished (for tests and tools).
    pub fn wait_for_runs(&mut self, timeout: Duration) -> Result<(), String> {
        while !self.running.is_empty() {
            let outcome = self
                .worker
                .recv_timeout(timeout)
                .map_err(|_| "timed out waiting for a Starlark run".to_owned())?;
            let finished = self.finish(outcome);
            self.apply_results(finished.into_iter().collect())?;
        }
        Ok(())
    }

    /// Whether any run is still in flight.
    pub fn is_running(&self) -> bool {
        !self.running.is_empty()
    }

    pub fn snapshot(&self) -> Result<RenderSnapshot, String> {
        self.lua.snapshot().map_err(|error| error.to_string())
    }

    /// Errors from background file writes since the last call.
    pub fn take_store_errors(&self) -> Vec<String> {
        self.store.take_errors()
    }

    /// Block until every committed object is on disk.
    pub fn flush(&self) {
        self.store.flush();
    }

    fn dispatch_runs(&mut self) -> Result<(), String> {
        let requests = self
            .lua
            .take_run_requests()
            .map_err(|error| error.to_string())?;
        let mut refused = Vec::new();
        for request in requests {
            let code_id = request.code_id;
            let store = Arc::clone(&self.store);
            match self
                .worker
                .submit_with(move || prepare_job(&store, request))
            {
                Ok(request_id) => {
                    self.running.insert(request_id, code_id);
                }
                Err(_) => refused.push(failed_run(code_id, "the Starlark workers stopped")),
            }
        }
        self.apply_results(refused)
    }

    fn finish(&mut self, outcome: ExecutionOutcome) -> Option<RunResult> {
        let code_id = self.running.remove(&outcome.request_id)?;
        Some(RunResult {
            code_id,
            error: outcome.error,
            cache_hit: outcome.cache_hit,
            outputs: outcome
                .outputs
                .into_values()
                .map(|output| RunOutput {
                    uuid: output.uuid.to_string(),
                    sha256: output.sha256.as_hex().to_owned(),
                    content: content_from_payload(&output.payload),
                })
                .collect(),
        })
    }

    fn fail_all_running(&mut self, error: &str) -> Vec<RunResult> {
        self.running
            .drain()
            .map(|(_, code_id)| failed_run(code_id, error))
            .collect()
    }

    fn apply_results(&mut self, results: Vec<RunResult>) -> Result<(), String> {
        if results.is_empty() {
            return Ok(());
        }
        let messages: Vec<Msg> = results.into_iter().map(Msg::RunFinished).collect();
        self.lua
            .apply_messages(&messages)
            .map_err(|error| error.to_string())
    }
}

fn failed_run(code_id: u64, error: &str) -> RunResult {
    RunResult {
        code_id,
        error: Some(error.to_owned()),
        cache_hit: false,
        outputs: Vec::new(),
    }
}

/// Runs on a worker thread: read the committed code and input tables and
/// assemble the job.
fn prepare_job(store: &ObjectStore, request: RunRequest) -> Result<ExecutionJob, String> {
    let code_sha = request
        .code_sha256
        .ok_or("this Code block has no committed source yet")?;
    let BlockPayload::Code { source, .. } = store.read(&parse_hash(&code_sha)?)?.payload else {
        return Err("the committed object for this Code block is not code".into());
    };

    let mut inputs = BTreeMap::new();
    for input in request.inputs {
        let sha = input
            .head_sha256
            .ok_or_else(|| format!("input '{}' has no committed table", input.binding))?;
        let payload = store.read(&parse_hash(&sha)?)?.payload;
        let table = InputTable::new(payload)
            .map_err(|error| format!("input '{}': {error}", input.binding))?;
        inputs.insert(input.binding, table);
    }

    let mut targets = BTreeMap::new();
    for target in request.targets {
        let parent_sha256 = target.head_sha256.as_deref().map(parse_hash).transpose()?;
        targets.insert(
            target.binding,
            OutputTarget {
                uuid: target.uuid,
                parent_sha256,
            },
        );
    }
    ExecutionJob::new(source, inputs, targets)
}

fn parse_hash(hex: &str) -> Result<Sha256Hash, String> {
    hex.parse()
        .map_err(|error| format!("bad object hash '{hex}': {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{BlockContent, CanvasBlock, RunStatus, TableData};
    use crate::cas::{BlockKind, TableCell};
    use crate::manifest::BlockRole;
    use crate::test_support::TempWorkspace;

    const WAIT: Duration = Duration::from_secs(10);
    const SEEDED_TABLE: u64 = 3;
    const LINE_TOTALS: &str = "def transform(inputs):\n    rows = []\n    for row in inputs.table_3.rows:\n        rows.append([row[\"sku\"], row[\"qty\"] * row[\"price\"]])\n    return table(columns=[\"sku\", \"total\"], rows=rows)";

    /// Fields drop in order: the workspace finishes writing before its
    /// folder is removed.
    struct Harness {
        workspace: Workspace,
        folder: TempWorkspace,
    }

    impl Harness {
        fn new() -> Self {
            let folder = TempWorkspace::new();
            let workspace = Workspace::open(folder.path()).unwrap();
            Self { workspace, folder }
        }

        fn apply(&mut self, messages: Vec<Msg>) {
            self.workspace.apply(&messages).unwrap();
        }

        fn block(&self, id: u64) -> CanvasBlock {
            self.workspace
                .snapshot()
                .unwrap()
                .blocks
                .into_iter()
                .find(|block| block.id == id)
                .unwrap()
        }

        fn add_code(&mut self, source: &str) -> u64 {
            self.apply(vec![Msg::AddBlock(BlockKind::Code)]);
            let id = self
                .workspace
                .snapshot()
                .unwrap()
                .blocks
                .iter()
                .map(|b| b.id)
                .max()
                .unwrap();
            self.commit(id, BlockContent::Code(source.into()));
            id
        }

        fn commit(&mut self, id: u64, content: BlockContent) {
            self.apply(vec![
                Msg::BeginEdit(id),
                Msg::SetDraft { id, content },
                Msg::CommitEdit(id),
            ]);
        }

        fn run(&mut self, id: u64) {
            self.apply(vec![Msg::RunCode(id)]);
            self.workspace.wait_for_runs(WAIT).unwrap();
        }

        fn object(&self, hash: &str) -> crate::cas::CasObject {
            self.workspace.store.read(&hash.parse().unwrap()).unwrap()
        }
    }

    #[test]
    fn every_block_starts_with_a_committed_root_revision() {
        let harness = Harness::new();
        harness.workspace.flush();
        let snapshot = harness.workspace.snapshot().unwrap();
        assert_eq!(snapshot.blocks.len(), 3);
        for block in &snapshot.blocks {
            let object = harness.object(block.head_sha256.as_deref().unwrap());
            assert_eq!(object.parent_sha256, None);
        }
        assert_eq!(harness.folder.object_count(), 3);
    }

    #[test]
    fn commit_writes_a_child_revision_and_discard_writes_nothing() {
        let mut harness = Harness::new();
        let before = harness.block(2).head_sha256.unwrap();

        harness.apply(vec![
            Msg::BeginEdit(2),
            Msg::SetDraft {
                id: 2,
                content: BlockContent::Text("thrown away".into()),
            },
            Msg::DiscardEdit(2),
        ]);
        harness.workspace.flush();
        assert_eq!(harness.block(2).head_sha256.unwrap(), before);
        assert_eq!(harness.folder.object_count(), 3);

        harness.commit(2, BlockContent::Text("kept".into()));
        let after = harness.block(2).head_sha256.unwrap();
        assert_ne!(after, before);
        harness.workspace.flush();
        let object = harness
            .workspace
            .store
            .cas()
            .read(&after.parse().unwrap())
            .unwrap();
        assert_eq!(object.parent_sha256.unwrap().as_hex(), before);
        assert_eq!(harness.folder.object_count(), 4);
    }

    #[test]
    fn committed_tables_are_typed_and_shown_in_canonical_form() {
        let harness = Harness::new();
        let table = harness.block(SEEDED_TABLE);
        let BlockContent::Table(shown) = &table.content else {
            panic!("expected a table");
        };
        assert_eq!(shown.rows[0], vec!["A-100", "4", "12.5"]);
        let BlockPayload::Table { rows, .. } = harness
            .object(table.head_sha256.as_deref().unwrap())
            .payload
        else {
            panic!("expected a table payload");
        };
        assert_eq!(rows[1][2], TableCell::Float(30.0));
    }

    #[test]
    fn a_failed_commit_keeps_the_draft_and_explains_why() {
        let mut harness = Harness::new();
        let bad = BlockContent::Table(TableData {
            columns: vec!["a".into(), "a".into()],
            rows: vec![],
        });
        harness.commit(SEEDED_TABLE, bad.clone());
        let table = harness.block(SEEDED_TABLE);
        assert!(table.edit_mode);
        assert_eq!(table.draft, Some(bad));
        let notice = harness.workspace.snapshot().unwrap().notice.unwrap();
        assert!(notice.contains("used twice"), "{notice}");
    }

    #[test]
    fn running_code_fills_a_derived_table_from_its_inputs() {
        let mut harness = Harness::new();
        let code = harness.add_code(LINE_TOTALS);
        harness.apply(vec![Msg::ToggleInput {
            code_id: code,
            table_id: SEEDED_TABLE,
        }]);
        harness.run(code);

        let snapshot = harness.workspace.snapshot().unwrap();
        let output_arrow = snapshot
            .arrows
            .iter()
            .find(|arrow| arrow.from == code)
            .unwrap();
        assert_eq!(output_arrow.binding, "result");
        let output = harness.block(output_arrow.to);
        assert_eq!(output.role, BlockRole::Derived);
        assert_eq!(
            output.content,
            BlockContent::Table(TableData {
                columns: vec!["sku".into(), "total".into()],
                rows: vec![
                    vec!["A-100".into(), "50.0".into()],
                    vec!["B-205".into(), "60.0".into()],
                ],
            })
        );
        let object = harness.object(output.head_sha256.as_deref().unwrap());
        assert!(
            object.parent_sha256.is_some(),
            "output links to its blank root"
        );
        assert_eq!(harness.block(code).run.unwrap().status, RunStatus::Ok);

        // Running again with nothing changed reuses the cached result.
        harness.run(code);
        let run = harness.block(code).run.unwrap();
        assert!(run.cache_hit);
        assert_eq!(
            harness.block(output_arrow.to).head_sha256,
            output.head_sha256
        );
    }

    #[test]
    fn edits_to_inputs_mark_results_stale_until_the_next_run() {
        let mut harness = Harness::new();
        let code = harness.add_code(LINE_TOTALS);
        harness.apply(vec![Msg::ToggleInput {
            code_id: code,
            table_id: SEEDED_TABLE,
        }]);
        harness.run(code);
        harness.commit(
            SEEDED_TABLE,
            BlockContent::Table(TableData {
                columns: vec!["sku".into(), "qty".into(), "price".into()],
                rows: vec![vec!["C-1".into(), "1".into(), "2.0".into()]],
            }),
        );
        assert_eq!(harness.block(code).run.unwrap().status, RunStatus::Stale);
        harness.run(code);
        assert_eq!(harness.block(code).run.unwrap().status, RunStatus::Ok);
    }

    #[test]
    fn run_errors_are_reported_on_the_code_block() {
        let mut harness = Harness::new();
        let code = harness.add_code(
            "def transform(inputs):\n    return table(columns=[\"x\"], rows=[[undefined_name]])",
        );
        harness.run(code);
        let run = harness.block(code).run.unwrap();
        assert_eq!(run.status, RunStatus::Error);
        assert!(run.message.unwrap().contains("transform.star:2:"));
    }

    #[test]
    fn wiring_an_output_back_into_its_code_is_refused() {
        let mut harness = Harness::new();
        let code = harness.add_code(LINE_TOTALS);
        harness.apply(vec![Msg::ToggleInput {
            code_id: code,
            table_id: SEEDED_TABLE,
        }]);
        harness.run(code);
        let output = harness
            .workspace
            .snapshot()
            .unwrap()
            .arrows
            .iter()
            .find(|arrow| arrow.from == code)
            .unwrap()
            .to;

        harness.apply(vec![Msg::ToggleInput {
            code_id: code,
            table_id: output,
        }]);
        let snapshot = harness.workspace.snapshot().unwrap();
        assert!(snapshot.notice.unwrap().contains("loop"));
        assert!(!snapshot.arrows.iter().any(|arrow| arrow.from == output));
    }

    #[test]
    fn deleting_a_block_removes_its_arrows() {
        let mut harness = Harness::new();
        let code = harness.add_code(LINE_TOTALS);
        harness.apply(vec![
            Msg::ToggleInput {
                code_id: code,
                table_id: SEEDED_TABLE,
            },
            Msg::DeleteBlock(SEEDED_TABLE),
        ]);
        assert!(harness.workspace.snapshot().unwrap().arrows.is_empty());
    }
}
