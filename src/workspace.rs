//! A canvas workspace: the Lua document plus the Rust services it drives.
//!
//! Threads: the UI thread applies messages to Lua and reads snapshots. File
//! writes go to the object store's writer thread. Starlark runs, including
//! reading their inputs from storage, happen on the worker pool; the UI
//! thread only queues them and applies finished results in `poll`.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::app::{Msg, RenderSnapshot, RunOutput, RunResult};
use crate::canonical::Sha256Hash;
use crate::cas::BlockPayload;
use crate::content::content_from_payload;
use crate::lua::{LuaStateEngine, RunRequest, Start};
use crate::manifest::CanvasManifest;
use crate::runtime::{ExecutionJob, ExecutionOutcome, InputTable, OutputTarget, StarlarkWorker};
use crate::store::ObjectStore;

const STARLARK_WORKERS: usize = 2;
const SAVE_DELAY: Duration = Duration::from_millis(400);

struct ManifestWriter {
    sender: Option<mpsc::Sender<CanvasManifest>>,
    thread: Option<JoinHandle<()>>,
    errors: Arc<Mutex<Vec<String>>>,
}

impl ManifestWriter {
    fn new(path: PathBuf, store: Arc<ObjectStore>) -> Result<Self, String> {
        let (sender, receiver) = mpsc::channel::<CanvasManifest>();
        let errors = Arc::new(Mutex::new(Vec::new()));
        let thread_errors = Arc::clone(&errors);
        let thread = thread::Builder::new()
            .name("manifest-writer".into())
            .spawn(move || {
                while let Ok(mut manifest) = receiver.recv() {
                    let closed = loop {
                        match receiver.recv_timeout(SAVE_DELAY) {
                            Ok(newer) => manifest = newer,
                            Err(mpsc::RecvTimeoutError::Timeout) => break false,
                            Err(mpsc::RecvTimeoutError::Disconnected) => break true,
                        }
                    };
                    store.flush();
                    let result = manifest
                        .blocks
                        .iter()
                        .try_for_each(|block| store.cas().read(&block.head_sha256).map(|_| ()))
                        .and_then(|()| manifest.save(&path));
                    if let Err(error) = result
                        && let Ok(mut errors) = thread_errors.lock()
                    {
                        errors.push(format!("could not save canvas: {error}"));
                    }
                    if closed {
                        break;
                    }
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            sender: Some(sender),
            thread: Some(thread),
            errors,
        })
    }
    fn save(&self, manifest: CanvasManifest) -> Result<(), String> {
        self.sender
            .as_ref()
            .ok_or("canvas writer stopped")?
            .send(manifest)
            .map_err(|_| "canvas writer stopped".to_owned())
    }
}

impl Drop for ManifestWriter {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub struct Workspace {
    // Field order is drop order: Lua releases its store handle first, then
    // the workers stop, then the store finishes its queued writes.
    lua: LuaStateEngine,
    worker: StarlarkWorker,
    store: Arc<ObjectStore>,
    /// Worker request id -> Code block id, for runs still in flight.
    running: HashMap<u64, u64>,
    manifest_writer: ManifestWriter,
    revision: u64,
    ui_scale_saved: Option<u32>,
    /// Host window size reported on the last frame, saved on the next frame
    /// so a drag in progress does not write a file per pixel.
    window_pending: Option<(f32, f32)>,
}

impl Workspace {
    /// Open a workspace whose objects live in `root/.objects/`. The document
    /// starts as the example canvas or blank; the example queues its runs,
    /// which start on the first `apply`.
    pub fn open(root: impl AsRef<Path>, start: Start) -> Result<Self, String> {
        Self::open_with_start(root, start, None)
    }

    /// The window size to open with, read from the same manifest as
    /// `open` so an unreadable canvas still fails here instead of opening a
    /// window first. `None` when there is no canvas yet.
    pub fn window_size(root: impl AsRef<Path>) -> Result<Option<(f32, f32)>, String> {
        let manifest_path = root.as_ref().join(".canvas.yaml");
        if !manifest_path.exists() {
            return Ok(None);
        }
        let manifest = CanvasManifest::load(&manifest_path)
            .map_err(|error| format!("could not load {}: {error}", manifest_path.display()))?;
        let root = root.as_ref();
        let store = Arc::new(
            ObjectStore::open(root).map_err(|error| format!("could not open .objects: {error}"))?,
        );
        let lua = LuaStateEngine::new(Arc::clone(&store), Start::Blank)
            .map_err(|error| error.to_string())?;
        lua.restore_workspace(&manifest, &store)
            .map_err(|error| format!("could not restore canvas: {error}"))?;
        lua.restored_window_size().map(Some)
    }

    /// Open a workspace whose objects live in `root/.objects/`. The document
    /// starts as the example canvas or blank; the example queues its runs,
    /// which start on the first `apply`. `window` is the size the host opened
    /// with, kept as the saved size without touching the file.
    pub fn open_with_start(
        root: impl AsRef<Path>,
        start: Start,
        window: Option<(f32, f32)>,
    ) -> Result<Self, String> {
        let root = root.as_ref();
        let manifest_path = root.join(".canvas.yaml");
        let existing = match CanvasManifest::load(&manifest_path) {
            Ok(manifest) => Some(manifest),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(format!(
                    "could not load {}: {error}",
                    manifest_path.display()
                ));
            }
        };
        let store = Arc::new(
            ObjectStore::open(root).map_err(|error| format!("could not open .objects: {error}"))?,
        );
        let lua = LuaStateEngine::new(
            Arc::clone(&store),
            if existing.is_some() {
                Start::Blank
            } else {
                start
            },
        )
        .map_err(|error| error.to_string())?;
        if let Some(manifest) = &existing {
            lua.restore_workspace(manifest, &store)
                .map_err(|error| format!("could not restore canvas: {error}"))?;
        }
        let worker = StarlarkWorker::new(store.cas(), STARLARK_WORKERS);
        let manifest_writer = ManifestWriter::new(manifest_path, Arc::clone(&store))?;
        // `None` until the scale has been saved, so a file written before
        // `ui_scale` existed gets one on the first save.
        let ui_scale_saved = lua.ui_scale().ok().map(f32::to_bits);
        if let Some((width, height)) = window {
            let _ = lua.remember_window_size(width, height);
        }
        Ok(Self {
            lua,
            worker,
            store,
            running: HashMap::new(),
            manifest_writer,
            revision: 0,
            ui_scale_saved,
            window_pending: None,
        })
    }

    /// Apply UI messages, then queue any runs they requested.
    pub fn apply(&mut self, messages: &[Msg]) -> Result<(), String> {
        if !messages.is_empty() {
            // Lua may apply part of a batch before reporting an error.
            self.revision = self.revision.wrapping_add(1);
        }
        if messages
            .iter()
            .any(|message| matches!(message, Msg::NewCanvas | Msg::LoadExample))
        {
            // Results from the old document must not update newly reused IDs.
            self.running.clear();
        }
        self.lua
            .apply_messages(messages)
            .map_err(|error| error.to_string())?;
        if messages.iter().any(|message| {
            matches!(
                message,
                Msg::AddBlock(_)
                    | Msg::ImportTable { .. }
                    | Msg::AlignBlocks
                    | Msg::DeleteBlock(_)
                    | Msg::DragBlock { .. }
                    | Msg::ResizeBlock { .. }
                    | Msg::CommitEdit(_)
                    | Msg::ToggleInput { .. }
                    | Msg::BringToFront(_)
                    | Msg::PanBy(_)
                    | Msg::Zoom { .. }
                    | Msg::FitAll { .. }
                    | Msg::ActualSize { .. }
                    | Msg::FocusBlock { .. }
                    | Msg::NewCanvas
                    | Msg::LoadExample
                    | Msg::UndoDelete
                    | Msg::SetRole { .. }
                    | Msg::NewExample
                    | Msg::MakeExample { .. }
                    | Msg::MoveExample { .. }
                    | Msg::DeleteExample { .. }
                    | Msg::NewBridge { .. }
                    | Msg::AddBridgeStep { .. }
                    | Msg::RemoveBridgeStep { .. }
                    | Msg::MoveBridgeStep { .. }
                    | Msg::BridgeSuggestion { .. }
                    | Msg::BridgeForm { .. }
                    | Msg::SetBridgeAutoRun { .. }
            )
        }) {
            self.save_manifest()?;
        }
        if messages
            .iter()
            .any(|message| matches!(message, Msg::ScaleUi(_)))
        {
            self.save_ui_scale_if_changed()?;
        }
        self.save_window_if_moved()?;
        self.dispatch_runs()
    }

    /// The scripted `--demo` steps from `lua/demo.lua`.
    pub fn demo_scenario(&self) -> Result<Vec<crate::app::DemoStep>, String> {
        self.lua
            .demo_scenario()
            .map_err(|error| format!("could not load lua/demo.lua: {error}"))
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

    pub fn running_count(&self) -> usize {
        self.running.len()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn snapshot(&self) -> Result<RenderSnapshot, String> {
        self.lua.snapshot().map_err(|error| error.to_string())
    }

    /// Errors from background file writes since the last call.
    pub fn take_store_errors(&self) -> Vec<String> {
        let mut errors = self.store.take_errors();
        if let Ok(mut pending) = self.manifest_writer.errors.lock() {
            errors.append(&mut pending);
        }
        errors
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
            elapsed_ms: outcome.elapsed.as_secs_f64() * 1000.0,
            outputs: outcome
                .outputs
                .into_iter()
                .map(|(binding, output)| RunOutput {
                    binding,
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
        self.revision = self.revision.wrapping_add(1);
        let messages: Vec<Msg> = results.into_iter().map(Msg::RunFinished).collect();
        self.lua
            .apply_messages(&messages)
            .map_err(|error| error.to_string())?;
        self.save_manifest()
    }

    /// Host reports the window size each frame; it is saved on the next
    /// frame once it stops changing, so a drag does not write per pixel.
    /// Rust only pedals the size; Lua decides what to store and the bounds.
    pub fn report_window_size(&mut self, width: f32, height: f32) {
        self.window_pending = Some((width, height));
    }

    fn save_manifest(&self) -> Result<(), String> {
        let manifest = self
            .lua
            .workspace_manifest()
            .map_err(|error| error.to_string())?;
        self.manifest_writer.save(manifest)
    }

    /// Save when a `ScaleUi` step actually moved the UI scale. A step at the
    /// end of the preset list changes nothing and does not touch the file.
    fn save_ui_scale_if_changed(&mut self) -> Result<(), String> {
        let scale = self.lua.ui_scale().map_err(|error| error.to_string())?;
        if self.ui_scale_saved != Some(scale.to_bits()) {
            self.ui_scale_saved = Some(scale.to_bits());
            self.save_manifest()?;
        }
        Ok(())
    }

    /// The host reports its window size after a resize; this notices when
    /// the size came back and stays. Lua clamps and rounds the numbers, so
    /// the stored size is what the next session would actually get.
    fn save_window_if_moved(&mut self) -> Result<(), String> {
        let Some((width, height)) = self.window_pending.take() else {
            return Ok(());
        };
        let changed = self
            .lua
            .remember_window_size(width, height)
            .map_err(|error| error.to_string())?;
        if changed {
            self.save_manifest()?;
        }
        Ok(())
    }
}

/// Headless check for CI or a Git hook: open `root`, run every Code block,
/// then check every bridge's goal bar (or, without bridges, each want
/// table's match) and each Code block's run status. Returns whether every
/// check passed, plus one summary line per check. Runs use the same worker
/// and committed objects as the app, so a pass means the same thing here.
pub fn verify_folder(root: impl AsRef<Path>) -> Result<(bool, Vec<String>), String> {
    let root = root.as_ref();
    let manifest_path = root.join(".canvas.yaml");
    if !manifest_path.exists() {
        return Err(format!("no .canvas.yaml in {}", root.display()));
    }
    let mut workspace = Workspace::open(root, Start::Blank)?;
    let snapshot = workspace.snapshot()?;
    let code_ids: Vec<u64> = snapshot
        .blocks
        .iter()
        .filter(|block| block.kind == crate::cas::BlockKind::Code)
        .map(|block| block.id)
        .collect();
    if !code_ids.is_empty() {
        let messages: Vec<Msg> = code_ids.iter().map(|id| Msg::RunCode(*id)).collect();
        workspace.apply(&messages)?;
        workspace.wait_for_runs(Duration::from_secs(60))?;
    }
    let snapshot = workspace.snapshot()?;
    let mut lines = Vec::new();
    let mut passed = true;
    if !snapshot.bridges.is_empty() {
        for bridge in &snapshot.bridges {
            let Some(goal) = &bridge.goal else {
                passed = false;
                lines.push(format!("✗ {}: no goal yet", bridge.title));
                continue;
            };
            let ok = goal.tone == crate::app::Tone::Ok;
            if !ok {
                passed = false;
            }
            lines.push(format!(
                "{} {}: {}",
                if ok { "✓" } else { "✗" },
                bridge.title,
                goal.text
            ));
        }
    } else {
        let wants: Vec<_> = snapshot
            .blocks
            .iter()
            .filter(|block| block.role == crate::manifest::BlockRole::Want)
            .collect();
        if wants.is_empty() {
            lines.push("No bridges or want tables to verify.".to_owned());
        }
        for want in wants {
            let badge = want.badge.clone().unwrap_or_default();
            let ok = badge.tone == crate::app::Tone::Ok;
            if !ok {
                passed = false;
            }
            let name = want
                .title
                .clone()
                .filter(|title| !title.is_empty())
                .unwrap_or_else(|| format!("Table #{}", want.id));
            lines.push(format!(
                "{} {}: {}",
                if ok { "✓" } else { "✗" },
                name,
                badge.text
            ));
        }
    }
    Ok((passed, lines))
}

fn failed_run(code_id: u64, error: &str) -> RunResult {
    RunResult {
        code_id,
        error: Some(error.to_owned()),
        cache_hit: false,
        elapsed_ms: 0.0,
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
    use crate::app::{BlockContent, CanvasBlock, RunState, RunStatus, TableData, Tone};
    use crate::cas::{BlockKind, TableCell};
    use crate::manifest::BlockRole;
    use crate::test_support::TempWorkspace;

    const WAIT: Duration = Duration::from_secs(10);

    /// Wait for the debounced manifest writer to flush.
    fn wait_for_manifest(folder: &TempWorkspace) -> CanvasManifest {
        let path = folder.path().join(".canvas.yaml");
        let deadline = std::time::Instant::now() + WAIT;
        loop {
            if let Ok(manifest) = CanvasManifest::load(&path)
                && manifest.ui_scale == 1.1
                && manifest.window.is_some()
            {
                return manifest;
            }
            assert!(std::time::Instant::now() < deadline, "canvas was not saved");
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// UI scale and window size are remembered in the canvas like the
    /// camera, and the next session opens with them.
    #[test]
    fn ui_scale_and_window_size_are_remembered_between_sessions() {
        let folder = TempWorkspace::new();
        {
            let mut workspace =
                Workspace::open_with_start(folder.path(), Start::Blank, Some((1280.0, 800.0)))
                    .unwrap();
            workspace.apply(&[Msg::ScaleUi(1)]).unwrap();
            workspace.report_window_size(1512.0, 944.0);
            // The size is saved a frame later, so give it one.
            workspace.apply(&[]).unwrap();
            assert!((workspace.snapshot().unwrap().ui_scale - 1.1).abs() < 1e-6);
        }
        let manifest = wait_for_manifest(&folder);
        assert!((manifest.ui_scale - 1.1).abs() < 1e-6);
        assert_eq!(
            manifest.window,
            Some(crate::manifest::WindowSize {
                width: 1512.0,
                height: 944.0
            })
        );

        assert_eq!(
            Workspace::window_size(folder.path()).unwrap(),
            Some((1512.0, 944.0))
        );
        let restored = Workspace::open(folder.path(), Start::Example).unwrap();
        assert!((restored.snapshot().unwrap().ui_scale - 1.1).abs() < 1e-6);
    }

    /// A new workspace reports no remembered size, so the host keeps its
    /// default, and `ScaleUi(0)` (the toolbar reset) goes back to 100%.
    #[test]
    fn a_new_workspace_has_no_remembered_window_and_scale_steps_clamp() {
        let folder = TempWorkspace::new();
        assert_eq!(Workspace::window_size(folder.path()).unwrap(), None);
        let mut workspace = Workspace::open(folder.path(), Start::Blank).unwrap();
        workspace.apply(&[Msg::ScaleUi(100)]).unwrap();
        assert_eq!(workspace.snapshot().unwrap().ui_scale_label, "200%");
        workspace
            .apply(&[Msg::ScaleUi(-100), Msg::ScaleUi(0)])
            .unwrap();
        assert_eq!(workspace.snapshot().unwrap().ui_scale_label, "100%");
    }

    /// Hand-edited files: an old canvas has neither key, a scale off the
    /// presets snaps to the nearest one, and a nonsense window is replaced.
    #[test]
    fn hand_edited_scale_and_window_values_are_sanitized_in_lua() {
        let folder = TempWorkspace::new();
        let mut manifest = CanvasManifest::new("Old".into());
        manifest.ui_scale = 0.62;
        manifest.window = Some(crate::manifest::WindowSize {
            width: 10.0,
            height: 300.0,
        });
        manifest.save(folder.path().join(".canvas.yaml")).unwrap();
        // `save` rounds and cannot write a NaN, so hand-edit like a user.
        let path = folder.path().join(".canvas.yaml");
        let yaml = std::fs::read_to_string(&path)
            .unwrap()
            .replace("height: 300", "height: .nan");
        std::fs::write(&path, yaml).unwrap();

        let workspace = Workspace::open(folder.path(), Start::Blank).unwrap();
        let snapshot = workspace.snapshot().unwrap();
        assert_eq!(snapshot.ui_scale_label, "67%");
        assert_eq!(
            Workspace::window_size(folder.path()).unwrap(),
            Some((1280.0, 800.0))
        );
    }

    #[test]
    fn workspace_restores_committed_content_layout_camera_and_connections() {
        let folder = TempWorkspace::new();
        let original_hash;
        {
            let mut workspace = Workspace::open(folder.path(), Start::Blank).unwrap();
            workspace
                .apply(&[
                    Msg::AddBlock(BlockKind::Table),
                    Msg::AddBlock(BlockKind::Code),
                    Msg::DragBlock {
                        id: 1,
                        delta: egui::vec2(90.0, -25.0),
                    },
                    Msg::ToggleInput {
                        code_id: 2,
                        table_id: 1,
                    },
                    Msg::PanBy(egui::vec2(17.0, 32.0)),
                    Msg::BringToFront(1),
                ])
                .unwrap();
            let snapshot = workspace.snapshot().unwrap();
            original_hash = snapshot
                .blocks
                .iter()
                .find(|b| b.id == 1)
                .unwrap()
                .head_sha256
                .clone();
        }
        let restored = Workspace::open(folder.path(), Start::Example).unwrap();
        let snapshot = restored.snapshot().unwrap();
        assert_eq!(
            snapshot.blocks.iter().map(|b| b.id).collect::<Vec<_>>(),
            vec![2, 1]
        );
        let table = snapshot.blocks.iter().find(|b| b.id == 1).unwrap();
        assert_eq!(table.pos, egui::pos2(150.0, 35.0));
        assert_eq!(table.head_sha256, original_hash);
        assert_eq!(snapshot.camera.offset, egui::vec2(37.0, 52.0));
        assert_eq!(snapshot.arrows.len(), 1);
        assert_eq!((snapshot.arrows[0].from, snapshot.arrows[0].to), (1, 2));
    }

    #[test]
    fn imported_table_is_committed_at_the_drop_position_and_restored() {
        let folder = TempWorkspace::new();
        {
            let mut workspace = Workspace::open(folder.path(), Start::Blank).unwrap();
            let data = crate::import::parse_json(r#"[{"name":"A","qty":2}]"#).unwrap();
            workspace
                .apply(&[Msg::ImportTable {
                    title: "orders".into(),
                    data,
                    pos: egui::pos2(23.0, 47.0),
                }])
                .unwrap();
        }
        let workspace = Workspace::open(folder.path(), Start::Blank).unwrap();
        let snapshot = workspace.snapshot().unwrap();
        let block = &snapshot.blocks[0];
        assert_eq!(block.title.as_deref(), Some("orders"));
        assert_eq!(block.pos, egui::pos2(23.0, 47.0));
        assert!(
            matches!(&block.content, BlockContent::Table(table) if table.rows == vec![vec!["A", "2"]])
        );
    }

    #[test]
    fn malformed_workspace_is_reported_without_replacing_it() {
        let folder = TempWorkspace::new();
        let path = folder.path().join(".canvas.yaml");
        std::fs::write(&path, "version: [broken").unwrap();
        let error = match Workspace::open(folder.path(), Start::Example) {
            Ok(_) => panic!("invalid workspace should fail"),
            Err(error) => error,
        };
        assert!(error.contains(".canvas.yaml"), "{error}");
        assert_eq!(std::fs::read_to_string(path).unwrap(), "version: [broken");
    }

    #[test]
    fn an_empty_workspace_stays_empty_when_reopened() {
        let folder = TempWorkspace::new();
        {
            let mut workspace = Workspace::open(folder.path(), Start::Blank).unwrap();
            workspace
                .apply(&[Msg::AddBlock(BlockKind::Text), Msg::DeleteBlock(1)])
                .unwrap();
        }
        let workspace = Workspace::open(folder.path(), Start::Example).unwrap();
        assert!(workspace.snapshot().unwrap().blocks.is_empty());
    }

    #[test]
    fn revision_changes_only_when_lua_receives_messages_or_results() {
        let folder = TempWorkspace::new();
        let mut workspace = Workspace::open(folder.path(), Start::Blank).unwrap();
        let initial = workspace.revision();
        workspace.apply(&[]).unwrap();
        workspace.poll().unwrap();
        assert_eq!(workspace.revision(), initial);
        workspace.apply(&[Msg::AddBlock(BlockKind::Code)]).unwrap();
        let added = workspace.revision();
        assert_ne!(added, initial);
        workspace.apply(&[Msg::RunCode(1)]).unwrap();
        let running = workspace.revision();
        workspace.wait_for_runs(WAIT).unwrap();
        assert_ne!(workspace.revision(), running);
    }

    #[test]
    fn resetting_canvas_ignores_results_from_the_previous_document() {
        let folder = TempWorkspace::new();
        let mut workspace = Workspace::open(folder.path(), Start::Blank).unwrap();
        workspace
            .apply(&[Msg::AddBlock(BlockKind::Code), Msg::RunCode(1)])
            .unwrap();
        assert!(workspace.is_running());
        workspace.apply(&[Msg::NewCanvas]).unwrap();
        assert!(!workspace.is_running());
        let old_result = workspace.worker.recv_timeout(WAIT).unwrap();
        assert!(workspace.finish(old_result).is_none());
        assert!(workspace.snapshot().unwrap().blocks.is_empty());
        workspace.apply(&[Msg::LoadExample]).unwrap();
        assert!(!workspace.snapshot().unwrap().blocks.is_empty());
    }

    #[test]
    fn flow_runs_code_and_keeps_original_canvas_positions() {
        let folder = TempWorkspace::new();
        let mut workspace = Workspace::open(folder.path(), Start::Blank).unwrap();
        workspace
            .apply(&[Msg::AddBlock(BlockKind::Code), Msg::SetFlowMode(true)])
            .unwrap();
        let before = workspace.snapshot().unwrap();
        let pos = before.blocks[0].pos;
        workspace.apply(&[Msg::RunCode(1)]).unwrap();
        workspace.wait_for_runs(WAIT).unwrap();
        let flow = workspace.snapshot().unwrap();
        assert!(flow.flow_mode);
        assert_eq!(
            flow.blocks
                .iter()
                .find(|b| b.id == 1)
                .unwrap()
                .run
                .as_ref()
                .unwrap()
                .status,
            RunStatus::Ok
        );
        assert_eq!(flow.arrows.len(), 1);
        workspace.apply(&[Msg::SetFlowMode(false)]).unwrap();
        let canvas = workspace.snapshot().unwrap();
        assert!(!canvas.flow_mode);
        assert_eq!(canvas.blocks.iter().find(|b| b.id == 1).unwrap().pos, pos);
    }

    /// Line totals for the table made by `Harness::orders`.
    fn line_totals(table_id: u64) -> String {
        format!(
            "def transform(inputs):\n    rows = []\n    for row in inputs.table_{table_id}.rows:\n        rows.append([row[\"sku\"], row[\"qty\"] * row[\"price\"]])\n    return table(columns=[\"sku\", \"total\"], rows=rows)"
        )
    }

    /// Fields drop in order: the workspace finishes writing before its
    /// folder is removed.
    struct Harness {
        workspace: Workspace,
        /// `None` once released, so a test can keep the folder alive and
        /// reopen the workspace from it after dropping the harness.
        folder: Option<TempWorkspace>,
    }

    impl Harness {
        fn new() -> Self {
            Self::open(Start::Blank)
        }

        fn open(start: Start) -> Self {
            let folder = TempWorkspace::new();
            let workspace = Workspace::open(folder.path(), start).unwrap();
            Self {
                workspace,
                folder: Some(folder),
            }
        }

        fn folder(&self) -> &TempWorkspace {
            self.folder.as_ref().expect("folder was released")
        }

        /// Give the folder back to the caller so it outlives the harness.
        fn release_folder(&mut self) -> TempWorkspace {
            self.folder.take().expect("folder was released")
        }

        fn apply(&mut self, messages: Vec<Msg>) {
            self.workspace.apply(&messages).unwrap();
        }

        fn snapshot(&self) -> RenderSnapshot {
            self.workspace.snapshot().unwrap()
        }

        fn block(&self, id: u64) -> CanvasBlock {
            self.snapshot()
                .blocks
                .into_iter()
                .find(|block| block.id == id)
                .unwrap()
        }

        fn titled(&self, title: &str) -> CanvasBlock {
            self.snapshot()
                .blocks
                .into_iter()
                .find(|block| block.title.as_deref() == Some(title))
                .unwrap_or_else(|| panic!("no block titled {title}"))
        }

        fn run_state(&self, id: u64) -> RunState {
            self.block(id).run.unwrap()
        }

        fn newest_id(&self) -> u64 {
            self.snapshot().blocks.iter().map(|b| b.id).max().unwrap()
        }

        /// Ids of the tables a Code block writes, by binding.
        fn outputs(&self, code: u64) -> Vec<(String, u64)> {
            self.snapshot()
                .arrows
                .iter()
                .filter(|arrow| arrow.from == code)
                .map(|arrow| (arrow.binding.clone(), arrow.to))
                .collect()
        }

        fn add_code(&mut self, source: &str) -> u64 {
            self.apply(vec![Msg::AddBlock(BlockKind::Code)]);
            let id = self.newest_id();
            self.commit(id, BlockContent::Code(source.into()));
            id
        }

        fn add_table(&mut self, columns: &[&str], rows: &[&[&str]]) -> u64 {
            self.apply(vec![Msg::AddBlock(BlockKind::Table)]);
            let id = self.newest_id();
            self.commit(id, table(columns, rows));
            id
        }

        /// sku / qty / price, two rows.
        fn orders(&mut self) -> u64 {
            self.add_table(
                &["sku", "qty", "price"],
                &[&["A-100", "4", "12.50"], &["B-205", "2", "30.00"]],
            )
        }

        fn connect(&mut self, code_id: u64, table_id: u64) {
            self.apply(vec![Msg::ToggleInput { code_id, table_id }]);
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

    fn table(columns: &[&str], rows: &[&[&str]]) -> BlockContent {
        BlockContent::Table(TableData {
            columns: columns.iter().map(|name| (*name).to_owned()).collect(),
            rows: rows
                .iter()
                .map(|row| row.iter().map(|cell| (*cell).to_owned()).collect())
                .collect(),
        })
    }

    fn rows(block: &CanvasBlock) -> usize {
        match &block.content {
            BlockContent::Table(data) => data.rows.len(),
            other => panic!("expected a table, got {other:?}"),
        }
    }

    #[test]
    fn every_example_block_starts_with_a_committed_root_revision() {
        let harness = Harness::open(Start::Example);
        harness.workspace.flush();
        let snapshot = harness.snapshot();
        // Ten example blocks plus the bridge's one empty step.
        assert_eq!(snapshot.blocks.len(), 11);
        for block in &snapshot.blocks {
            let object = harness.object(block.head_sha256.as_deref().unwrap());
            assert_eq!(object.parent_sha256, None);
        }
        assert_eq!(harness.folder().object_count(), 11);
    }

    #[test]
    fn commit_writes_a_child_revision_and_discard_writes_nothing() {
        let mut harness = Harness::new();
        harness.apply(vec![Msg::AddBlock(BlockKind::Text)]);
        let before = harness.block(1).head_sha256.unwrap();

        harness.apply(vec![
            Msg::BeginEdit(1),
            Msg::SetDraft {
                id: 1,
                content: BlockContent::Text("thrown away".into()),
            },
            Msg::DiscardEdit(1),
        ]);
        harness.workspace.flush();
        assert_eq!(harness.block(1).head_sha256.unwrap(), before);
        assert_eq!(harness.folder().object_count(), 1);

        harness.commit(1, BlockContent::Text("kept".into()));
        let after = harness.block(1).head_sha256.unwrap();
        assert_ne!(after, before);
        harness.workspace.flush();
        let object = harness
            .workspace
            .store
            .cas()
            .read(&after.parse().unwrap())
            .unwrap();
        assert_eq!(object.parent_sha256.unwrap().as_hex(), before);
        assert_eq!(harness.folder().object_count(), 2);
    }

    #[test]
    fn committed_tables_are_typed_and_shown_in_canonical_form() {
        let mut harness = Harness::new();
        let table = harness.orders();
        let table = harness.block(table);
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
        let orders = harness.orders();
        let bad = table(&["a", "a"], &[]);
        harness.commit(orders, bad.clone());
        let table = harness.block(orders);
        assert!(table.edit_mode);
        assert_eq!(table.draft, Some(bad));
        let notice = harness.snapshot().notice.unwrap();
        assert!(notice.contains("used twice"), "{notice}");
    }

    #[test]
    fn running_code_fills_a_derived_table_from_its_inputs() {
        let mut harness = Harness::new();
        let orders = harness.orders();
        let code = harness.add_code(&line_totals(orders));
        harness.connect(code, orders);
        assert!(
            harness.outputs(code).is_empty(),
            "outputs appear on the first run"
        );
        harness.run(code);

        let outputs = harness.outputs(code);
        assert_eq!(outputs.len(), 1);
        let (binding, output_id) = outputs[0].clone();
        assert_eq!(binding, "result");
        let output = harness.block(output_id);
        assert_eq!(output.role, BlockRole::Derived);
        assert_eq!(
            output.content,
            table(&["sku", "total"], &[&["A-100", "50.0"], &["B-205", "60.0"]])
        );
        let object = harness.object(output.head_sha256.as_deref().unwrap());
        assert!(
            object.parent_sha256.is_none(),
            "the first result is the root"
        );
        let code_block = harness.block(code);
        assert_eq!(output.pos.x, code_block.pos.x + code_block.size.x + 60.0);
        let run = harness.run_state(code);
        assert_eq!(run.status, RunStatus::Ok);
        assert_eq!(run.tone, Tone::Ok);
        assert!(
            run.label.starts_with("✓ done · 2 rows × 2 cols · "),
            "{}",
            run.label
        );

        // Running again with nothing changed reuses the cached result.
        harness.run(code);
        let run = harness.run_state(code);
        assert!(run.cache_hit);
        assert_eq!(run.label, "✓ cached · 2 rows × 2 cols");
        assert_eq!(harness.block(output_id).head_sha256, output.head_sha256);
        assert_eq!(harness.outputs(code).len(), 1);
    }

    #[test]
    fn a_dict_result_makes_one_derived_table_per_key() {
        let mut harness = Harness::new();
        let orders = harness.orders();
        let split = format!(
            "def transform(inputs):\n    rows = inputs.table_{orders}.rows\n    return {{\n        \"large\": table(columns=[\"sku\"], rows=[[r[\"sku\"]] for r in rows if r[\"qty\"] > 2]),\n        \"small\": table(columns=[\"sku\"], rows=[[r[\"sku\"]] for r in rows if r[\"qty\"] <= 2]),\n    }}"
        );
        let code = harness.add_code(&split);
        harness.connect(code, orders);
        harness.run(code);

        let outputs = harness.outputs(code);
        let bindings: Vec<&str> = outputs.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(bindings, ["large", "small"]);
        let large = harness.block(outputs[0].1);
        let small = harness.block(outputs[1].1);
        assert_eq!(large.title.as_deref(), Some("large"));
        assert_eq!(
            small.pos.y,
            large.pos.y + large.size.y + 24.0,
            "stacked below"
        );
        assert_eq!((rows(&large), rows(&small)), (1, 1));
        let run = harness.run_state(code);
        assert!(
            run.label.contains("large 1 row · small 1 row"),
            "{}",
            run.label
        );

        // A later run reuses the same blocks.
        harness.run(code);
        assert_eq!(harness.outputs(code), outputs);

        // Outputs the code no longer returns are kept, with a warning.
        let only_large = split.replace(
            "        \"small\": table(columns=[\"sku\"], rows=[[r[\"sku\"]] for r in rows if r[\"qty\"] <= 2]),\n",
            "",
        );
        harness.commit(code, BlockContent::Code(only_large));
        harness.run(code);
        let run = harness.run_state(code);
        assert_eq!((run.status, run.tone), (RunStatus::Ok, Tone::Warn));
        assert!(
            run.label.ends_with("1 output not returned"),
            "{}",
            run.label
        );
        assert!(run.hint.unwrap().contains("small (Table #"));
        assert_eq!(harness.outputs(code).len(), 2);
    }

    #[test]
    fn edits_to_inputs_mark_results_stale_until_the_next_run() {
        let mut harness = Harness::new();
        let orders = harness.orders();
        let code = harness.add_code(&line_totals(orders));
        harness.connect(code, orders);
        harness.run(code);
        harness.commit(
            orders,
            table(&["sku", "qty", "price"], &[&["C-1", "1", "2.0"]]),
        );
        let run = harness.run_state(code);
        assert_eq!((run.status, run.tone), (RunStatus::Stale, Tone::Warn));
        harness.run(code);
        assert_eq!(harness.run_state(code).status, RunStatus::Ok);
    }

    #[test]
    fn run_errors_are_reported_on_the_code_block() {
        let mut harness = Harness::new();
        let code = harness.add_code(
            "def transform(inputs):\n    return table(columns=[\"x\"], rows=[[undefined_name]])",
        );
        harness.run(code);
        let run = harness.run_state(code);
        assert_eq!((run.status, run.tone), (RunStatus::Error, Tone::Error));
        assert!(run.message.unwrap().contains("transform.star:2:"));
        assert!(harness.outputs(code).is_empty());
    }

    #[test]
    fn wiring_an_output_back_into_its_code_is_refused() {
        let mut harness = Harness::new();
        let orders = harness.orders();
        let code = harness.add_code(&line_totals(orders));
        harness.connect(code, orders);
        harness.run(code);
        let output = harness.outputs(code)[0].1;

        // The Inputs menu greys the output out...
        let choice = harness
            .block(code)
            .input_choices
            .into_iter()
            .find(|choice| choice.table_id == output)
            .unwrap();
        assert!(!choice.enabled);
        assert!(choice.label.ends_with("(computed from this block)"));

        // ...and the reducer refuses it anyway.
        harness.connect(code, output);
        let snapshot = harness.snapshot();
        assert!(snapshot.notice.unwrap().contains("loop"));
        assert!(!snapshot.arrows.iter().any(|arrow| arrow.from == output));
    }

    #[test]
    fn deleting_a_block_removes_its_arrows() {
        let mut harness = Harness::new();
        let orders = harness.orders();
        let code = harness.add_code(&line_totals(orders));
        harness.apply(vec![
            Msg::ToggleInput {
                code_id: code,
                table_id: orders,
            },
            Msg::DeleteBlock(orders),
        ]);
        assert!(harness.snapshot().arrows.is_empty());
    }

    #[test]
    fn the_example_runs_and_its_line_totals_match_the_want_table() {
        let mut harness = Harness::open(Start::Example);
        // The first apply starts the runs the example queued.
        harness.apply(vec![]);
        harness.workspace.wait_for_runs(WAIT).unwrap();

        for title in ["Line totals", "Revenue by category", "Split by order size"] {
            let code = harness.titled(title);
            let run = code.run.unwrap();
            assert_eq!(run.status, RunStatus::Ok, "{title}: {:?}", run.message);
        }

        // The example also has an independent transform that computes the
        // expected totals. Its matching hash cannot pass the bridge's goal.
        let line_totals = harness.titled("Line totals");
        let derived = harness.block(harness.outputs(line_totals.id)[0].1);
        assert_eq!(derived.title.as_deref(), Some("Line totals"));
        let want = harness.titled("Expected line totals");
        assert_eq!(derived.head_sha256, want.head_sha256);
        assert!(derived.badge.is_none());
        assert_eq!(want.badge.unwrap().text, "Not run yet");

        let revenue = harness.titled("Revenue by category");
        let revenue = harness.block(harness.outputs(revenue.id)[0].1);
        assert_eq!(
            revenue.content,
            table(
                &["category", "revenue"],
                &[
                    &["Furniture", "90.0"],
                    &["Lighting", "75.0"],
                    &["Supplies", "55.25"]
                ],
            )
        );

        let split = harness.titled("Split by order size");
        let sizes: Vec<(String, usize)> = harness
            .outputs(split.id)
            .into_iter()
            .map(|(binding, id)| (binding, rows(&harness.block(id))))
            .collect();
        assert_eq!(sizes, [("large".into(), 3), ("small".into(), 3)]);

        // Changes to Orders still invalidate the independent transform.
        let orders = harness.titled("Orders");
        let BlockContent::Table(mut data) = orders.content else {
            unreachable!()
        };
        data.rows[0][3] = "5".into();
        harness.commit(orders.id, BlockContent::Table(data));
        assert_eq!(harness.run_state(line_totals.id).status, RunStatus::Stale);
        harness.run(line_totals.id);
        let want = harness.titled("Expected line totals");
        let derived = harness.block(harness.outputs(line_totals.id)[0].1);
        assert_ne!(want.head_sha256, derived.head_sha256);
        assert_eq!(want.badge.unwrap().text, "Not run yet");
    }

    #[test]
    fn the_example_exercise_fails_where_its_comment_says() {
        let mut harness = Harness::open(Start::Example);
        let exercise = harness.titled("Exercise: fix me");
        harness.run(exercise.id);
        let run = harness.run_state(exercise.id);
        assert_eq!(run.status, RunStatus::Error);
        assert!(
            run.message
                .as_deref()
                .unwrap()
                .contains("transform.star:6:"),
            "{:?}",
            run.message
        );

        let BlockContent::Code(source) = exercise.content else {
            unreachable!()
        };
        let fixed = source.replace("row[\"quantity\"]", "row[\"qty\"]");
        harness.commit(exercise.id, BlockContent::Code(fixed));
        harness.run(exercise.id);
        assert_eq!(harness.run_state(exercise.id).status, RunStatus::Ok);
    }

    /// `lua/demo.lua` loads, its block IDs name the example blocks it means,
    /// and playing it without a window ends with the exercise fixed.
    #[test]
    fn the_demo_scenario_plays_on_the_example() {
        let mut harness = Harness::open(Start::Example);
        let steps = harness.workspace.demo_scenario().unwrap();
        assert!(!steps.is_empty());
        assert!(steps.windows(2).all(|pair| pair[0].at_ms <= pair[1].at_ms));
        let exercise = harness.titled("Exercise: fix me").id;
        for step in steps {
            let messages: Vec<Msg> = step
                .messages
                .into_iter()
                .filter(|message| !matches!(message, Msg::TakeScreenshot))
                .collect();
            harness.apply(messages);
            harness.workspace.wait_for_runs(WAIT).unwrap();
        }
        assert_eq!(harness.run_state(exercise).status, RunStatus::Ok);
        assert!(!harness.snapshot().flow_mode);
    }

    /// End-to-end analyst loop: the example's exercise fails, is fixed and
    /// run in Flow view, and the fix survives switching back to Canvas and
    /// reopening the folder, without moving any saved position or
    /// duplicating a block in the flow order.
    #[test]
    fn the_exercise_is_fixed_in_flow_and_survives_reopening() {
        let fixed = "def transform(inputs):\n    rows = []\n    for row in inputs.orders.rows:\n        rows.append([row[\"customer\"], row[\"qty\"]])\n    return table(columns=[\"customer\", \"qty\"], rows=rows)";
        let folder = TempWorkspace::new();
        let positions;
        let fixed_hash;
        {
            let mut workspace = Workspace::open(folder.path(), Start::Example).unwrap();
            workspace.wait_for_runs(WAIT).unwrap();
            let before = workspace.snapshot().unwrap();
            let exercise = before
                .blocks
                .iter()
                .find(|b| b.title.as_deref() == Some("Exercise: fix me"))
                .unwrap();
            positions = before
                .blocks
                .iter()
                .map(|b| (b.id, b.pos))
                .collect::<Vec<_>>();

            // The exercise fails on its wrong column name.
            workspace.apply(&[Msg::RunCode(exercise.id)]).unwrap();
            workspace.wait_for_runs(WAIT).unwrap();
            let failed = workspace.snapshot().unwrap();
            let run = failed
                .blocks
                .iter()
                .find(|b| b.id == exercise.id)
                .unwrap()
                .run
                .clone()
                .unwrap();
            assert_eq!(run.status, RunStatus::Error);
            assert!(run.message.as_deref().unwrap().contains("quantity"));

            // Fix it in Flow: edit, commit, run, all on the same block.
            workspace.apply(&[Msg::SetFlowMode(true)]).unwrap();
            workspace
                .apply(&[
                    Msg::BeginEdit(exercise.id),
                    Msg::SetDraft {
                        id: exercise.id,
                        content: BlockContent::Code(fixed.into()),
                    },
                    Msg::CommitEdit(exercise.id),
                    Msg::RunCode(exercise.id),
                ])
                .unwrap();
            workspace.wait_for_runs(WAIT).unwrap();
            let flow = workspace.snapshot().unwrap();
            assert!(flow.flow_mode);
            let fixed_block = flow.blocks.iter().find(|b| b.id == exercise.id).unwrap();
            assert_eq!(fixed_block.run.as_ref().unwrap().status, RunStatus::Ok);
            assert!(fixed_block.draft.is_none());
            fixed_hash = fixed_block.head_sha256.clone();

            // Every visible block appears exactly once in the flow order,
            // and no saved canvas position moved.
            let mut order = flow.flow_order.clone();
            order.sort_unstable();
            order.dedup();
            assert_eq!(order.len(), flow.flow_order.len());
            assert_eq!(
                order.len(),
                flow.blocks.iter().filter(|b| !b.hidden).count()
            );
            for (id, pos) in &positions {
                assert_eq!(flow.blocks.iter().find(|b| b.id == *id).unwrap().pos, *pos);
            }

            // Back to Canvas: same document, same result, positions intact.
            workspace.apply(&[Msg::SetFlowMode(false)]).unwrap();
            let canvas = workspace.snapshot().unwrap();
            assert!(!canvas.flow_mode);
            let exercise = canvas.blocks.iter().find(|b| b.id == exercise.id).unwrap();
            assert_eq!(exercise.run.as_ref().unwrap().status, RunStatus::Ok);
            for (id, pos) in &positions {
                assert_eq!(
                    canvas.blocks.iter().find(|b| b.id == *id).unwrap().pos,
                    *pos
                );
            }
            // The workspace finishes its debounced writes when dropped.
        }
        let restored = Workspace::open(folder.path(), Start::Example).unwrap();
        let snapshot = restored.snapshot().unwrap();
        let exercise = snapshot
            .blocks
            .iter()
            .find(|b| b.title.as_deref() == Some("Exercise: fix me"))
            .unwrap();
        assert_eq!(exercise.head_sha256, fixed_hash);
        for (id, pos) in &positions {
            assert_eq!(
                snapshot.blocks.iter().find(|b| b.id == *id).unwrap().pos,
                *pos
            );
        }
    }

    #[test]
    fn notebook_groups_shared_inputs_and_named_outputs_without_copying_blocks() {
        let mut harness = Harness::new();
        let shared = harness.orders();
        let private = harness.add_table(
            &["value"],
            &[&["1"], &["2"], &["3"], &["4"], &["5"], &["6"]],
        );
        let a = harness.add_code(
            "def transform(inputs):\n    v = table(columns=[\"n\"], rows=[[1]])\n    return {\"left\": v, \"right\": v}",
        );
        let b = harness
            .add_code("def transform(inputs):\n    return table(columns=[\"n\"], rows=[[2]])");
        let loose = harness.add_table(&["other"], &[]);
        harness.apply(vec![Msg::AddBlock(BlockKind::Text)]);
        let intro = harness.newest_id();
        harness.connect(a, shared);
        harness.connect(a, private);
        harness.connect(b, shared);
        harness.run(a);
        let outputs = harness.outputs(a);
        let left = outputs
            .iter()
            .find(|(binding, _)| binding == "left")
            .unwrap()
            .1;
        let right = outputs
            .iter()
            .find(|(binding, _)| binding == "right")
            .unwrap()
            .1;
        harness.connect(b, left);

        let before = harness.snapshot();
        harness.apply(vec![Msg::SetFlowMode(true)]);
        let flow = harness.snapshot();
        let sections: Vec<_> = flow
            .flow_sections
            .iter()
            .map(|section| (section.title.as_deref(), section.blocks.as_slice()))
            .collect();
        assert_eq!(
            sections,
            [
                (None, &[intro][..]),
                (Some("Data"), &[shared]),
                (None, &[private, a, left, right]),
                (None, &[b]),
                (Some("Other blocks"), &[loose]),
            ]
        );
        assert_eq!(flow.arrows, before.arrows);
        for block in &flow.blocks {
            assert_eq!(
                block.pos,
                before
                    .blocks
                    .iter()
                    .find(|old| old.id == block.id)
                    .unwrap()
                    .pos
            );
        }
        let downstream = harness.block(b);
        let jump_targets: Vec<_> = downstream
            .flow
            .chips
            .iter()
            .map(|chip| chip.target)
            .collect();
        assert_eq!(jump_targets, [Some(shared), Some(left)]);
        assert_eq!(
            harness.block(left).flow.table_summary.as_deref(),
            Some("left · 1 row · 1 column · Current result")
        );
        assert_eq!(harness.block(private).flow.rows, Some(5));
        harness.apply(vec![
            Msg::ToggleFlowPreview(private),
            Msg::SetFlowMode(false),
            Msg::SetFlowMode(true),
        ]);
        assert_eq!(harness.block(private).flow.rows, Some(6));

        harness.commit(
            a,
            BlockContent::Code(
                "def transform(inputs):\n    return table(columns=[\"n\"], rows=[[1]])".into(),
            ),
        );
        assert!(
            harness
                .block(right)
                .flow
                .output_status
                .unwrap()
                .text
                .contains("Out of date")
        );
        harness.run(a);
        assert!(
            harness
                .block(right)
                .flow
                .output_status
                .unwrap()
                .text
                .contains("Output not returned")
        );
    }

    /// End-to-end have/want loop driven by the role picker: a plain input
    /// table becomes a want, a run verifies it, re-roling removes the badge,
    /// invalid roles are refused, and the role survives reopening.
    #[test]
    fn the_role_picker_turns_a_table_into_a_want_and_a_run_verifies_it() {
        let mut harness = Harness::new();
        let orders = harness.orders();
        let want = harness.add_table(&["sku", "total"], &[&["A-100", "50.0"], &["B-205", "60.0"]]);

        // Lua offers the four pickable roles with explanations, marks the
        // current one, and never offers `derived`.
        let choices = harness.block(want).role_choices;
        assert_eq!(
            choices.iter().map(|c| c.role.as_str()).collect::<Vec<_>>(),
            ["have", "want", "input", "note"]
        );
        assert!(choices.iter().all(|c| !c.hint.is_empty()));
        assert!(choices.iter().find(|c| c.role == "input").unwrap().checked);

        harness.apply(vec![Msg::SetRole {
            id: want,
            role: "want".into(),
        }]);
        assert_eq!(harness.block(want).role, BlockRole::Want);
        assert_eq!(harness.block(want).badge.unwrap().text, "no match yet");

        let code = harness.add_code(&line_totals(orders));
        harness.connect(code, orders);
        harness.run(code);
        let derived = harness.outputs(code)[0].1;
        assert_eq!(harness.block(derived).badge.unwrap().text, "✓ VERIFIED");
        assert_eq!(harness.block(want).badge.unwrap().text, "✓ VERIFIED");

        // Runs set derived; the picker cannot, and code keeps its role.
        harness.apply(vec![Msg::SetRole {
            id: want,
            role: "derived".into(),
        }]);
        assert_eq!(harness.block(want).role, BlockRole::Want);
        harness.apply(vec![Msg::SetRole {
            id: code,
            role: "want".into(),
        }]);
        assert_eq!(harness.block(code).role, BlockRole::Transform);

        // Re-roling drops the badge; setting want again restores it.
        harness.apply(vec![Msg::SetRole {
            id: want,
            role: "input".into(),
        }]);
        assert!(harness.block(want).badge.is_none());
        harness.apply(vec![Msg::SetRole {
            id: want,
            role: "want".into(),
        }]);
        assert_eq!(harness.block(want).badge.unwrap().text, "✓ VERIFIED");

        let folder = harness.release_folder();
        drop(harness);
        let mut restored = Workspace::open(folder.path(), Start::Blank).unwrap();
        let snapshot = restored.snapshot().unwrap();
        let restored_want = snapshot.blocks.iter().find(|b| b.id == want).unwrap();
        assert_eq!(restored_want.role, BlockRole::Want);
        assert_eq!(restored_want.badge.as_ref().unwrap().text, "no match yet");
        restored.apply(&[Msg::RunCode(code)]).unwrap();
        restored.wait_for_runs(WAIT).unwrap();
        let snapshot = restored.snapshot().unwrap();
        assert_eq!(
            snapshot
                .blocks
                .iter()
                .find(|b| b.id == want)
                .unwrap()
                .badge
                .as_ref()
                .unwrap()
                .text,
            "✓ VERIFIED"
        );
    }

    /// End-to-end Examples: "New example" makes a frame with a have table,
    /// a want table and a note in two lanes; the frame is stored in the
    /// manifest with member UUIDs, survives reopening, and deleting it
    /// keeps its tables. "Make example" wraps loose tables and never code.
    #[test]
    fn example_frames_group_tables_and_survive_reopening() {
        let mut harness = Harness::new();
        let orders = harness.orders();
        let code = harness.add_code(&line_totals(orders));

        harness.apply(vec![Msg::NewExample]);
        let snapshot = harness.snapshot();
        assert_eq!(snapshot.examples.len(), 1);
        let example = snapshot.examples[0].clone();
        assert_eq!(example.members.len(), 3);
        assert_eq!(example.compare, "exact");
        assert_eq!(example.hints, Vec::<String>::new());
        assert!(example.label.starts_with("Example · "));
        assert!(example.width > 0.0 && example.height > 0.0);

        // One note, one have table and one want table, all members.
        let members: Vec<_> = example
            .members
            .iter()
            .map(|id| snapshot.blocks.iter().find(|b| b.id == *id).unwrap())
            .collect();
        let roles: Vec<_> = members
            .iter()
            .map(|block| (block.kind, block.role.clone()))
            .collect();
        assert!(roles.contains(&(BlockKind::Text, BlockRole::Note)));
        assert!(roles.contains(&(BlockKind::Table, BlockRole::Have)));
        assert!(roles.contains(&(BlockKind::Table, BlockRole::Want)));
        assert_eq!(roles.len(), 3);

        // The frame wraps its members; the new tables sit inside the frame.
        for member in &members {
            assert!(member.pos.x >= example.x && member.pos.y >= example.y);
            assert!(member.pos.x + member.size.x <= example.x + example.width);
            assert!(member.pos.y + member.size.y <= example.y + example.height);
        }

        // A frame with only one lane says what it is missing.
        harness.apply(vec![Msg::MakeExample {
            member_ids: vec![orders, code],
            ask_roles: false,
        }]);
        let snapshot = harness.snapshot();
        assert_eq!(snapshot.examples.len(), 2);
        let made = snapshot.examples[1].clone();
        assert_eq!(made.members, vec![orders]);
        assert_eq!(
            snapshot
                .blocks
                .iter()
                .find(|b| b.id == orders)
                .unwrap()
                .role,
            BlockRole::Have
        );
        assert_eq!(made.hints, vec!["Add a want table".to_owned()]);

        // Delete the frame: the blocks stay.
        let frame_id = example.id.clone();
        harness.apply(vec![Msg::DeleteExample {
            example_id: frame_id,
        }]);
        let snapshot = harness.snapshot();
        assert_eq!(snapshot.examples.len(), 1);
        assert_eq!(snapshot.blocks.len(), 5);

        // The remaining frame is in the manifest and survives reopening.
        let folder = harness.release_folder();
        let manifest_path = folder.path().join(".canvas.yaml");
        let deadline = std::time::Instant::now() + WAIT;
        let manifest = loop {
            if let Ok(manifest) = CanvasManifest::load(&manifest_path)
                && manifest.examples.len() == 1
            {
                break manifest;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "canvas with example was not saved"
            );
            thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(manifest.examples.len(), 1);
        assert_eq!(manifest.examples[0].id, made.id);
        assert_eq!(manifest.examples[0].members.len(), 1);
        let member_uuid = manifest
            .blocks
            .iter()
            .find(|b| b.id == Some(orders))
            .unwrap()
            .uuid;
        assert_eq!(manifest.examples[0].members[0], member_uuid);
        drop(harness);

        let restored = Workspace::open(folder.path(), Start::Blank).unwrap();
        let snapshot = restored.snapshot().unwrap();
        assert_eq!(snapshot.examples.len(), 1);
        assert_eq!(snapshot.examples[0].id, made.id);
        assert_eq!(snapshot.examples[0].members, vec![orders]);
        assert_eq!(
            snapshot
                .blocks
                .iter()
                .find(|b| b.id == orders)
                .unwrap()
                .role,
            BlockRole::Have
        );
    }

    /// A want that differs from the closest derived table says why, using
    /// the Rust diff engine on typed tables: missing columns, differing
    /// rows, and the compared table in the hover hint.
    #[test]
    fn a_want_mismatch_explains_which_columns_differ() {
        let mut harness = Harness::new();
        let orders = harness.orders();
        let code = harness.add_code(&line_totals(orders));
        harness.connect(code, orders);
        harness.run(code);
        let derived = harness.outputs(code)[0].1;

        // A want with the right values but an extra column the result lacks.
        let want = harness.add_table(
            &["sku", "total", "note"],
            &[&["A-100", "50.0", "x"], &["B-205", "60.0", "y"]],
        );
        harness.apply(vec![Msg::SetRole {
            id: want,
            role: "want".into(),
        }]);
        let badge = harness.block(want).badge.unwrap();
        assert_eq!(badge.text, "✗ missing column note");
        let hint = badge.hint.unwrap();
        assert!(hint.contains("Compared with derived Table #"), "{hint}");
        assert!(hint.contains("missing column note"), "{hint}");
        let compare = |action: &str| Msg::SetWantDiff {
            id: want,
            action: action.into(),
        };
        harness.apply(vec![compare("open")]);
        let snapshot = harness.snapshot();
        let diff = snapshot.want_diff_view.as_ref().unwrap();
        assert_eq!(diff.expected_id, Some(want));
        assert_eq!(diff.actual_id, Some(derived));
        assert_eq!(diff.expected_marks.columns[0].column, 2);
        assert_eq!(
            diff.actual_marks.caption.as_deref(),
            Some("Missing columns: note")
        );

        // Both panes paint the same data row at the same height. The current
        // difference describes a missing column, so these cells come from
        // the full tables themselves.
        for width in [420.0, 1280.0] {
            let ctx = egui::Context::default();
            let render = |time| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 740.0),
                        )),
                        time: Some(time),
                        ..Default::default()
                    },
                    |ctx| crate::flow::comparison::show_want(ctx, &snapshot, &mut Vec::new()),
                )
            };
            let _ = render(1.0);
            let painted: Vec<_> = render(1.1)
                .shapes
                .into_iter()
                .filter_map(|item| match item.shape {
                    egui::Shape::Text(text)
                        if matches!(text.galley.job.text.as_str(), "x" | "A-100")
                            && item.clip_rect.contains(text.pos) =>
                    {
                        Some((text.galley.job.text.clone(), text.pos))
                    }
                    _ => None,
                })
                .collect();
            let expected = painted
                .iter()
                .find(|(text, _)| text == "x")
                .map(|(_, pos)| pos);
            let actual = painted
                .iter()
                .rfind(|(text, _)| text == "A-100")
                .map(|(_, pos)| pos);
            let (Some(expected), Some(actual)) = (expected, actual) else {
                panic!("{width}: {painted:?}");
            };
            assert!((expected.y - actual.y).abs() < 1.0, "{painted:?}");
            assert!(expected.x < actual.x, "{painted:?}");
        }

        // A want that differs in a cell explains the row difference.
        harness.commit(
            want,
            table(&["sku", "total"], &[&["A-100", "51.0"], &["B-205", "60.0"]]),
        );
        let badge = harness.block(want).badge.unwrap();
        assert_eq!(badge.text, "✗ 1 of 2 rows differ");
        let hint = badge.hint.unwrap();
        assert!(hint.contains("Compared with derived Table #"), "{hint}");
        let marks = harness.block(derived).diff_marks.unwrap();
        assert_eq!(marks.cells[0].column, 1);
        assert!(marks.cells[0].badge.text.contains("Expected: 51.0"));
        assert!(marks.cells[0].badge.text.contains("Actual: 50.0"));
        harness.commit(
            code,
            BlockContent::Code("def transform(inputs):\n    return None".into()),
        );
        assert!(harness.snapshot().want_diff_view.is_none());
        assert!(harness.block(derived).diff_marks.is_none());
    }

    /// Simple mode is the default: Canvas headers are the block's title (or
    /// its kind when untitled), while the full technical header stays one
    /// hover away in `detail`. View → Show technical details swaps the
    /// technical label in and out from Lua, for every block at once.
    #[test]
    fn simple_headers_hide_technical_details_until_toggled() {
        let mut harness = Harness::open(Start::Example);
        assert!(!harness.snapshot().technical);

        let orders = harness.titled("Orders");
        assert_eq!(orders.label, "Orders");
        assert!(orders.detail.contains("Table #"), "{}", orders.detail);
        assert!(orders.detail.contains("have"), "{}", orders.detail);
        assert_ne!(orders.label, orders.detail);

        // An untitled block falls back to its kind, still without numbers.
        let untitled = harness
            .snapshot()
            .blocks
            .into_iter()
            .filter(|block| block.title.as_deref().is_none_or(str::is_empty))
            .collect::<Vec<_>>();
        if let Some(block) = untitled.first() {
            assert_eq!(block.label, block.label.trim_end_matches(" · editing"));
            assert!(!block.label.contains('#'), "{}", block.label);
        }
        let code = harness
            .snapshot()
            .blocks
            .into_iter()
            .find(|block| block.kind == BlockKind::Code)
            .unwrap();
        assert!(!code.label.contains("transform"), "{}", code.label);
        assert!(code.detail.contains("transform"), "{}", code.detail);
        assert!(code.detail.contains('#'), "{}", code.detail);

        // Toggle technical details on: the label becomes the technical form.
        harness.apply(vec![Msg::SetTechnical(true)]);
        assert!(harness.snapshot().technical);
        let technical = harness.titled("Orders");
        assert_eq!(technical.label, technical.detail);
        assert!(technical.label.contains("Table #"), "{}", technical.label);
        let technical_code = harness
            .snapshot()
            .blocks
            .into_iter()
            .find(|block| block.kind == BlockKind::Code)
            .unwrap();
        assert_eq!(technical_code.label, technical_code.detail);

        // And off again: simple labels return.
        harness.apply(vec![Msg::SetTechnical(false)]);
        assert!(!harness.snapshot().technical);
        assert_eq!(harness.titled("Orders").label, "Orders");
    }

    /// Every starter runs as inserted, on number-and-text tables and on
    /// text-only tables.
    #[test]
    fn every_starter_runs_on_the_tables_it_is_given() {
        let mut harness = Harness::new();
        let orders = harness.add_table(
            &["order_id", "customer", "sku", "qty", "unit_price"],
            &[
                &["1001", "Ana", "A-100", "4", "12.50"],
                &["1002", "Ben", "B-205", "", "30.00"],
                &["1003", "Ben", "A-100", "2", "12.50"],
            ],
        );
        let products = harness.add_table(
            &["sku", "name"],
            &[&["A-100", "Desk lamp"], &["B-205", "Office chair"]],
        );
        let people = harness.add_table(
            &["name", "city"],
            &[&["Ana", "Oslo"], &["Ben", ""], &["Chen", "Lima"]],
        );
        let cities = harness.add_table(&["city", "country"], &[&["Oslo", "Norway"]]);

        let snippets: Vec<String> = harness
            .snapshot()
            .snippets
            .into_iter()
            .map(|snippet| snippet.id)
            .collect();
        for (first, second) in [(orders, products), (people, cities)] {
            for snippet in &snippets {
                let code = harness
                    .add_code("def transform(inputs):\n    return table(columns=[], rows=[])");
                harness.connect(code, first);
                harness.connect(code, second);
                harness.apply(vec![
                    Msg::InsertSnippet {
                        code_id: code,
                        snippet: snippet.clone(),
                    },
                    Msg::CommitEdit(code),
                ]);
                harness.run(code);
                let run = harness.run_state(code);
                let BlockContent::Code(source) = harness.block(code).content else {
                    unreachable!()
                };
                assert_eq!(
                    run.status,
                    RunStatus::Ok,
                    "starter {snippet}: {:?}\n{source}",
                    run.message
                );
            }
        }
    }

    /// End-to-end Have → Want bridge: an Example's Have and Want are paired
    /// explicitly, the bridge starts with one empty step and a goal bar
    /// saying "Not run yet"; suggested steps from the diff are applied one
    /// click at a time (each writes plain Starlark from the snippet library),
    /// the goal turns to ✓, Flow order pins Have at the top and Want at the
    /// bottom, and the bridge (steps, pairing, auto-run) survives reopening.
    #[test]
    fn a_bridge_reaches_match_through_suggested_steps_and_reopens() {
        let mut harness = Harness::new();
        let orders = harness.orders();
        let want = harness.add_table(&["sku", "total"], &[&["A-100", "50.0"], &["B-205", "60.0"]]);
        harness.apply(vec![Msg::SetRole {
            id: want,
            role: "want".into(),
        }]);
        harness.apply(vec![Msg::MakeExample {
            member_ids: vec![orders, want],
            ask_roles: false,
        }]);
        let example = harness.snapshot().examples[0].clone();
        assert_eq!(example.members.len(), 2);

        harness.apply(vec![Msg::NewBridge {
            example_id: Some(example.id.clone()),
        }]);
        let snapshot = harness.snapshot();
        assert!(snapshot.flow_mode, "a bridge opens in Flow");
        assert_eq!(snapshot.bridges.len(), 1);
        let bridge = snapshot.bridges[0].clone();
        assert_eq!(bridge.have_ids, vec![orders]);
        assert_eq!(bridge.want_id, Some(want));
        assert_eq!(bridge.step_ids.len(), 1);
        assert!(bridge.paired_label.starts_with("Compared with: "));
        assert_eq!(
            bridge.goal.as_ref().unwrap().text,
            "Not run yet · compared with Table #2"
        );
        assert!(bridge.auto_run);
        let step1 = bridge.step_ids[0];

        // Step 1 reads the Have table; pairing is explicit, never inferred.
        let have_binding = snapshot
            .arrows
            .iter()
            .find(|arrow| arrow.from == orders && arrow.to == step1)
            .map(|arrow| arrow.binding.clone())
            .expect("step 1 reads the Have table");

        // Pin order: Have first, Want last, the step between.
        let order = &snapshot.flow_order;
        assert_eq!(order.first(), Some(&orders));
        assert_eq!(order.last(), Some(&want));
        assert!(order.iter().position(|id| *id == step1).is_some());

        // Step 1 copies every column: the result is missing `total` and has
        // two extra columns, so the goal bar says how far off it is.
        let source1 = format!(
            "def transform(inputs):\n    rows = []\n    for row in inputs.{have_binding}.rows:\n        rows.append([row[\"sku\"], row[\"qty\"], row[\"price\"]])\n    return table(columns=[\"sku\", \"qty\", \"price\"], rows=rows)"
        );
        harness.apply(vec![
            Msg::BeginEdit(step1),
            Msg::SetDraft {
                id: step1,
                content: BlockContent::Code(source1),
            },
            Msg::CommitEdit(step1),
        ]);
        harness.run(step1);
        let snapshot = harness.snapshot();
        let bridge = snapshot.bridges[0].clone();
        let goal = bridge.goal.as_ref().unwrap().text.clone();
        assert!(goal.starts_with("✗ "), "{goal}");
        assert!(goal.contains("columns match"), "{goal}");
        let suggestion_ids: Vec<_> = bridge
            .suggestions
            .iter()
            .map(|suggestion| suggestion.id.clone())
            .collect();
        assert!(
            suggestion_ids.contains(&"add_column_total".to_owned()),
            "{suggestion_ids:?}"
        );
        assert!(
            suggestion_ids.contains(&"choose_columns".to_owned()),
            "{suggestion_ids:?}"
        );
        let step1_chip = bridge.step_chips.get(&step1.to_string()).cloned();
        assert!(
            step1_chip
                .as_deref()
                .is_some_and(|chip| chip.contains("want columns match")),
            "{step1_chip:?}"
        );

        // Click "Add column total": a step is inserted after step 1, writes
        // plain Starlark from the snippet library, and starts editing.
        harness.apply(vec![Msg::BridgeSuggestion {
            bridge_id: bridge.id.clone(),
            suggestion_id: "add_column_total".into(),
        }]);
        let snapshot = harness.snapshot();
        let bridge = snapshot.bridges[0].clone();
        assert_eq!(bridge.step_ids.len(), 2);
        let step2 = bridge.step_ids[1];
        let step2_block = snapshot.blocks.iter().find(|b| b.id == step2).unwrap();
        assert_eq!(step2_block.title.as_deref(), Some("Add column total"));
        assert!(
            step2_block.edit_mode,
            "Show code opens the suggested step for editing"
        );
        let BlockContent::Code(draft) = step2_block.draft.clone().unwrap() else {
            panic!("a suggested step drafts code");
        };
        assert!(draft.contains("row[\"qty\"] * row[\"price\"]"), "{draft}");
        assert!(
            draft.contains("columns=source.columns + [\"total\"]"),
            "{draft}"
        );
        // The chain now feeds step 2 from step 1's result.
        let step1_result = snapshot
            .arrows
            .iter()
            .find(|arrow| arrow.from == step1 && arrow.binding == "result")
            .map(|arrow| arrow.to)
            .expect("step 1 has a result");
        assert!(
            snapshot
                .arrows
                .iter()
                .any(|arrow| { arrow.from == step1_result && arrow.to == step2 })
        );

        // Commit and run step 2: `total` now matches, `qty` and `price` are
        // extra columns, so the next suggestion is "Choose columns".
        harness.apply(vec![Msg::CommitEdit(step2), Msg::RunCode(step2)]);
        harness.workspace.wait_for_runs(WAIT).unwrap();
        let snapshot = harness.snapshot();
        let bridge = snapshot.bridges[0].clone();
        let goal = bridge.goal.as_ref().unwrap().text.clone();
        assert!(goal.starts_with("✗ "), "{goal}");
        assert!(goal.contains("2 of 4 columns match"), "{goal}");
        let suggestion_ids: Vec<_> = bridge
            .suggestions
            .iter()
            .map(|suggestion| suggestion.id.clone())
            .collect();
        assert!(
            suggestion_ids.contains(&"choose_columns".to_owned()),
            "{suggestion_ids:?}"
        );

        harness.apply(vec![Msg::BridgeSuggestion {
            bridge_id: bridge.id.clone(),
            suggestion_id: "choose_columns".into(),
        }]);
        let snapshot = harness.snapshot();
        let bridge = snapshot.bridges[0].clone();
        assert_eq!(bridge.step_ids.len(), 3);
        let step3 = bridge.step_ids[2];
        harness.apply(vec![Msg::CommitEdit(step3), Msg::RunCode(step3)]);
        harness.workspace.wait_for_runs(WAIT).unwrap();
        let snapshot = harness.snapshot();
        let bridge = snapshot.bridges[0].clone();
        assert_eq!(
            bridge.goal.as_ref().unwrap().text,
            "✓ Matches Table #2",
            "goal bar turns green"
        );
        assert!(bridge.suggestions.is_empty());
        assert_eq!(
            bridge
                .step_chips
                .get(&step3.to_string())
                .map(String::as_str),
            Some("✓ matches the want")
        );
        // Pin order stays: Have at the top, Want at the bottom.
        let order = &snapshot.flow_order;
        assert_eq!(order.first(), Some(&orders));
        assert_eq!(order.last(), Some(&want));
        // The goal compares the last step's result, so earlier steps are in
        // order too.
        let positions: Vec<usize> = [step1, step2, step3]
            .iter()
            .map(|id| order.iter().position(|x| x == id).unwrap())
            .collect();
        assert!(positions[0] < positions[1] && positions[1] < positions[2]);

        // The manifest stores the bridge by UUID and it survives reopening.
        let folder = harness.release_folder();
        drop(harness);
        let manifest = CanvasManifest::load(folder.path().join(".canvas.yaml")).unwrap();
        assert_eq!(manifest.bridges.len(), 1);
        assert_eq!(manifest.bridges[0].id, bridge.id);
        assert_eq!(manifest.bridges[0].steps.len(), 3);
        let restored = Workspace::open(folder.path(), Start::Blank).unwrap();
        let snapshot = restored.snapshot().unwrap();
        assert_eq!(snapshot.bridges.len(), 1);
        let restored_bridge = &snapshot.bridges[0];
        assert_eq!(restored_bridge.id, bridge.id);
        assert_eq!(restored_bridge.step_ids, vec![step1, step2, step3]);
        assert_eq!(restored_bridge.have_ids, vec![orders]);
        assert_eq!(restored_bridge.want_id, Some(want));
        assert_eq!(
            restored_bridge.goal.as_ref().unwrap().text,
            "Out of date · run the steps again to compare"
        );
    }

    /// Bridge step controls keep the explicit pairing when steps are added,
    /// reordered or removed; "New bridge" without an example makes a new
    /// Example with one empty step; "Make example from selection" asks for
    /// the role of each table still on the default role, and moving an
    /// Example frame moves its members with it.
    #[test]
    fn bridge_step_controls_pairing_and_example_roles_and_moves() {
        let mut harness = Harness::new();

        // New bridge with no example: a new Example with Have, Want and a note,
        // plus one empty step in Flow.
        harness.apply(vec![Msg::NewBridge { example_id: None }]);
        let snapshot = harness.snapshot();
        assert!(snapshot.flow_mode);
        let bridge = snapshot.bridges[0].clone();
        assert_eq!(bridge.have_ids.len(), 1);
        assert!(bridge.want_id.is_some());
        assert_eq!(bridge.step_ids.len(), 1);
        assert!(bridge.auto_run);
        let want = bridge.want_id.unwrap();
        let step1 = bridge.step_ids[0];

        // Reorder and remove keep the pairing.
        let step2 = {
            harness.apply(vec![Msg::AddBridgeStep {
                bridge_id: bridge.id.clone(),
                after_step: Some(step1),
            }]);
            let snapshot = harness.snapshot();
            assert_eq!(snapshot.bridges[0].step_ids.len(), 2);
            assert_eq!(snapshot.bridges[0].want_id, Some(want));
            snapshot.bridges[0].step_ids[1]
        };
        harness.apply(vec![Msg::MoveBridgeStep {
            bridge_id: bridge.id.clone(),
            step_id: step2,
            to_index: 1,
        }]);
        let snapshot = harness.snapshot();
        assert_eq!(snapshot.bridges[0].step_ids, vec![step2, step1]);
        assert_eq!(snapshot.bridges[0].want_id, Some(want));
        // The first step now reads the Have table, the second the first's result.
        let binding = |from: u64, to: u64| {
            snapshot
                .arrows
                .iter()
                .find(|arrow| arrow.from == from && arrow.to == to)
                .map(|arrow| arrow.binding.clone())
        };
        assert!(
            snapshot.bridges[0]
                .have_ids
                .iter()
                .any(|have| binding(*have, step2).is_some())
        );
        assert!(binding(step2, step1).is_none());
        harness.apply(vec![Msg::RemoveBridgeStep {
            bridge_id: bridge.id.clone(),
            step_id: step2,
        }]);
        let snapshot = harness.snapshot();
        assert_eq!(snapshot.bridges[0].step_ids, vec![step1]);
        assert_eq!(snapshot.bridges[0].want_id, Some(want));
        // The removed step's block stays on the Canvas.
        assert!(snapshot.blocks.iter().any(|block| block.id == step2));

        // Auto-run toggle is stored.
        harness.apply(vec![Msg::SetBridgeAutoRun {
            bridge_id: bridge.id.clone(),
            enabled: false,
        }]);
        assert!(!harness.snapshot().bridges[0].auto_run);

        // Moving an Example frame moves every member by the same delta.
        let example = harness.snapshot().examples[0].clone();
        let members_before: Vec<_> = example
            .members
            .iter()
            .map(|id| (*id, harness.block(*id).pos))
            .collect();
        harness.apply(vec![Msg::MoveExample {
            example_id: example.id.clone(),
            delta: egui::vec2(40.0, -15.0),
        }]);
        let moved = harness.snapshot().examples[0].clone();
        assert_eq!(moved.x, example.x + 40.0);
        assert_eq!(moved.y, example.y - 15.0);
        for (id, pos) in &members_before {
            let now = harness
                .snapshot()
                .blocks
                .iter()
                .find(|b| b.id == *id)
                .unwrap()
                .pos;
            assert_eq!(now, *pos + egui::vec2(40.0, -15.0));
        }

        // A selection of two loose tables asks for the role of each table
        // still on the default role; SetRole answers and the question clears.
        let left = harness.add_table(&["sku", "qty"], &[&["A-100", "4"]]);
        let right = harness.add_table(&["sku", "qty"], &[&["B-205", "2"]]);
        harness.apply(vec![Msg::SelectBlock {
            id: left,
            toggle: false,
        }]);
        harness.apply(vec![Msg::SelectBlock {
            id: right,
            toggle: true,
        }]);
        assert_eq!(harness.snapshot().selection, vec![left, right]);
        harness.apply(vec![Msg::MakeExample {
            member_ids: vec![left, right],
            ask_roles: true,
        }]);
        let snapshot = harness.snapshot();
        let question = snapshot.role_question.clone().expect("roles are asked");
        assert_eq!(question.table_ids, vec![left, right]);
        assert_eq!(snapshot.examples.len(), 2);
        harness.apply(vec![Msg::SetRole {
            id: left,
            role: "have".into(),
        }]);
        assert_eq!(
            harness.snapshot().role_question.unwrap().table_ids,
            vec![right]
        );
        harness.apply(vec![Msg::SetRole {
            id: right,
            role: "want".into(),
        }]);
        let snapshot = harness.snapshot();
        assert!(snapshot.role_question.is_none());
        assert_eq!(harness.block(right).role, BlockRole::Want);
    }

    /// `canvas verify <folder>` (via `verify_folder`): a folder whose
    /// bridge reaches ✓ passes; the unsolved example canvas fails with the
    /// goal's diff summary; a folder without a canvas is an error, not a pass.
    #[test]
    fn verify_folder_passes_a_solved_bridge_and_fails_a_gap() {
        let folder = TempWorkspace::new();
        // The unsolved example bridge is a failure, with the gap in words.
        {
            let mut workspace = Workspace::open(folder.path(), Start::Example).unwrap();
            workspace.apply(&[Msg::SetFlowMode(true)]).unwrap();
            workspace.wait_for_runs(WAIT).unwrap();
        }
        let (passed, lines) = verify_folder(folder.path()).unwrap();
        assert!(!passed, "{lines:?}");
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("✗ Order line totals: "), "{lines:?}");

        // Solve the bridge through the suggestions, then verify again.
        let mut harness = Harness::open(Start::Example);
        harness.workspace.wait_for_runs(WAIT).unwrap();
        let step = harness.snapshot().bridges[0].step_ids[0];
        harness.run(step);
        for _ in 0..8 {
            let snapshot = harness.snapshot();
            let bridge = snapshot.bridges[0].clone();
            if bridge
                .goal
                .as_ref()
                .is_some_and(|goal| goal.tone == Tone::Ok)
            {
                break;
            }
            let suggestion = bridge.suggestions[0].id.clone();
            harness.apply(vec![Msg::BridgeSuggestion {
                bridge_id: bridge.id.clone(),
                suggestion_id: suggestion,
            }]);
            let step = harness.snapshot().bridges[0]
                .step_ids
                .last()
                .copied()
                .unwrap();
            harness.apply(vec![Msg::CommitEdit(step), Msg::RunCode(step)]);
            harness.workspace.wait_for_runs(WAIT).unwrap();
        }
        let solved_folder = harness.release_folder();
        drop(harness);
        let (passed, lines) = verify_folder(solved_folder.path()).unwrap();
        assert!(passed, "{lines:?}");
        assert_eq!(
            lines,
            vec!["✓ Order line totals: ✓ Matches Expected line totals".to_owned()]
        );

        // No canvas at all is an error.
        let empty = TempWorkspace::new();
        assert!(verify_folder(empty.path()).is_err());
    }

    /// The example canvas ships a bridge (Orders → Expected line totals,
    /// one empty step). Running the empty step shows the gap, and clicking
    /// the suggested next steps in order — copied columns, add the
    /// computed `line_total`, choose the want's columns — ends with ✓.
    #[test]
    fn the_example_bridge_reaches_match_through_suggested_steps() {
        let mut harness = Harness::open(Start::Example);
        harness.workspace.wait_for_runs(WAIT).unwrap();
        let snapshot = harness.snapshot();
        let positions_before: Vec<_> = snapshot
            .blocks
            .iter()
            .map(|block| (block.id, block.pos))
            .collect();
        assert_eq!(snapshot.bridges.len(), 1);
        let bridge = snapshot.bridges[0].clone();
        assert_eq!(bridge.title, "Order line totals");
        let orders = harness.titled("Orders").id;
        let want = harness.titled("Expected line totals").id;
        assert_eq!(bridge.have_ids, vec![orders]);
        assert_eq!(bridge.want_id, Some(want));
        assert_eq!(bridge.step_ids.len(), 1);
        let step = bridge.step_ids[0];
        // The Example frame holds the Have and the Want tables.
        assert_eq!(snapshot.examples.len(), 1);
        assert_eq!(snapshot.examples[0].title, "Order line totals");
        assert!(snapshot.examples[0].members.contains(&orders));
        assert!(snapshot.examples[0].members.contains(&want));

        // The empty step runs and returns no columns: the goal bar shows the
        // gap and the first suggestion fills the step from the Have columns.
        harness.run(step);
        let snapshot = harness.snapshot();
        let bridge = snapshot.bridges[0].clone();
        assert!(
            bridge.goal.as_ref().unwrap().text.starts_with("✗ "),
            "{:?}",
            bridge.goal
        );
        assert_eq!(bridge.suggestions[0].id, "copy_columns");
        assert_eq!(bridge.suggestions[0].text, "Start from the Orders columns");

        // Click the suggestions in order until the goal turns ✓.
        let mut applied = Vec::new();
        for _ in 0..8 {
            let snapshot = harness.snapshot();
            let bridge = snapshot.bridges[0].clone();
            let goal = bridge.goal.as_ref().unwrap();
            if goal.tone == Tone::Ok {
                break;
            }
            let Some(suggestion) = bridge.suggestions.first() else {
                panic!("no suggestion left; goal: {}", goal.text);
            };
            applied.push(suggestion.id.clone());
            harness.apply(vec![Msg::BridgeSuggestion {
                bridge_id: bridge.id.clone(),
                suggestion_id: suggestion.id.clone(),
            }]);
            let step = harness.snapshot().bridges[0]
                .step_ids
                .last()
                .copied()
                .unwrap();
            harness.apply(vec![Msg::CommitEdit(step), Msg::RunCode(step)]);
            harness.workspace.wait_for_runs(WAIT).unwrap();
        }
        assert_eq!(
            applied,
            vec!["copy_columns", "add_column_line_total", "choose_columns"]
        );
        let snapshot = harness.snapshot();
        let bridge = snapshot.bridges[0].clone();
        assert_eq!(
            bridge.goal.as_ref().unwrap().text,
            "✓ Matches Expected line totals"
        );
        assert_eq!(bridge.goal.as_ref().unwrap().tone, Tone::Ok);
        assert!(bridge.suggestions.is_empty());
        assert_eq!(bridge.want_id, Some(want));
        // The saved canvas positions did not move while the bridge grew.
        for (id, pos) in &positions_before {
            assert_eq!(harness.block(*id).pos, *pos);
        }
        // The bridge is part of the manifest and reopens: the first
        // suggestion filled the empty step in, the other two added steps.
        let folder = harness.release_folder();
        drop(harness);
        let manifest = CanvasManifest::load(folder.path().join(".canvas.yaml")).unwrap();
        assert_eq!(manifest.bridges.len(), 1);
        assert_eq!(manifest.bridges[0].steps.len(), 3);
        let reopened = Workspace::open(folder.path(), Start::Blank).unwrap();
        let snapshot = reopened.snapshot().unwrap();
        assert_eq!(
            snapshot.bridges[0].goal.as_ref().unwrap().text,
            "Out of date · run the steps again to compare"
        );
    }

    #[test]
    fn bridge_comparison_navigates_differences_and_rejects_old_results() {
        let mut harness = Harness::new();
        let have = harness.orders();
        let want = harness.add_table(&["qty", "missing"], &[&["007", "x"]]);
        harness.apply(vec![
            Msg::SetRole {
                id: want,
                role: "want".into(),
            },
            Msg::MakeExample {
                member_ids: vec![have, want],
                ask_roles: false,
            },
        ]);
        let example = harness.snapshot().examples[0].id.clone();
        harness.apply(vec![Msg::NewBridge {
            example_id: Some(example),
        }]);
        let bridge = harness.snapshot().bridges[0].clone();
        let step = bridge.step_ids[0];
        let comparison = |action: &str| Msg::SetBridgeDiff {
            bridge_id: bridge.id.clone(),
            action: action.into(),
        };
        harness.apply(vec![comparison("open")]);
        assert!(!harness.snapshot().bridges[0].diff_available);

        harness.commit(step, BlockContent::Code(
            "def transform(inputs):\n    return table(columns=[\"qty\", \"extra\"], rows=[[4, \"x\"], [8, \"y\"]])".into()));
        harness.run(step);
        let snapshot = harness.snapshot();
        assert!(snapshot.bridges[0].diff_available);
        harness.apply(vec![comparison("open")]);
        let first = harness.snapshot().bridges[0].diff_view.clone().unwrap();
        assert_eq!(first.description, "Missing column: missing");
        assert_eq!((&*first.expected, &*first.actual), ("Present", "Missing"));
        assert!(first.has_multiple);
        harness.apply(vec![comparison("next"), comparison("next")]);
        let type_diff = harness.snapshot().bridges[0].diff_view.clone().unwrap();
        assert_eq!(type_diff.description, "Column type: qty");
        assert_eq!(
            (&*type_diff.expected, &*type_diff.actual),
            ("text", "integer")
        );
        assert!(type_diff.explanation.contains("different types"));
        assert!(type_diff.explanation.contains("str(value)"));
        harness.apply(vec![comparison("next"), comparison("next")]);
        let extra = harness.snapshot().bridges[0].diff_view.clone().unwrap();
        assert_eq!(extra.description, "Extra row: 2");
        assert_eq!(extra.row, Some(1));
        assert!(!extra.can_next);
        assert!(extra.actual.contains("qty: 8"));
        harness.apply(vec![comparison("previous"), comparison("previous")]);
        harness.apply(vec![comparison("previous")]);
        assert_eq!(
            harness.snapshot().bridges[0]
                .diff_view
                .as_ref()
                .unwrap()
                .description,
            "Extra column: extra"
        );
        harness.apply(vec![comparison("close")]);
        assert!(harness.snapshot().bridges[0].diff_view.is_none());

        harness.commit(
            step,
            BlockContent::Code("def transform(inputs):\n    return missing_name".into()),
        );
        let stale = harness.snapshot();
        assert!(
            stale.bridges[0]
                .goal
                .as_ref()
                .unwrap()
                .text
                .starts_with("Out of date")
        );
        assert!(!stale.bridges[0].diff_available);
        assert_ne!(harness.block(want).badge.unwrap().text, "✓ VERIFIED");
        harness.run(step);
        let failed = harness.snapshot();
        assert!(
            failed.bridges[0]
                .goal
                .as_ref()
                .unwrap()
                .text
                .starts_with("A step failed")
        );
        assert!(!failed.bridges[0].diff_available);

        harness.commit(step, BlockContent::Code(
            "def transform(inputs):\n    return table(columns=[\"qty\", \"missing\"], rows=[[\"007\", \"x\"]])".into()));
        harness.run(step);
        assert!(
            harness.snapshot().bridges[0]
                .goal
                .as_ref()
                .unwrap()
                .text
                .starts_with("✓ Matches")
        );

        // A successful run that stops returning the old `result` must not
        // present that retained, previously matching table as current.
        harness.commit(step, BlockContent::Code(
            "def transform(inputs):\n    return {\"other\": table(columns=[\"qty\"], rows=[[1]])}".into()));
        assert!(
            !harness.snapshot().bridges[0]
                .step_chips
                .contains_key(&step.to_string())
        );
        harness.run(step);
        let missing_output = harness.snapshot();
        assert!(
            missing_output.bridges[0]
                .goal
                .as_ref()
                .unwrap()
                .text
                .starts_with("Output not returned")
        );
        assert!(!missing_output.bridges[0].diff_available);
    }
}
