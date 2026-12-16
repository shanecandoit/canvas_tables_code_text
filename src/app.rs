//! Rust view snapshot and `Msg` definitions, plus the thin `eframe` shell.
//!
//! The view emits `Msg` values. Lua applies them to the authoritative
//! document; Rust converts that document to a read-only render snapshot.

use egui::{Pos2, Vec2};
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

use crate::canvas::Camera;
use crate::cas::BlockKind;
use crate::lua::Start;
use crate::manifest::BlockRole;
use crate::view;
use crate::workspace::Workspace;

/// A table stored as editable strings for the initial canvas editor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TableData {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// Editable content carried by a canvas block.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum BlockContent {
    Text(String),
    Code(String),
    Table(TableData),
}

/// One typed block in world (canvas) coordinates.
pub struct CanvasBlock {
    pub id: u64,
    pub kind: BlockKind,
    pub role: BlockRole,
    pub title: Option<String>,
    /// Top-left corner in unbounded world coordinates.
    pub pos: Pos2,
    pub size: Vec2,
    pub hidden: bool,
    pub edit_mode: bool,
    pub content: BlockContent,
    pub draft: Option<BlockContent>,
    /// Hash of the committed revision shown in Read mode.
    pub head_sha256: Option<String>,
    /// Run state of a Code block.
    pub run: Option<RunState>,
    /// Header text, such as `Line totals` in simple mode or the full
    /// technical form when View → Show technical details is on. Lua writes it.
    pub label: String,
    /// The technical header (`Code #4 · Line totals · transform · 3f9a2c1b`)
    /// for tooltips, even in simple mode.
    pub detail: String,
    /// A status badge drawn at the right of the header, such as `VERIFIED`.
    pub badge: Option<Badge>,
    /// Code blocks: the tables listed in the Inputs menu.
    pub input_choices: Vec<InputChoice>,
    /// Table blocks: the roles offered by the header's role picker.
    pub role_choices: Vec<RoleChoice>,
    /// Code blocks: one line per connected input, shown above the code.
    pub input_strip: Vec<String>,
    pub run_enabled: bool,
    pub run_hint: String,
    pub inputs_hint: String,
    pub empty_hint: Option<String>,
    pub numeric_columns: Vec<bool>,
    pub flow: FlowCell,
    pub diff_marks: Option<TableDiffMarks>,
    pub diff_action: Option<String>,
    pub diff_bridge: Option<String>,
}

impl CanvasBlock {
    pub(crate) fn open_comparison(&self) -> Msg {
        match &self.diff_bridge {
            Some(bridge_id) => Msg::SetBridgeDiff {
                bridge_id: bridge_id.clone(),
                action: "open".into(),
            },
            None => Msg::SetWantDiff {
                id: self.id,
                action: "open".into(),
            },
        }
    }
}

/// Notebook grouping and cell presentation are projected by Lua.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FlowSection {
    pub title: Option<String>,
    pub blocks: Vec<u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FlowCell {
    pub title: String,
    pub marker: Option<Badge>,
    #[serde(default)]
    pub chips: Vec<FlowChip>,
    pub hint: Option<String>,
    pub rows: Option<usize>,
    pub table_summary: Option<String>,
    pub toggle_preview: Option<String>,
    pub note_preview: Option<String>,
    pub output_status: Option<Badge>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FlowChip {
    pub text: String,
    pub hint: String,
    pub target: Option<u64>,
}

/// How a status should look. Lua picks it; the view maps it to a color.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    #[default]
    Muted,
    /// Work in progress: drawn with a spinner.
    Busy,
    Ok,
    Warn,
    Error,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Badge {
    pub text: String,
    #[serde(default)]
    pub tone: Tone,
    #[serde(default)]
    pub hint: Option<String>,
}

/// One table in a Code block's Inputs menu.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InputChoice {
    pub table_id: u64,
    pub label: String,
    pub checked: bool,
    pub enabled: bool,
}

/// One role in a table's header role picker. Lua writes the label and the
/// one-line explanation; `derived` is never offered because runs set it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoleChoice {
    pub role: String,
    pub label: String,
    pub hint: String,
    pub checked: bool,
}

/// A starter program offered in a Code block's Snippets menu.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SnippetInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub hint: String,
}

/// A dataflow connection: a table feeding a Code block, or a Code block
/// writing a table. `binding` is the Starlark name on the Code side.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Arrow {
    pub id: u64,
    pub from: u64,
    pub to: u64,
    pub binding: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunStatus {
    /// Never run.
    Idle,
    Running,
    Ok,
    Error,
    /// Code or inputs changed since the last run.
    Stale,
}

/// A Code block's run state. Lua writes the text; the view draws it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunState {
    pub status: RunStatus,
    /// Short status next to the Run button, such as `✓ done · 6 rows × 4 cols · 2 ms`.
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub tone: Tone,
    /// Shown when hovering the status.
    #[serde(default)]
    pub hint: Option<String>,
    /// The error shown in a panel under the code.
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub cache_hit: bool,
}

/// A finished Starlark run, reported back to the Lua document.
#[derive(Clone, Debug)]
pub struct RunResult {
    pub code_id: u64,
    pub error: Option<String>,
    pub cache_hit: bool,
    /// Time spent evaluating; zero when the result came from the cache.
    pub elapsed_ms: f64,
    pub outputs: Vec<RunOutput>,
}

/// A table revision a run produced for one output binding. A binding with
/// no output block yet comes with a fresh `uuid`; Lua places a block for it.
#[derive(Clone, Debug, Serialize)]
pub struct RunOutput {
    pub binding: String,
    pub uuid: String,
    pub sha256: String,
    pub content: BlockContent,
}

/// Read-only Rust projection of the Lua-owned document for rendering.
pub struct RenderSnapshot {
    pub blocks: Vec<CanvasBlock>,
    pub arrows: Vec<Arrow>,
    pub camera: Camera,
    /// A short message for the user, such as why a connection was refused.
    pub notice: Option<String>,
    /// Starter programs for the Code block Snippets menu.
    pub snippets: Vec<SnippetInfo>,
    /// UI scale (egui zoom factor), chosen in Lua.
    pub ui_scale: f32,
    /// The scale control's text, such as `110%`.
    pub ui_scale_label: String,
    pub flow_mode: bool,
    /// View → Show technical details: Lua puts hashes, block numbers and
    /// role words back into the labels.
    pub technical: bool,
    pub flow_order: Vec<u64>,
    pub flow_sections: Vec<FlowSection>,
    pub want_diff_view: Option<TableComparisonView>,
    pub can_undo_delete: bool,
    /// Example frames drawn behind their member blocks.
    pub examples: Vec<ExampleFrame>,
    /// Bridges (an Example plus ordered Code steps), with their goal and
    /// suggestions computed in Lua. The Flow view renders a bridge page
    /// when `flow_mode` is on and there is one.
    pub bridges: Vec<BridgeView>,
    /// Index (0-based) of the active bridge in Flow, when there is one.
    pub active_bridge: Option<usize>,
    /// Tables whose role the person still needs to pick after "Make example".
    pub role_question: Option<RoleQuestion>,
    /// Blocks selected on the Canvas (Shift+Click toggles).
    pub selection: Vec<u64>,
}

/// One bridge in the render snapshot. All text and numbers are Lua's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BridgeView {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub example: String,
    #[serde(default)]
    pub have_ids: Vec<u64>,
    #[serde(default)]
    pub step_ids: Vec<u64>,
    #[serde(default)]
    pub want_id: Option<u64>,
    #[serde(default)]
    pub have_label: String,
    pub have_hint: Option<String>,
    #[serde(default)]
    pub want_label: String,
    #[serde(default)]
    pub intro_ids: Vec<u64>,
    #[serde(default)]
    pub step_groups: Vec<BridgeStepGroup>,
    #[serde(default)]
    pub other_ids: Vec<u64>,
    /// Per-step progress chips, keyed by step block id as a string.
    #[serde(default)]
    pub step_chips: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub goal: Option<Badge>,
    #[serde(default)]
    pub diff_available: bool,
    #[serde(default)]
    pub diff_action: String,
    #[serde(default)]
    pub diff_view: Option<TableComparisonView>,
    #[serde(default)]
    pub paired_label: String,
    #[serde(default)]
    pub suggestions: Vec<BridgeSuggestion>,
    #[serde(default = "default_true")]
    pub auto_run: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BridgeStepGroup {
    pub step: u64,
    pub blocks: Vec<u64>,
    pub earlier: Option<usize>,
    pub later: Option<usize>,
}

/// The currently selected difference, with its explanation supplied by Lua.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TableComparisonView {
    pub position: String,
    pub description: String,
    pub expected: String,
    pub actual: String,
    pub explanation: String,
    pub has_multiple: bool,
    pub can_previous: bool,
    pub can_next: bool,
    pub expected_id: Option<u64>,
    pub actual_id: Option<u64>,
    #[serde(default)]
    pub expected_marks: TableDiffMarks,
    #[serde(default)]
    pub actual_marks: TableDiffMarks,
    pub row: Option<usize>,
    pub expected_column: Option<usize>,
    pub actual_column: Option<usize>,
    pub revision: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TableDiffMarks {
    pub columns: Vec<DiffColumn>,
    pub cells: Vec<DiffCell>,
    pub unpaired: Option<DiffRows>,
    pub caption: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DiffColumn {
    pub column: usize,
    pub badge: Badge,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DiffCell {
    pub column: usize,
    pub row: usize,
    pub badge: Badge,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DiffRows {
    pub start: usize,
    pub badge: Badge,
}

impl TableDiffMarks {
    pub(crate) fn column(&self, column: usize) -> Option<&Badge> {
        self.columns
            .iter()
            .find(|mark| mark.column == column)
            .map(|mark| &mark.badge)
    }

    pub(crate) fn row_cells(&self, row: usize) -> &[DiffCell] {
        let start = self.cells.partition_point(|cell| cell.row < row);
        let end = self.cells.partition_point(|cell| cell.row <= row);
        &self.cells[start..end]
    }

    pub(crate) fn row(&self, row: usize) -> Option<&Badge> {
        self.unpaired
            .as_ref()
            .filter(|mark| row >= mark.start)
            .map(|mark| &mark.badge)
    }
}

fn default_true() -> bool {
    true
}

/// A next-step suggestion from the diff, in plain words.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BridgeSuggestion {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub hint: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub fields: serde_json::Value,
}

/// Tables waiting for a role after "Make example".
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RoleQuestion {
    #[serde(default)]
    pub example_id: String,
    #[serde(default)]
    pub table_ids: Vec<u64>,
}

/// One Example frame in the render snapshot. `members` are block ids;
/// membership is stored, not derived from position.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ExampleFrame {
    pub id: String,
    #[serde(default)]
    pub title: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub members: Vec<u64>,
    #[serde(default)]
    pub compare: String,
    /// Header text Lua wrote, such as `Example · Refunds`.
    #[serde(default)]
    pub label: String,
    /// What the frame is missing, in Lua's words.
    #[serde(default)]
    pub hints: Vec<String>,
}

/// Serde-safe document state owned by Lua. Screen geometry stays in Rust;
/// these scalar coordinates are the bridge between the reducer and egui.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LuaDocument {
    pub blocks: Vec<LuaBlock>,
    #[serde(default)]
    pub arrows: Vec<Arrow>,
    pub camera: LuaCamera,
    #[serde(default)]
    pub notice: Option<String>,
    #[serde(default)]
    pub snippets: Vec<SnippetInfo>,
    #[serde(default = "default_ui_scale")]
    pub ui_scale: f32,
    #[serde(default)]
    pub ui_scale_label: String,
    #[serde(default)]
    pub flow_mode: bool,
    #[serde(default)]
    pub technical: bool,
    #[serde(default)]
    pub flow_order: Vec<u64>,
    #[serde(default)]
    pub flow_sections: Vec<FlowSection>,
    #[serde(default)]
    pub want_diff_view: Option<TableComparisonView>,
    #[serde(default)]
    pub can_undo_delete: bool,
    #[serde(default)]
    pub examples: Vec<ExampleFrame>,
    #[serde(default)]
    pub bridges: Vec<BridgeView>,
    #[serde(default)]
    pub active_bridge: Option<usize>,
    #[serde(default)]
    pub role_question: Option<RoleQuestion>,
    #[serde(default)]
    pub selection: Vec<u64>,
}

fn default_ui_scale() -> f32 {
    1.0
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LuaBlock {
    pub id: u64,
    pub kind: BlockKind,
    pub role: BlockRole,
    #[serde(default)]
    pub title: Option<String>,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub hidden: bool,
    pub edit_mode: bool,
    pub content: BlockContent,
    #[serde(default)]
    pub draft: Option<BlockContent>,
    #[serde(default)]
    pub head_sha256: Option<String>,
    #[serde(default)]
    pub run: Option<RunState>,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub badge: Option<Badge>,
    #[serde(default)]
    pub input_choices: Vec<InputChoice>,
    #[serde(default)]
    pub role_choices: Vec<RoleChoice>,
    #[serde(default)]
    pub input_strip: Vec<String>,
    #[serde(default)]
    pub run_enabled: bool,
    #[serde(default)]
    pub run_hint: String,
    #[serde(default)]
    pub inputs_hint: String,
    #[serde(default)]
    pub empty_hint: Option<String>,
    #[serde(default)]
    pub flow: FlowCell,
    pub diff_marks: Option<TableDiffMarks>,
    pub diff_action: Option<String>,
    pub diff_bridge: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct LuaCamera {
    pub zoom: f32,
    pub offset_x: f32,
    pub offset_y: f32,
}

/// UI events that the Lua reducer applies to its document model.
#[derive(Clone)]
pub enum Msg {
    AddBlock(BlockKind),
    ImportTable {
        title: String,
        data: TableData,
        pos: Pos2,
    },
    AlignBlocks,
    SetFlowMode(bool),
    ToggleFlowPreview(u64),
    /// View → Show technical details: Lua swaps in technical labels.
    SetTechnical(bool),
    /// Set a table's role from the header picker; Lua validates the choice.
    SetRole {
        id: u64,
        role: String,
    },
    /// Add an Example frame with one empty have table, want table and note.
    NewExample,
    /// Wrap the given blocks (tables and notes) in a new Example frame.
    /// With `ask_roles`, tables still on the default role are asked for a
    /// have/want role instead of silently becoming `have`.
    MakeExample {
        member_ids: Vec<u64>,
        ask_roles: bool,
    },
    /// Move an Example frame; its member blocks move with it.
    MoveExample {
        example_id: String,
        delta: Vec2,
    },
    /// Select a block, or toggle it in the selection (Shift+Click).
    SelectBlock {
        id: u64,
        toggle: bool,
    },
    /// Start a bridge: pick an existing Example or create a new one with one
    /// empty step.
    NewBridge {
        example_id: Option<String>,
    },
    /// Insert a code step, optionally after another step.
    AddBridgeStep {
        bridge_id: String,
        after_step: Option<u64>,
    },
    /// Remove a step from a bridge (its block stays on the Canvas).
    RemoveBridgeStep {
        bridge_id: String,
        step_id: u64,
    },
    /// Move a step to a new 1-based position in the chain.
    MoveBridgeStep {
        bridge_id: String,
        step_id: u64,
        to_index: usize,
    },
    /// Insert a suggested next step (code written from the snippet library).
    BridgeSuggestion {
        bridge_id: String,
        suggestion_id: String,
    },
    /// Insert a form step: `kind` and `fields` shape the Starlark.
    BridgeForm {
        bridge_id: String,
        after_step: Option<u64>,
        kind: String,
        fields: serde_json::Value,
    },
    /// Turn the bridge's automatic run of later steps on or off.
    SetBridgeAutoRun {
        bridge_id: String,
        enabled: bool,
    },
    SetWantDiff {
        id: u64,
        action: String,
    },
    SetBridgeDiff {
        bridge_id: String,
        action: String,
    },
    /// Remove an Example frame; its member blocks are kept.
    DeleteExample {
        example_id: String,
    },
    FitAll {
        width: f32,
        height: f32,
    },
    ActualSize {
        width: f32,
        height: f32,
    },
    FocusBlock {
        id: u64,
        width: f32,
        height: f32,
    },
    RequestDelete(u64),
    UndoDelete,
    RequestNewCanvas,
    RequestExample,
    NewCanvas,
    LoadExample,
    DeleteBlock(u64),
    SetDraft {
        id: u64,
        content: BlockContent,
    },
    AddTableRow(u64),
    AddTableColumn(u64),
    SetTableCell {
        id: u64,
        row: usize,
        column: usize,
        value: String,
    },
    RenameTableColumn {
        id: u64,
        column: usize,
        value: String,
    },
    DragBlock {
        id: u64,
        delta: Vec2,
    },
    ResizeBlock {
        id: u64,
        new_size: Vec2,
    },
    BeginEdit(u64),
    CommitEdit(u64),
    DiscardEdit(u64),
    /// Run a Code block's committed source on the Starlark worker.
    RunCode(u64),
    /// Connect or disconnect a table as an input of a Code block.
    ToggleInput {
        code_id: u64,
        table_id: u64,
    },
    /// Replace a Code block's draft with a starter program.
    InsertSnippet {
        code_id: u64,
        snippet: String,
    },
    /// Step the UI scale up (+1) or down (-1); 0 resets it to 100%.
    ScaleUi(i32),
    /// Sent by the workspace when the worker finishes a run.
    RunFinished(RunResult),
    BringToFront(u64),
    PanBy(Vec2),
    Zoom {
        factor: f32,
        center: Pos2,
        canvas_min: Pos2,
    },
    TakeScreenshot,
}

impl Msg {
    fn name(&self) -> &'static str {
        match self {
            Self::AddBlock(_) => "add_block",
            Self::ImportTable { .. } => "import_table",
            Self::AlignBlocks => "align_blocks",
            Self::SetFlowMode(_) => "set_flow_mode",
            Self::ToggleFlowPreview(_) => "toggle_flow_preview",
            Self::SetTechnical(_) => "set_technical",
            Self::SetRole { .. } => "set_role",
            Self::NewExample => "new_example",
            Self::MakeExample { .. } => "make_example",
            Self::MoveExample { .. } => "move_example",
            Self::SelectBlock { .. } => "select_block",
            Self::NewBridge { .. } => "new_bridge",
            Self::AddBridgeStep { .. } => "add_bridge_step",
            Self::RemoveBridgeStep { .. } => "remove_bridge_step",
            Self::MoveBridgeStep { .. } => "move_bridge_step",
            Self::BridgeSuggestion { .. } => "bridge_suggestion",
            Self::BridgeForm { .. } => "bridge_form",
            Self::SetBridgeAutoRun { .. } => "set_bridge_auto_run",
            Self::SetBridgeDiff { .. } => "set_bridge_diff",
            Self::SetWantDiff { .. } => "set_want_diff",
            Self::DeleteExample { .. } => "delete_example",
            Self::FitAll { .. } => "fit_all",
            Self::ActualSize { .. } => "actual_size",
            Self::FocusBlock { .. } => "focus_block",
            Self::RequestDelete(_) => "request_delete",
            Self::UndoDelete => "undo_delete",
            Self::RequestNewCanvas => "request_new_canvas",
            Self::RequestExample => "request_example",
            Self::NewCanvas => "new_canvas",
            Self::LoadExample => "load_example",
            Self::DeleteBlock(_) => "delete_block",
            Self::SetDraft { .. } => "set_draft",
            Self::AddTableRow(_) => "add_table_row",
            Self::AddTableColumn(_) => "add_table_column",
            Self::SetTableCell { .. } => "set_table_cell",
            Self::RenameTableColumn { .. } => "rename_table_column",
            Self::DragBlock { .. } => "move_block",
            Self::ResizeBlock { .. } => "resize_block",
            Self::BeginEdit(_) => "begin_edit",
            Self::CommitEdit(_) => "commit_edit",
            Self::DiscardEdit(_) => "discard_edit",
            Self::RunCode(_) => "run_code",
            Self::ToggleInput { .. } => "toggle_input",
            Self::InsertSnippet { .. } => "insert_snippet",
            Self::ScaleUi(_) => "scale_ui",
            Self::RunFinished(_) => "run_finished",
            Self::BringToFront(_) => "bring_to_front",
            Self::PanBy(_) => "pan_by",
            Self::Zoom { .. } => "zoom",
            Self::TakeScreenshot => "screenshot",
        }
    }
}

impl RenderSnapshot {
    fn estimated_size(&self) -> usize {
        fn content_size(content: &BlockContent) -> usize {
            match content {
                BlockContent::Text(s) | BlockContent::Code(s) => s.len(),
                BlockContent::Table(table) => {
                    table.columns.iter().map(String::len).sum::<usize>()
                        + table.rows.iter().flatten().map(String::len).sum::<usize>()
                }
            }
        }
        self.blocks.len() * std::mem::size_of::<CanvasBlock>()
            + self.arrows.len() * std::mem::size_of::<Arrow>()
            + self
                .blocks
                .iter()
                .map(|block| {
                    content_size(&block.content) + block.draft.as_ref().map_or(0, content_size)
                })
                .sum::<usize>()
    }

    pub(crate) fn from_lua_document(document: LuaDocument) -> Self {
        Self {
            blocks: document
                .blocks
                .into_iter()
                .map(|block| {
                    let numeric_columns = match &block.content {
                        BlockContent::Table(table) if !block.edit_mode => {
                            crate::content::numeric_columns(table)
                        }
                        _ => Vec::new(),
                    };
                    CanvasBlock {
                        id: block.id,
                        kind: block.kind,
                        role: block.role,
                        title: block.title,
                        pos: Pos2::new(block.x, block.y),
                        size: Vec2::new(block.width, block.height),
                        hidden: block.hidden,
                        edit_mode: block.edit_mode,
                        content: block.content,
                        draft: block.draft,
                        head_sha256: block.head_sha256,
                        run: block.run,
                        label: block.label,
                        detail: block.detail,
                        badge: block.badge,
                        input_choices: block.input_choices,
                        role_choices: block.role_choices,
                        input_strip: block.input_strip,
                        run_enabled: block.run_enabled,
                        run_hint: block.run_hint,
                        inputs_hint: block.inputs_hint,
                        empty_hint: block.empty_hint,
                        numeric_columns,
                        flow: block.flow,
                        diff_marks: block.diff_marks,
                        diff_action: block.diff_action,
                        diff_bridge: block.diff_bridge,
                    }
                })
                .collect(),
            arrows: document.arrows,
            camera: Camera {
                zoom: document.camera.zoom,
                offset: Vec2::new(document.camera.offset_x, document.camera.offset_y),
            },
            notice: document.notice,
            snippets: document.snippets,
            ui_scale: document.ui_scale,
            ui_scale_label: document.ui_scale_label,
            flow_mode: document.flow_mode,
            technical: document.technical,
            flow_order: document.flow_order,
            flow_sections: document.flow_sections,
            want_diff_view: document.want_diff_view,
            can_undo_delete: document.can_undo_delete,
            examples: document.examples,
            bridges: document.bridges,
            active_bridge: document
                .active_bridge
                .and_then(|index| index.checked_sub(1)),
            role_question: document.role_question,
            selection: document.selection,
        }
    }
}

pub struct App {
    snapshot: RenderSnapshot,
    workspace: Workspace,
    status_message: String,
    imports_tx: std::sync::mpsc::Sender<ImportResult>,
    imports_rx: std::sync::mpsc::Receiver<ImportResult>,
    imports_pending: usize,
    /// PNG encoding is slow (seconds for a HiDPI window in a debug build),
    /// so screenshots are saved on a background thread.
    screenshots_tx: std::sync::mpsc::Sender<io::Result<PathBuf>>,
    screenshots_rx: std::sync::mpsc::Receiver<io::Result<PathBuf>>,
    screenshots_pending: usize,
    watchdog: crate::watchdog::Watchdog,
    last_messages: Vec<&'static str>,
    confirmation: Option<Confirmation>,
    document_generation: u64,
    snapshot_revision: u64,
    demo_steps: Vec<DemoStep>,
    demo_next: usize,
    demo_start: std::time::Instant,
}

#[derive(Clone, Copy)]
enum Confirmation {
    Delete(u64),
    NewCanvas,
    LoadExample,
}

/// One step of a scripted `--demo` scenario; see `lua/demo.lua`.
#[derive(Clone)]
pub struct DemoStep {
    /// Milliseconds after the app opened when the step's messages apply.
    pub at_ms: u64,
    /// Messages injected through the same pipeline as real UI events.
    pub messages: Vec<Msg>,
}

/// Grace period after the last demo step before the window closes.
const DEMO_TAIL_MS: u64 = 2000;

type ImportResult = (u64, String, Pos2, Result<TableData, String>);

impl App {
    /// Open the workspace in the current folder (`.objects/` lives there),
    /// starting from the example canvas. With `--demo`, the scripted steps
    /// from `lua/demo.lua` drive the app and it closes when they finish.
    /// The demo uses a fresh temporary folder, so it never changes the
    /// canvas in the current folder; screenshots still go to `screenshots/`.
    /// `window` is the size the host opened with, saved on the first real
    /// resize.
    pub fn new(window: Option<(f32, f32)>) -> Result<Self, String> {
        let demo = std::env::args().any(|arg| arg == "--demo");
        let workspace = if demo {
            let root = std::env::temp_dir().join(format!("canvas-demo-{}", uuid::Uuid::now_v7()));
            std::fs::create_dir_all(&root)
                .map_err(|error| format!("could not create {}: {error}", root.display()))?;
            Workspace::open_with_start(&root, Start::Example, None)?
        } else {
            Workspace::open_with_start(".", Start::Example, window)?
        };
        let demo_steps = if demo {
            workspace.demo_scenario()?
        } else {
            Vec::new()
        };
        let snapshot = workspace.snapshot()?;
        let snapshot_revision = workspace.revision();
        let (imports_tx, imports_rx) = std::sync::mpsc::channel();
        let (screenshots_tx, screenshots_rx) = std::sync::mpsc::channel();
        Ok(Self {
            snapshot,
            workspace,
            status_message: String::new(),
            imports_tx,
            imports_rx,
            imports_pending: 0,
            screenshots_tx,
            screenshots_rx,
            screenshots_pending: 0,
            watchdog: crate::watchdog::Watchdog::new(),
            last_messages: Vec::new(),
            confirmation: None,
            document_generation: 0,
            snapshot_revision,
            demo_steps,
            demo_next: 0,
            demo_start: std::time::Instant::now(),
        })
    }
}

impl App {
    /// Apply the demo steps that are due, and close the window once the
    /// last one has had time to finish. Does nothing outside `--demo`.
    fn apply_demo_step(&mut self, ctx: &egui::Context) {
        if self.demo_steps.is_empty() {
            return;
        }
        let elapsed = self.demo_start.elapsed().as_millis() as u64;
        let mut messages = Vec::new();
        while let Some(step) = self.demo_steps.get(self.demo_next) {
            if step.at_ms > elapsed {
                break;
            }
            messages.extend(step.messages.iter().cloned());
            self.demo_next += 1;
        }
        let mut state_messages = Vec::new();
        for message in messages {
            match message {
                Msg::TakeScreenshot => ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot),
                Msg::NewCanvas | Msg::LoadExample => {
                    self.document_generation += 1;
                    state_messages.push(message);
                }
                _ => state_messages.push(message),
            }
        }
        if !state_messages.is_empty() {
            self.last_messages = state_messages.iter().map(Msg::name).collect();
            if let Err(error) = self.workspace.apply(&state_messages) {
                self.status_message = format!("Demo step failed: {error}");
            }
        }
        // The last step's `at_ms`; steps are sorted when loaded.
        let end = self.demo_steps.last().map_or(0, |step| step.at_ms) + DEMO_TAIL_MS;
        if self.demo_next >= self.demo_steps.len()
            && elapsed >= end
            && self.screenshots_pending == 0
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else {
            // Keep frames coming so the steps advance without user input.
            let next = self
                .demo_steps
                .get(self.demo_next)
                .map_or(end, |step| step.at_ms);
            ctx.request_repaint_after(std::time::Duration::from_millis(
                next.saturating_sub(elapsed).clamp(16, 250),
            ));
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let mut frame_info = crate::watchdog::FrameInfo {
            blocks: self.snapshot.blocks.len(),
            arrows: self.snapshot.arrows.len(),
            snapshot_bytes: 0,
            runs: self.workspace.running_count(),
            messages: self.last_messages.clone(),
            ..Default::default()
        };
        let frame_start = self.watchdog.start(frame_info.clone());
        frame_info.snapshot_bytes = self.snapshot.estimated_size();
        self.watchdog.update(&frame_info);
        let mut phase_start = std::time::Instant::now();
        let mut msgs = Vec::new();
        self.apply_demo_step(ctx);
        let canvas_rect = view::render(ctx, &self.snapshot, &self.status_message, &mut msgs);
        let (files, pointer) =
            ctx.input(|input| (input.raw.dropped_files.clone(), input.pointer.hover_pos()));
        if let Some(pointer) = pointer
            .or(Some(canvas_rect.center()))
            .filter(|pos| canvas_rect.contains(*pos))
        {
            let pos = self
                .snapshot
                .camera
                .screen_to_world(canvas_rect.min, pointer);
            for file in files {
                if let Some(path) = file.path {
                    let title = path
                        .file_stem()
                        .and_then(|name| name.to_str())
                        .unwrap_or("Imported table")
                        .to_owned();
                    let sender = self.imports_tx.clone();
                    let generation = self.document_generation;
                    self.imports_pending += 1;
                    std::thread::spawn(move || {
                        let result = crate::import::read_table(&path);
                        let _ = sender.send((generation, title, pos, result));
                    });
                }
            }
        }
        while let Ok((generation, title, pos, result)) = self.imports_rx.try_recv() {
            self.imports_pending -= 1;
            if generation != self.document_generation {
                continue;
            }
            match result {
                Ok(data) => msgs.push(Msg::ImportTable { title, data, pos }),
                Err(error) => self.status_message = format!("Import failed: {error}"),
            }
        }
        if self.imports_pending > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
        let mut state_msgs = Vec::new();
        for msg in msgs {
            match msg {
                Msg::TakeScreenshot => ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot),
                Msg::RequestDelete(id) => self.confirmation = Some(Confirmation::Delete(id)),
                Msg::RequestNewCanvas => self.confirmation = Some(Confirmation::NewCanvas),
                Msg::RequestExample => self.confirmation = Some(Confirmation::LoadExample),
                _ => state_msgs.push(msg),
            }
        }
        if let Some(confirmation) = self.confirmation {
            let mut close = false;
            egui::Window::new("Confirm change")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    let text = match confirmation {
                        Confirmation::Delete(_) => "Delete this block and its connections?",
                        Confirmation::NewCanvas => "Replace this canvas with a new empty canvas?",
                        Confirmation::LoadExample => "Replace this canvas with the example?",
                    };
                    ui.label(text);
                    ui.label("Uncommitted edits will be lost.");
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                        if ui.button("Confirm").clicked() {
                            match confirmation {
                                Confirmation::Delete(id) => state_msgs.push(Msg::DeleteBlock(id)),
                                Confirmation::NewCanvas => {
                                    self.document_generation += 1;
                                    state_msgs.push(Msg::NewCanvas);
                                }
                                Confirmation::LoadExample => {
                                    self.document_generation += 1;
                                    state_msgs.push(Msg::LoadExample);
                                }
                            }
                            close = true;
                        }
                    });
                });
            if close {
                self.confirmation = None;
            }
        }
        frame_info.view_ms = phase_start.elapsed().as_secs_f64() * 1000.0;
        if !state_msgs.is_empty() {
            self.last_messages = state_msgs.iter().map(Msg::name).collect();
            frame_info.messages = self.last_messages.clone();
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        self.watchdog.update(&frame_info);
        phase_start = std::time::Instant::now();
        if let Err(error) = self.workspace.apply(&state_msgs) {
            self.status_message = format!("Lua state error: {error}");
        } else if !state_msgs.is_empty() && self.status_message.starts_with("Lua state error:") {
            self.status_message.clear();
        }
        frame_info.apply_ms = phase_start.elapsed().as_secs_f64() * 1000.0;
        self.watchdog.update(&frame_info);
        phase_start = std::time::Instant::now();
        // Finished Starlark runs arrive from the worker threads here; the UI
        // thread only applies their results.
        let was_running = self.workspace.is_running();
        if let Err(error) = self.workspace.poll() {
            self.status_message = format!("Run error: {error}");
        }
        if was_running {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        if let Some(error) = self.workspace.take_store_errors().pop() {
            self.status_message = error;
        }
        frame_info.poll_ms = phase_start.elapsed().as_secs_f64() * 1000.0;
        self.watchdog.update(&frame_info);
        phase_start = std::time::Instant::now();
        if self.workspace.revision() != self.snapshot_revision {
            match self.workspace.snapshot() {
                Ok(snapshot) => {
                    self.snapshot = snapshot;
                    self.snapshot_revision = self.workspace.revision();
                }
                Err(error) => self.status_message = format!("Lua snapshot error: {error}"),
            }
        }
        frame_info.snapshot_ms = phase_start.elapsed().as_secs_f64() * 1000.0;
        frame_info.runs = self.workspace.running_count();
        self.watchdog.update(&frame_info);
        // The UI scale lives in the Lua document; egui only applies it.
        // Setting it requests a repaint, so a change shows straight away.
        if (ctx.zoom_factor() - self.snapshot.ui_scale).abs() > f32::EPSILON {
            ctx.set_zoom_factor(self.snapshot.ui_scale);
        }
        // Window size is a host fact, so Rust reads it and Lua decides what
        // to store; the size is saved on the next frame.
        if let Some(size) = ctx.input(|input| input.viewport().inner_rect.map(|rect| rect.size())) {
            self.workspace.report_window_size(size.x, size.y);
        }
        if self.workspace.is_running() {
            // Keep polling while a run is in flight, without busy-looping.
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }

        let screenshots = ctx.input(|input| {
            input
                .raw
                .events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        });
        for screenshot in screenshots {
            let sender = self.screenshots_tx.clone();
            self.screenshots_pending += 1;
            std::thread::spawn(move || {
                let _ = sender.send(save_screenshot(screenshot.as_ref()));
            });
        }
        while let Ok(saved) = self.screenshots_rx.try_recv() {
            self.screenshots_pending -= 1;
            match saved {
                Ok(path) => {
                    self.status_message = format!("Saved {}", path.display());
                }
                Err(error) => {
                    self.status_message = format!("Screenshot failed: {error}");
                }
            }
        }
        if self.screenshots_pending > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        self.watchdog.finish(frame_start, &frame_info);
    }
}

/// Save an egui screenshot as a PNG in the workspace `screenshots/` folder.
pub fn save_screenshot(image: &egui::ColorImage) -> io::Result<PathBuf> {
    save_screenshot_to(image, Path::new("screenshots"))
}

fn save_screenshot_to(image: &egui::ColorImage, directory: &Path) -> io::Result<PathBuf> {
    std::fs::create_dir_all(directory)?;
    let timestamp = chrono::Utc::now().format("%Y%m%dT%H%M%S%.fZ");
    let mut path = directory.join(format!("canvas-{timestamp}.png"));
    let mut suffix = 1;
    while path.exists() {
        path = directory.join(format!("canvas-{timestamp}-{suffix}.png"));
        suffix += 1;
    }

    let file = std::fs::File::create(&path)?;
    let mut encoder = png::Encoder::new(file, image.size[0] as u32, image.size[1] as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let mut rgba = Vec::with_capacity(image.pixels.len() * 4);
    for pixel in &image.pixels {
        rgba.extend_from_slice(&pixel.to_array());
    }
    writer
        .write_image_data(&rgba)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screenshots_are_saved_as_png_files() {
        let directory =
            std::env::temp_dir().join(format!("canvas-shot-test-{}", uuid::Uuid::now_v7()));
        let image = egui::ColorImage::new([2, 2], egui::Color32::from_rgb(255, 0, 0));
        let path = save_screenshot_to(&image, &directory).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        std::fs::remove_dir_all(directory).unwrap();
    }
}
