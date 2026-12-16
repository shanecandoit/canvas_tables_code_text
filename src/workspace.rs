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
        assert_eq!(snapshot.blocks.len(), 10);
        for block in &snapshot.blocks {
            let object = harness.object(block.head_sha256.as_deref().unwrap());
            assert_eq!(object.parent_sha256, None);
        }
        assert_eq!(harness.folder().object_count(), 10);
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

        // The derived result takes the Code block's title, and hashes like
        // the want table, so both say VERIFIED.
        let line_totals = harness.titled("Line totals");
        let derived = harness.block(harness.outputs(line_totals.id)[0].1);
        assert_eq!(derived.title.as_deref(), Some("Line totals"));
        let want = harness.titled("Expected line totals");
        assert_eq!(derived.head_sha256, want.head_sha256);
        assert_eq!(derived.badge.unwrap().text, "✓ VERIFIED");
        assert_eq!(want.badge.unwrap().text, "✓ VERIFIED");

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

        // Changing an order breaks the match until Line totals runs again.
        let orders = harness.titled("Orders");
        let BlockContent::Table(mut data) = orders.content else {
            unreachable!()
        };
        data.rows[0][3] = "5".into();
        harness.commit(orders.id, BlockContent::Table(data));
        assert_eq!(harness.run_state(line_totals.id).status, RunStatus::Stale);
        harness.run(line_totals.id);
        let want = harness.titled("Expected line totals");
        // A mismatch now says why: which rows differ, from the Rust diff.
        assert_eq!(want.badge.unwrap().text, "✗ 1 of 6 rows differ");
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
        let restored = Workspace::open(folder.path(), Start::Blank).unwrap();
        let snapshot = restored.snapshot().unwrap();
        let restored_want = snapshot.blocks.iter().find(|b| b.id == want).unwrap();
        assert_eq!(restored_want.role, BlockRole::Want);
        assert_eq!(restored_want.badge.as_ref().unwrap().text, "✓ VERIFIED");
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
        let _derived = harness.outputs(code)[0].1;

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

        // A want that differs in a cell explains the row difference.
        harness.commit(
            want,
            table(&["sku", "total"], &[&["A-100", "51.0"], &["B-205", "60.0"]]),
        );
        let badge = harness.block(want).badge.unwrap();
        assert_eq!(badge.text, "✗ 1 of 2 rows differ");
        let hint = badge.hint.unwrap();
        assert!(hint.contains("Compared with derived Table #"), "{hint}");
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
}
