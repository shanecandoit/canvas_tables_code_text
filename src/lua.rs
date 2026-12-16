//! Embedded Lua (mlua) VM for the application state engine.
//!
//! The Lua VM owns the authoritative in-memory document state.
//! Rust provides typed host API (userdata/FFI) for CAS operations.

pub use mlua::Lua;

use std::sync::Arc;

use serde::Deserialize;
use uuid::Uuid;

use crate::app::{BlockContent, DemoStep, LuaDocument, Msg, RenderSnapshot, TableData};
use crate::canonical::Sha256Hash;
use crate::cas::BlockKind;
use crate::content::{content_from_payload, payload_from_content};
use crate::manifest::{BlockEntry, BlockRole, CanvasManifest};
use crate::store::ObjectStore;
use mlua::{
    Error as LuaError, Function, LuaSerdeExt, Result as LuaResult, Table, UserData,
    UserDataMethods, Value,
};

/// Lua has one table type, so `{}` is ambiguous. Read empty tables as
/// lists: an empty table column list or a document with no blocks left.
const FROM_LUA: mlua::DeserializeOptions =
    mlua::DeserializeOptions::new().encode_empty_tables_as_array(true);

/// Embedded Lua reducer. It is the single owner of mutable document state;
/// Rust keeps only the latest projection needed by egui for rendering.
pub struct LuaStateEngine {
    lua: Lua,
}

/// What a new document holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    /// The sample canvas from `lua/example.lua`, with its runs queued.
    Example,
    /// An empty canvas.
    Blank,
}

/// A Code block run queued by the Lua reducer. It names committed objects
/// by hash; the worker reads them, so drafts can never leak into a run.
#[derive(Clone, Debug, Deserialize)]
pub struct RunRequest {
    pub code_id: u64,
    #[serde(default)]
    pub code_sha256: Option<String>,
    #[serde(default)]
    pub inputs: Vec<RunInputRef>,
    #[serde(default)]
    pub targets: Vec<RunTargetRef>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct RunInputRef {
    pub binding: String,
    #[serde(default)]
    pub head_sha256: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct RunTargetRef {
    pub binding: String,
    pub uuid: Uuid,
    #[serde(default)]
    pub head_sha256: Option<String>,
}

impl LuaStateEngine {
    pub fn new(store: Arc<ObjectStore>, start: Start) -> LuaResult<Self> {
        let lua = Lua::new();

        // `require("example")` and `require("snippets")` load the embedded
        // sources; error messages name the files, such as `lua/app.lua:42:`.
        let preload: Table = lua.globals().get::<Table>("package")?.get("preload")?;
        for (name, source) in LUA_MODULES {
            let chunk = lua
                .load(source)
                .set_name(format!("@lua/{name}.lua"))
                .into_function()?;
            preload.set(name, chunk)?;
        }

        // Register Rust-owned effects and persistence services.
        lua.globals()
            .set("store", lua.create_userdata(StoreHandle(store))?)?;
        let host = lua.create_table()?;
        host.set(
            "new_uuid",
            lua.create_function(|_, ()| Ok(Uuid::now_v7().to_string()))?,
        )?;
        host.set(
            "binding_name",
            lua.create_function(|_, text: String| Ok(crate::graph::sanitize_binding(&text)))?,
        )?;
        // host.diff_tables(want, actual) -> structured diff for the UI.
        // Both tables are `{ columns = {names}, rows = {{cells}} }` as Lua
        // holds committed content; Rust types them with the same rules used
        // for hashing, so a cell-level comparison never disagrees with a
        // hash check. Lua turns the result into the summary text.
        host.set(
            "diff_tables",
            lua.create_function(|lua, (want, actual): (Value, Value)| {
                let want: TableData = lua.from_value_with(want, FROM_LUA)?;
                let actual: TableData = lua.from_value_with(actual, FROM_LUA)?;
                let want_payload = crate::content::table_payload_from_strings(&want)
                    .map_err(LuaError::external)?;
                let actual_payload = crate::content::table_payload_from_strings(&actual)
                    .map_err(LuaError::external)?;
                let (
                    crate::cas::BlockPayload::Table {
                        columns: want_columns,
                        rows: want_rows,
                    },
                    crate::cas::BlockPayload::Table {
                        columns: actual_columns,
                        rows: actual_rows,
                    },
                ) = (want_payload, actual_payload)
                else {
                    return Err(LuaError::external("diff_tables needs two table payloads"));
                };
                let diff = crate::table_diff::diff_tables(
                    &want_columns,
                    &want_rows,
                    &actual_columns,
                    &actual_rows,
                );
                let result = lua.create_table()?;
                result.set("equal", diff.is_empty())?;
                result.set("expected_rows", diff.expected_rows)?;
                result.set("actual_rows", diff.actual_rows)?;
                let to_list = |lua: &Lua, items: Vec<String>| -> LuaResult<Table> {
                    let list = lua.create_table()?;
                    for (index, item) in items.into_iter().enumerate() {
                        list.set(index + 1, item)?;
                    }
                    Ok(list)
                };
                let missing_count = diff.missing_columns.len();
                let extra_count = diff.extra_columns.len();
                let type_count = diff.type_mismatches.len();
                let column_order_mismatch = diff.column_order_mismatch;
                result.set("missing_columns", to_list(lua, diff.missing_columns)?)?;
                result.set("extra_columns", to_list(lua, diff.extra_columns)?)?;
                result.set("column_order_mismatch", column_order_mismatch)?;
                let type_mismatches = lua.create_table()?;
                let type_name = |ty: &crate::cas::TableType| match ty {
                    crate::cas::TableType::Bool => "bool",
                    crate::cas::TableType::Int => "int",
                    crate::cas::TableType::Float => "float",
                    crate::cas::TableType::String => "string",
                    crate::cas::TableType::Null => "null",
                };
                for (index, mismatch) in diff.type_mismatches.into_iter().enumerate() {
                    let entry = lua.create_table()?;
                    entry.set("column", mismatch.column)?;
                    entry.set("expected", type_name(&mismatch.expected))?;
                    entry.set("actual", type_name(&mismatch.actual))?;
                    type_mismatches.set(index + 1, entry)?;
                }
                result.set("type_mismatches", type_mismatches)?;
                let cells = lua.create_table()?;
                for (index, cell) in diff.cell_differences.iter().enumerate() {
                    let entry = lua.create_table()?;
                    entry.set("row", cell.row + 1)?;
                    entry.set("column", cell.column.as_str())?;
                    entry.set("expected", cell.expected.as_deref())?;
                    entry.set("actual", cell.actual.as_deref())?;
                    cells.set(index + 1, entry)?;
                }
                result.set("cell_differences", cells)?;
                // Rows that disagree in some shared column, plus rows that
                // exist on only one side.
                let mut differing_rows = std::collections::BTreeSet::new();
                for cell in &diff.cell_differences {
                    differing_rows.insert(cell.row);
                }
                let expected_rows = diff.expected_rows;
                let actual_rows = diff.actual_rows;
                for row in expected_rows.min(actual_rows)..expected_rows.max(actual_rows) {
                    differing_rows.insert(row);
                }
                result.set("differing_rows", differing_rows.len())?;
                let difference_count = missing_count
                    + extra_count
                    + type_count
                    + differing_rows.len()
                    + usize::from(column_order_mismatch);
                result.set("difference_count", difference_count)?;
                Ok(result)
            })?,
        )?;
        lua.globals().set("host", host)?;
        lua.load(LUA_APP_SCRIPT).set_name("@lua/app.lua").exec()?;
        let options = lua.create_table()?;
        options.set("example", start == Start::Example)?;
        let initialize: Function = lua.globals().get("initialize")?;
        initialize.call::<()>(options)?;
        Ok(Self { lua })
    }

    /// Apply a whole frame's messages in order through the Lua reducer.
    pub fn apply_messages(&self, messages: &[Msg]) -> LuaResult<()> {
        if messages.is_empty() {
            return Ok(());
        }

        let lua_messages = self.lua.create_table()?;
        for (index, message) in messages.iter().enumerate() {
            lua_messages.set(index + 1, message_value(&self.lua, message)?)?;
        }
        let apply: Function = self.lua.globals().get("apply_messages")?;
        apply.call::<()>(lua_messages)
    }

    /// Take the runs queued since the last call.
    pub fn take_run_requests(&self) -> LuaResult<Vec<RunRequest>> {
        let take: Function = self.lua.globals().get("take_run_requests")?;
        let value: Value = take.call(())?;
        self.lua.from_value_with(value, FROM_LUA)
    }

    /// Return a read-only projection for the Rust renderer.
    pub fn snapshot(&self) -> LuaResult<RenderSnapshot> {
        let snapshot: Function = self.lua.globals().get("snapshot")?;
        let value: Value = snapshot.call(())?;
        let document: LuaDocument = self.lua.from_value_with(value, FROM_LUA)?;
        Ok(RenderSnapshot::from_lua_document(document))
    }

    /// The document's UI scale, without building a whole render snapshot.
    pub fn ui_scale(&self) -> LuaResult<f32> {
        let snapshot: Function = self.lua.globals().get("snapshot")?;
        let document: Table = snapshot.call(())?;
        document.get("ui_scale")
    }

    /// The window size the host should open with. Needs no object store, so
    /// it can be read from the manifest before the workspace is opened.
    pub fn restored_window_size(&self) -> Result<(f32, f32), String> {
        let restore: Function = self
            .lua
            .globals()
            .get("restored_window_size")
            .map_err(|error| error.to_string())?;
        restore.call(()).map_err(|error| error.to_string())
    }

    /// Tell Lua the host's window size; `true` when it changed.
    pub fn remember_window_size(&self, width: f32, height: f32) -> LuaResult<bool> {
        let remember: Function = self.lua.globals().get("remember_window_size")?;
        remember.call((width, height))
    }

    /// Read the scripted `--demo` steps from `lua/demo.lua`.
    pub fn demo_scenario(&self) -> LuaResult<Vec<DemoStep>> {
        let require: Function = self.lua.globals().get("require")?;
        let module: Table = require.call("demo")?;
        let scenario: DemoScenario = self.lua.from_value_with(Value::Table(module), FROM_LUA)?;
        let mut steps: Vec<DemoStep> = scenario
            .steps
            .into_iter()
            .map(|step| DemoStep {
                at_ms: step.at_ms,
                messages: step
                    .messages
                    .into_iter()
                    .map(DemoMessage::into_msg)
                    .collect(),
            })
            .collect();
        steps.sort_by_key(|step| step.at_ms);
        Ok(steps)
    }

    pub fn workspace_manifest(&self) -> LuaResult<CanvasManifest> {
        let export: Function = self.lua.globals().get("workspace_manifest")?;
        self.lua.from_value_with(export.call(())?, FROM_LUA)
    }

    pub fn restore_workspace(
        &self,
        manifest: &CanvasManifest,
        store: &ObjectStore,
    ) -> LuaResult<()> {
        let saved = self.lua.to_value(manifest)?;
        let Value::Table(ref table) = saved else {
            unreachable!("manifest is a table")
        };
        let blocks: Table = table.get("blocks")?;
        for (index, entry) in manifest.blocks.iter().enumerate() {
            let object = store.read(&entry.head_sha256).map_err(LuaError::external)?;
            if object.kind != entry.kind {
                return Err(LuaError::external(format!(
                    "object for block {} has the wrong kind",
                    entry.uuid
                )));
            }
            let block: Table = blocks.get(index + 1)?;
            block.set(
                "content",
                self.lua.to_value(&content_from_payload(&object.payload))?,
            )?;
        }
        let restore: Function = self.lua.globals().get("restore_workspace")?;
        restore.call::<()>(saved)
    }
}

#[derive(Deserialize)]
struct DemoScenario {
    steps: Vec<DemoStepSpec>,
}

#[derive(Deserialize)]
struct DemoStepSpec {
    at_ms: u64,
    messages: Vec<DemoMessage>,
}

/// The messages a demo step may send, written in `lua/demo.lua` with the
/// same `type` names app.lua receives.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum DemoMessage {
    LoadExample,
    NewCanvas,
    AlignBlocks,
    SetFlowMode {
        enabled: bool,
    },
    RunCode {
        id: u64,
    },
    BeginEdit {
        id: u64,
    },
    CommitEdit {
        id: u64,
    },
    DiscardEdit {
        id: u64,
    },
    /// Replace a Code block's draft with `source`.
    SetDraft {
        id: u64,
        source: String,
    },
    ScaleUi {
        step: i32,
    },
    FitAll {
        width: f32,
        height: f32,
    },
    ActualSize {
        width: f32,
        height: f32,
    },
    Screenshot,
}

impl DemoMessage {
    fn into_msg(self) -> Msg {
        match self {
            Self::LoadExample => Msg::LoadExample,
            Self::NewCanvas => Msg::NewCanvas,
            Self::AlignBlocks => Msg::AlignBlocks,
            Self::SetFlowMode { enabled } => Msg::SetFlowMode(enabled),
            Self::RunCode { id } => Msg::RunCode(id),
            Self::BeginEdit { id } => Msg::BeginEdit(id),
            Self::CommitEdit { id } => Msg::CommitEdit(id),
            Self::DiscardEdit { id } => Msg::DiscardEdit(id),
            Self::SetDraft { id, source } => Msg::SetDraft {
                id,
                content: BlockContent::Code(source),
            },
            Self::ScaleUi { step } => Msg::ScaleUi(step),
            Self::FitAll { width, height } => Msg::FitAll { width, height },
            Self::ActualSize { width, height } => Msg::ActualSize { width, height },
            Self::Screenshot => Msg::TakeScreenshot,
        }
    }
}

fn message_value(lua: &Lua, message: &Msg) -> LuaResult<Table> {
    let table = lua.create_table()?;
    match message {
        Msg::AddBlock(kind) => {
            table.set("type", "add_block")?;
            table.set("kind", block_kind_name(*kind))?;
        }
        Msg::ImportTable { title, data, pos } => {
            table.set("type", "import_table")?;
            table.set("title", title.as_str())?;
            table.set(
                "content",
                content_value(lua, &BlockContent::Table(data.clone()))?,
            )?;
            table.set("x", pos.x)?;
            table.set("y", pos.y)?;
        }
        Msg::AlignBlocks => table.set("type", "align_blocks")?,
        Msg::ToggleFlowPreview(id) => {
            table.set("type", "toggle_flow_preview")?;
            table.set("id", *id)?;
        }
        Msg::SetFlowMode(enabled) => {
            table.set("type", "set_flow_mode")?;
            table.set("enabled", *enabled)?;
        }
        Msg::SetTechnical(enabled) => {
            table.set("type", "set_technical")?;
            table.set("enabled", *enabled)?;
        }
        Msg::SetRole { id, role } => {
            table.set("type", "set_role")?;
            table.set("id", *id)?;
            table.set("role", role.as_str())?;
        }
        Msg::NewExample => table.set("type", "new_example")?,
        Msg::MakeExample {
            member_ids,
            ask_roles,
        } => {
            table.set("type", "make_example")?;
            let ids = lua.create_table()?;
            for (index, id) in member_ids.iter().enumerate() {
                ids.set(index + 1, *id)?;
            }
            table.set("member_ids", ids)?;
            table.set("ask_roles", *ask_roles)?;
        }
        Msg::MoveExample { example_id, delta } => {
            table.set("type", "move_example")?;
            table.set("example_id", example_id.as_str())?;
            table.set("dx", delta.x)?;
            table.set("dy", delta.y)?;
        }
        Msg::SelectBlock { id, toggle } => {
            table.set("type", "select_block")?;
            table.set("id", *id)?;
            table.set("toggle", *toggle)?;
        }
        Msg::NewBridge { example_id } => {
            table.set("type", "new_bridge")?;
            if let Some(example_id) = example_id {
                table.set("example_id", example_id.as_str())?;
            }
        }
        Msg::AddBridgeStep {
            bridge_id,
            after_step,
        } => {
            table.set("type", "add_bridge_step")?;
            table.set("bridge_id", bridge_id.as_str())?;
            if let Some(after_step) = after_step {
                table.set("after_step", *after_step)?;
            }
        }
        Msg::RemoveBridgeStep { bridge_id, step_id } => {
            table.set("type", "remove_bridge_step")?;
            table.set("bridge_id", bridge_id.as_str())?;
            table.set("step_id", *step_id)?;
        }
        Msg::MoveBridgeStep {
            bridge_id,
            step_id,
            to_index,
        } => {
            table.set("type", "move_bridge_step")?;
            table.set("bridge_id", bridge_id.as_str())?;
            table.set("step_id", *step_id)?;
            table.set("to_index", *to_index)?;
        }
        Msg::BridgeSuggestion {
            bridge_id,
            suggestion_id,
        } => {
            table.set("type", "bridge_suggestion")?;
            table.set("bridge_id", bridge_id.as_str())?;
            table.set("suggestion_id", suggestion_id.as_str())?;
        }
        Msg::BridgeForm {
            bridge_id,
            after_step,
            kind,
            fields,
        } => {
            table.set("type", "bridge_form")?;
            table.set("bridge_id", bridge_id.as_str())?;
            if let Some(after_step) = after_step {
                table.set("after_step", *after_step)?;
            }
            table.set("kind", kind.as_str())?;
            let value = lua.to_value(fields)?;
            table.set("fields", value)?;
        }
        Msg::SetBridgeAutoRun { bridge_id, enabled } => {
            table.set("type", "set_bridge_auto_run")?;
            table.set("bridge_id", bridge_id.as_str())?;
            table.set("enabled", *enabled)?;
        }
        Msg::SetWantDiff { id, action } => {
            table.set("type", "set_want_diff")?;
            table.set("id", *id)?;
            table.set("action", action.as_str())?;
        }
        Msg::SetBridgeDiff { bridge_id, action } => {
            table.set("type", "set_bridge_diff")?;
            table.set("bridge_id", bridge_id.as_str())?;
            table.set("action", action.as_str())?;
        }
        Msg::DeleteExample { example_id } => {
            table.set("type", "delete_example")?;
            table.set("example_id", example_id.as_str())?;
        }
        Msg::FitAll { width, height } => {
            table.set("type", "fit_all")?;
            table.set("width", *width)?;
            table.set("height", *height)?;
        }
        Msg::ActualSize { width, height } => {
            table.set("type", "actual_size")?;
            table.set("width", *width)?;
            table.set("height", *height)?;
        }
        Msg::FocusBlock { id, width, height } => {
            table.set("type", "focus_block")?;
            table.set("id", *id)?;
            table.set("width", *width)?;
            table.set("height", *height)?;
        }
        Msg::NewCanvas => table.set("type", "new_canvas")?,
        Msg::LoadExample => table.set("type", "load_example")?,
        Msg::UndoDelete => table.set("type", "undo_delete")?,
        Msg::RequestDelete(_) | Msg::RequestNewCanvas | Msg::RequestExample => {
            table.set("type", "noop")?
        }
        Msg::DeleteBlock(id) => {
            table.set("type", "delete_block")?;
            table.set("id", *id)?;
        }
        Msg::SetDraft { id, content } => {
            table.set("type", "set_draft")?;
            table.set("id", *id)?;
            table.set("content", content_value(lua, content)?)?;
        }
        Msg::AddTableRow(id) | Msg::AddTableColumn(id) => {
            table.set(
                "type",
                if matches!(message, Msg::AddTableRow(_)) {
                    "add_table_row"
                } else {
                    "add_table_column"
                },
            )?;
            table.set("id", *id)?;
        }
        Msg::SetTableCell {
            id,
            row,
            column,
            value,
        } => {
            table.set("type", "set_table_cell")?;
            table.set("id", *id)?;
            table.set(
                "row",
                row.checked_add(1)
                    .ok_or_else(|| LuaError::external("row index too large"))?,
            )?;
            table.set(
                "column",
                column
                    .checked_add(1)
                    .ok_or_else(|| LuaError::external("column index too large"))?,
            )?;
            table.set("value", value.as_str())?;
        }
        Msg::RenameTableColumn { id, column, value } => {
            table.set("type", "rename_table_column")?;
            table.set("id", *id)?;
            table.set(
                "column",
                column
                    .checked_add(1)
                    .ok_or_else(|| LuaError::external("column index too large"))?,
            )?;
            table.set("value", value.as_str())?;
        }
        Msg::DragBlock { id, delta } => {
            table.set("type", "move_block")?;
            table.set("id", *id)?;
            table.set("dx", delta.x)?;
            table.set("dy", delta.y)?;
        }
        Msg::ResizeBlock { id, new_size } => {
            table.set("type", "resize_block")?;
            table.set("id", *id)?;
            table.set("width", new_size.x)?;
            table.set("height", new_size.y)?;
        }
        Msg::BeginEdit(id) => {
            table.set("type", "begin_edit")?;
            table.set("id", *id)?;
        }
        Msg::CommitEdit(id) => {
            table.set("type", "commit_edit")?;
            table.set("id", *id)?;
        }
        Msg::DiscardEdit(id) => {
            table.set("type", "discard_edit")?;
            table.set("id", *id)?;
        }
        Msg::RunCode(id) => {
            table.set("type", "run_code")?;
            table.set("id", *id)?;
        }
        Msg::ToggleInput { code_id, table_id } => {
            table.set("type", "toggle_input")?;
            table.set("code_id", *code_id)?;
            table.set("table_id", *table_id)?;
        }
        Msg::InsertSnippet { code_id, snippet } => {
            table.set("type", "insert_snippet")?;
            table.set("id", *code_id)?;
            table.set("snippet", snippet.as_str())?;
        }
        Msg::ScaleUi(step) => {
            table.set("type", "scale_ui")?;
            table.set("step", *step)?;
        }
        Msg::RunFinished(result) => {
            table.set("type", "run_finished")?;
            table.set("id", result.code_id)?;
            if let Some(error) = &result.error {
                table.set("error", error.as_str())?;
            }
            table.set("cache_hit", result.cache_hit)?;
            table.set("elapsed_ms", result.elapsed_ms)?;
            table.set("outputs", lua.to_value(&result.outputs)?)?;
        }
        Msg::BringToFront(id) => {
            table.set("type", "bring_to_front")?;
            table.set("id", *id)?;
        }
        Msg::PanBy(delta) => {
            table.set("type", "pan_by")?;
            table.set("dx", delta.x)?;
            table.set("dy", delta.y)?;
        }
        Msg::Zoom {
            factor,
            center,
            canvas_min,
        } => {
            table.set("type", "zoom")?;
            table.set("factor", *factor)?;
            table.set("center_x", center.x)?;
            table.set("center_y", center.y)?;
            table.set("canvas_min_x", canvas_min.x)?;
            table.set("canvas_min_y", canvas_min.y)?;
        }
        Msg::TakeScreenshot => table.set("type", "noop")?,
    }
    Ok(table)
}

fn block_kind_name(kind: BlockKind) -> &'static str {
    match kind {
        BlockKind::Text => "text",
        BlockKind::Code => "code",
        BlockKind::Table => "table",
    }
}

fn content_value(lua: &Lua, content: &BlockContent) -> LuaResult<Table> {
    let table = lua.create_table()?;
    match content {
        BlockContent::Text(value) => {
            table.set("kind", "text")?;
            table.set("value", value.as_str())?;
        }
        BlockContent::Code(value) => {
            table.set("kind", "code")?;
            table.set("value", value.as_str())?;
        }
        BlockContent::Table(data) => {
            table.set("kind", "table")?;
            let value = lua.create_table()?;
            let columns = lua.create_table()?;
            for (index, column) in data.columns.iter().enumerate() {
                columns.set(index + 1, column.as_str())?;
            }
            let rows = lua.create_table()?;
            for (row_index, row) in data.rows.iter().enumerate() {
                let lua_row = lua.create_table()?;
                for (column_index, cell) in row.iter().enumerate() {
                    lua_row.set(column_index + 1, cell.as_str())?;
                }
                rows.set(row_index + 1, lua_row)?;
            }
            value.set("columns", columns)?;
            value.set("rows", rows)?;
            table.set("value", value)?;
        }
    }
    Ok(table)
}

/// Lua source is stored separately and embedded into the binary at compile time.
const LUA_APP_SCRIPT: &str = include_str!("../lua/app.lua");
/// Modules `app.lua` loads with `require`.
const LUA_MODULES: [(&str, &str); 9] = [
    ("example", include_str!("../lua/example.lua")),
    ("demo", include_str!("../lua/demo.lua")),
    ("snippets", include_str!("../lua/snippets.lua")),
    ("blocks", include_str!("../lua/blocks.lua")),
    ("dataflow", include_str!("../lua/dataflow.lua")),
    ("examples", include_str!("../lua/examples.lua")),
    ("bridge", include_str!("../lua/bridge.lua")),
    ("notebook", include_str!("../lua/notebook.lua")),
    ("comparison", include_str!("../lua/comparison.lua")),
];

/// Lua's handle on the object store.
struct StoreHandle(Arc<ObjectStore>);

impl UserData for StoreHandle {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        // store:commit(uuid, content, parent_sha256) -> { sha256, content }
        methods.add_method(
            "commit",
            |lua, this, (uuid, content, parent): (String, Value, Option<String>)| {
                let uuid = uuid.parse::<Uuid>().map_err(LuaError::external)?;
                let content: BlockContent = lua.from_value_with(content, FROM_LUA)?;
                let parent = parent
                    .map(|hash| hash.parse::<Sha256Hash>())
                    .transpose()
                    .map_err(LuaError::external)?;
                let payload = payload_from_content(&content).map_err(LuaError::external)?;
                let shown = content_from_payload(&payload);
                let sha256 = this
                    .0
                    .commit(uuid, parent, payload)
                    .map_err(LuaError::external)?;
                let result = lua.create_table()?;
                result.set("sha256", sha256.as_hex())?;
                result.set("content", lua.to_value(&shown)?)?;
                Ok(result)
            },
        );
    }
}

/// Userdata wrapper for CanvasManifest.
impl UserData for CanvasManifest {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method_mut("remove_block", |_, this, uuid_str: String| {
            let uuid = uuid_str
                .parse::<uuid::Uuid>()
                .map_err(|e| LuaError::external(e.to_string()))?;
            this.blocks.retain(|b| b.uuid != uuid);
            Ok(())
        });

        methods.add_method_mut("add_block", |_, this, entry: Table| {
            let block: BlockEntry = deserialize_block_entry(&entry)?;
            this.blocks.push(block);
            Ok(())
        });

        methods.add_method("get_block", |lua, this, uuid_str: String| {
            let uuid = uuid_str
                .parse::<uuid::Uuid>()
                .map_err(|e| LuaError::external(e.to_string()))?;
            if let Some(b) = this.blocks.iter().find(|b| b.uuid == uuid) {
                Ok(serialize_block_entry(lua, b)?)
            } else {
                Ok(Value::Nil)
            }
        });

        methods.add_method("save", |_, this, path: String| {
            this.save(&path).map_err(LuaError::external)
        });

        methods.add_method_mut("load", |_, this, path: String| {
            let loaded = CanvasManifest::load(&path).map_err(LuaError::external)?;
            *this = loaded;
            Ok(())
        });
    }
}

fn serialize_block_entry(lua: &Lua, entry: &BlockEntry) -> LuaResult<Value> {
    let table = lua.create_table()?;
    table.set("uuid", entry.uuid.to_string())?;
    table.set("kind", format!("{:?}", entry.kind).to_lowercase())?;
    table.set("role", format!("{:?}", entry.role).to_lowercase())?;
    table.set("title", entry.title.clone())?;
    table.set("head_sha256", entry.head_sha256.as_hex())?;
    table.set("x", entry.x)?;
    table.set("y", entry.y)?;
    table.set("width", entry.width)?;
    table.set("height", entry.height)?;
    table.set("hidden", entry.hidden)?;
    Ok(Value::Table(table))
}

fn deserialize_block_entry(table: &Table) -> LuaResult<BlockEntry> {
    let kind_str: String = table.get("kind")?;
    let role_str: String = table.get("role")?;
    let head_sha256_str: String = table.get("head_sha256")?;
    let uuid_str: String = table.get("uuid")?;
    let title: String = table.get("title")?;
    let x: f32 = table.get("x")?;
    let y: f32 = table.get("y")?;
    let width: f32 = table.get("width")?;
    let height: f32 = table.get("height")?;
    let hidden: bool = table.get("hidden")?;

    let uuid = uuid_str
        .parse::<uuid::Uuid>()
        .map_err(|e| LuaError::external(e.to_string()))?;
    let head_sha256 = head_sha256_str
        .parse::<Sha256Hash>()
        .map_err(|e| LuaError::external(e.to_string()))?;

    Ok(BlockEntry {
        id: None,
        uuid,
        kind: match kind_str.as_str() {
            "text" => BlockKind::Text,
            "code" => BlockKind::Code,
            "table" => BlockKind::Table,
            _ => return Err(LuaError::external(format!("unknown kind: {kind_str}"))),
        },
        role: match role_str.as_str() {
            "have" => BlockRole::Have,
            "want" => BlockRole::Want,
            "derived" => BlockRole::Derived,
            "input" => BlockRole::Input,
            "note" => BlockRole::Note,
            "transform" => BlockRole::Transform,
            _ => return Err(LuaError::external(format!("unknown role: {role_str}"))),
        },
        title,
        head_sha256,
        x,
        y,
        width,
        height,
        hidden,
    })
}

impl UserData for Sha256Hash {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{BlockContent, CanvasBlock, RunStatus, TableData, Tone};
    use crate::cas::BlockKind;
    use crate::test_support::TempWorkspace;
    use egui::Vec2;

    /// Fields drop in order: the engine (and its store's writer) stops
    /// before the folder is removed.
    struct Harness {
        engine: LuaStateEngine,
        _folder: TempWorkspace,
    }

    impl std::ops::Deref for Harness {
        type Target = LuaStateEngine;
        fn deref(&self) -> &LuaStateEngine {
            &self.engine
        }
    }

    impl Harness {
        fn block(&self, id: u64) -> CanvasBlock {
            self.snapshot()
                .unwrap()
                .blocks
                .into_iter()
                .find(|block| block.id == id)
                .unwrap()
        }

        fn titled(&self, title: &str) -> CanvasBlock {
            self.snapshot()
                .unwrap()
                .blocks
                .into_iter()
                .find(|block| block.title.as_deref() == Some(title))
                .unwrap_or_else(|| panic!("no block titled {title}"))
        }
    }

    fn engine_with(start: Start) -> Harness {
        let folder = TempWorkspace::new();
        let store = Arc::new(ObjectStore::open(folder.path()).unwrap());
        Harness {
            engine: LuaStateEngine::new(store, start).unwrap(),
            _folder: folder,
        }
    }

    fn test_engine() -> Harness {
        engine_with(Start::Blank)
    }

    #[test]
    fn drag_message_moves_block_through_lua_snapshot() {
        let engine = test_engine();
        engine
            .apply_messages(&[Msg::AddBlock(BlockKind::Text)])
            .unwrap();
        let original = engine.block(1).pos;

        engine
            .apply_messages(&[Msg::DragBlock {
                id: 1,
                delta: Vec2::new(80.0, 40.0),
            }])
            .unwrap();

        assert_eq!(engine.block(1).pos, original + Vec2::new(80.0, 40.0));
    }

    #[test]
    fn aligning_blocks_uses_creation_order_after_bringing_one_to_front() {
        let engine = test_engine();
        engine
            .apply_messages(&[
                Msg::AddBlock(BlockKind::Text),
                Msg::AddBlock(BlockKind::Text),
                Msg::AddBlock(BlockKind::Text),
                Msg::BringToFront(1),
                Msg::AlignBlocks,
            ])
            .unwrap();
        let snapshot = engine.snapshot().unwrap();
        assert_eq!(
            snapshot.blocks.iter().map(|b| b.id).collect::<Vec<_>>(),
            vec![2, 3, 1]
        );
        assert_eq!(engine.block(1).pos, egui::pos2(24.0, 24.0));
        assert_eq!(engine.block(2).pos, egui::pos2(24.0, 268.0));
        assert_eq!(engine.block(3).pos, egui::pos2(24.0, 512.0));
    }

    #[test]
    fn flow_orders_dependencies_without_changing_canvas_positions_or_editing() {
        use crate::app::{RunOutput, RunResult};
        let engine = test_engine();
        engine
            .apply_messages(&[
                Msg::AddBlock(BlockKind::Table),
                Msg::AddBlock(BlockKind::Code),
                Msg::AddBlock(BlockKind::Code),
                Msg::ToggleInput {
                    code_id: 2,
                    table_id: 1,
                },
                Msg::RunCode(2),
                Msg::RunFinished(RunResult {
                    code_id: 2,
                    error: None,
                    cache_hit: false,
                    elapsed_ms: 1.0,
                    outputs: vec![RunOutput {
                        binding: "result".into(),
                        uuid: Uuid::now_v7().to_string(),
                        sha256: "a".repeat(64),
                        content: BlockContent::Table(TableData {
                            columns: vec!["value".into()],
                            rows: vec![vec!["1".into()]],
                        }),
                    }],
                }),
                Msg::ToggleInput {
                    code_id: 3,
                    table_id: 4,
                },
            ])
            .unwrap();
        let before = engine.snapshot().unwrap();
        let positions: Vec<_> = before.blocks.iter().map(|b| (b.id, b.pos)).collect();
        engine
            .apply_messages(&[
                Msg::SetFlowMode(true),
                Msg::BeginEdit(3),
                Msg::SetDraft {
                    id: 3,
                    content: BlockContent::Code("edited in flow".into()),
                },
                Msg::CommitEdit(3),
            ])
            .unwrap();
        let flow = engine.snapshot().unwrap();
        assert!(flow.flow_mode);
        assert_eq!(flow.flow_order, vec![1, 2, 4, 3]);
        assert_eq!(
            flow.blocks
                .iter()
                .map(|b| (b.id, b.pos))
                .collect::<Vec<_>>(),
            positions
        );
        assert_eq!(
            engine.block(3).content,
            BlockContent::Code("edited in flow".into())
        );
        engine.apply_messages(&[Msg::SetFlowMode(false)]).unwrap();
        assert!(!engine.snapshot().unwrap().flow_mode);
    }

    #[test]
    fn fit_all_keeps_visible_blocks_inside_the_viewport() {
        let engine = test_engine();
        engine
            .apply_messages(&[
                Msg::AddBlock(BlockKind::Text),
                Msg::AddBlock(BlockKind::Text),
                Msg::DragBlock {
                    id: 2,
                    delta: Vec2::new(1400.0, 900.0),
                },
                Msg::FitAll {
                    width: 800.0,
                    height: 600.0,
                },
            ])
            .unwrap();
        let snapshot = engine.snapshot().unwrap();
        assert!(snapshot.camera.zoom < 1.0);
        for block in &snapshot.blocks {
            let top_left = snapshot.camera.world_to_screen(egui::Pos2::ZERO, block.pos);
            let bottom_right = top_left + block.size * snapshot.camera.zoom;
            assert!(top_left.x >= 0.0 && top_left.y >= 0.0);
            assert!(bottom_right.x <= 800.0 && bottom_right.y <= 600.0);
        }
        engine
            .apply_messages(&[Msg::FocusBlock {
                id: 2,
                width: 800.0,
                height: 600.0,
            }])
            .unwrap();
        let focused = engine.snapshot().unwrap();
        let block = focused.blocks.iter().find(|b| b.id == 2).unwrap();
        assert_eq!(focused.camera.zoom, 1.0);
        let center = focused
            .camera
            .world_to_screen(egui::Pos2::ZERO, block.pos + block.size * 0.5);
        assert_eq!(center, egui::pos2(400.0, 300.0));
    }

    #[test]
    fn undo_delete_restores_block_content_and_wiring() {
        let engine = test_engine();
        engine
            .apply_messages(&[
                Msg::AddBlock(BlockKind::Table),
                Msg::AddBlock(BlockKind::Code),
                Msg::ToggleInput {
                    code_id: 2,
                    table_id: 1,
                },
            ])
            .unwrap();
        let before = engine.snapshot().unwrap();
        let hash = engine.block(1).head_sha256;
        engine.apply_messages(&[Msg::DeleteBlock(1)]).unwrap();
        let deleted = engine.snapshot().unwrap();
        assert!(deleted.can_undo_delete);
        assert!(deleted.arrows.is_empty());
        engine.apply_messages(&[Msg::UndoDelete]).unwrap();
        let restored = engine.snapshot().unwrap();
        assert!(!restored.can_undo_delete);
        assert_eq!(restored.arrows, before.arrows);
        assert_eq!(engine.block(1).head_sha256, hash);
        assert_eq!(
            restored.blocks.iter().map(|b| b.id).collect::<Vec<_>>(),
            vec![1, 2]
        );
    }

    #[test]
    fn undo_delete_refuses_to_restore_a_cycle() {
        use crate::app::{RunOutput, RunResult};
        let engine = test_engine();
        let result = |code_id| {
            Msg::RunFinished(RunResult {
                code_id,
                error: None,
                cache_hit: false,
                elapsed_ms: 0.0,
                outputs: vec![RunOutput {
                    binding: "result".into(),
                    uuid: Uuid::now_v7().to_string(),
                    sha256: "a".repeat(64),
                    content: BlockContent::Table(TableData {
                        columns: vec![],
                        rows: vec![],
                    }),
                }],
            })
        };
        engine
            .apply_messages(&[
                Msg::AddBlock(BlockKind::Code),
                Msg::AddBlock(BlockKind::Code),
                Msg::RunCode(1),
                result(1),
                Msg::ToggleInput {
                    code_id: 2,
                    table_id: 3,
                },
                Msg::DeleteBlock(3),
                Msg::RunCode(2),
                result(2),
                Msg::ToggleInput {
                    code_id: 1,
                    table_id: 4,
                },
                Msg::UndoDelete,
            ])
            .unwrap();
        let snapshot = engine.snapshot().unwrap();
        assert!(snapshot.can_undo_delete);
        assert!(!snapshot.blocks.iter().any(|block| block.id == 3));
        assert!(snapshot.notice.unwrap().contains("connections"));
        assert_eq!(snapshot.arrows.len(), 2);
    }

    #[test]
    fn worker_result_for_an_older_input_is_not_applied() {
        use crate::app::{RunOutput, RunResult};
        let engine = test_engine();
        engine
            .apply_messages(&[
                Msg::AddBlock(BlockKind::Table),
                Msg::AddBlock(BlockKind::Code),
                Msg::ToggleInput {
                    code_id: 2,
                    table_id: 1,
                },
                Msg::RunCode(2),
                Msg::BeginEdit(1),
                Msg::SetDraft {
                    id: 1,
                    content: BlockContent::Table(TableData {
                        columns: vec!["value".into()],
                        rows: vec![vec!["2".into()]],
                    }),
                },
                Msg::CommitEdit(1),
                Msg::RunFinished(RunResult {
                    code_id: 2,
                    error: None,
                    cache_hit: false,
                    elapsed_ms: 1.0,
                    outputs: vec![RunOutput {
                        binding: "result".into(),
                        uuid: Uuid::now_v7().to_string(),
                        sha256: "a".repeat(64),
                        content: BlockContent::Table(TableData {
                            columns: vec!["value".into()],
                            rows: vec![vec!["1".into()]],
                        }),
                    }],
                }),
            ])
            .unwrap();
        let snapshot = engine.snapshot().unwrap();
        assert_eq!(snapshot.blocks.len(), 2, "stale output was not added");
        assert_eq!(
            engine.block(2).run.unwrap().status,
            crate::app::RunStatus::Stale
        );
    }

    #[test]
    fn reducer_creates_edits_discards_commits_and_pans() {
        let engine = test_engine();

        engine
            .apply_messages(&[Msg::AddBlock(BlockKind::Text)])
            .unwrap();
        let created = engine.snapshot().unwrap();
        assert_eq!(created.blocks.len(), 1);
        let block = engine.block(1);
        assert_eq!(block.content, BlockContent::Text(String::new()));
        // Simple header by default; the technical one is kept in `detail`.
        assert_eq!(block.label, "Text");
        assert!(
            block.detail.starts_with("Text #1 · note · "),
            "{}",
            block.detail
        );

        engine
            .apply_messages(&[
                Msg::BeginEdit(1),
                Msg::SetDraft {
                    id: 1,
                    content: BlockContent::Text("discard this draft".to_owned()),
                },
            ])
            .unwrap();
        let block = engine.block(1);
        assert!(block.edit_mode);
        assert_eq!(block.label, "Text · editing");
        assert_eq!(block.detail, "Text #1 · editing");
        assert_eq!(block.content, BlockContent::Text(String::new()));
        assert_eq!(
            block.draft,
            Some(BlockContent::Text("discard this draft".to_owned()))
        );

        engine.apply_messages(&[Msg::DiscardEdit(1)]).unwrap();
        let discarded = engine.snapshot().unwrap();
        let block = engine.block(1);
        assert!(!block.edit_mode);
        assert!(block.draft.is_none());
        assert_eq!(block.content, BlockContent::Text(String::new()));

        let original_camera = discarded.camera.offset;
        engine
            .apply_messages(&[
                Msg::BeginEdit(1),
                Msg::SetDraft {
                    id: 1,
                    content: BlockContent::Text("keep this draft".to_owned()),
                },
                Msg::CommitEdit(1),
                Msg::PanBy(Vec2::new(24.0, -12.0)),
            ])
            .unwrap();
        let committed = engine.snapshot().unwrap();
        let block = engine.block(1);
        assert!(!block.edit_mode);
        assert!(block.draft.is_none());
        assert_eq!(
            block.content,
            BlockContent::Text("keep this draft".to_owned())
        );
        assert_eq!(
            committed.camera.offset,
            original_camera + Vec2::new(24.0, -12.0)
        );
    }

    #[test]
    fn table_edit_messages_change_only_the_draft_until_commit() {
        let engine = test_engine();
        engine
            .apply_messages(&[Msg::AddBlock(BlockKind::Table), Msg::BeginEdit(1)])
            .unwrap();
        let original = engine.block(1).content;
        engine
            .apply_messages(&[
                Msg::RenameTableColumn {
                    id: 1,
                    column: 0,
                    value: "name".into(),
                },
                Msg::SetTableCell {
                    id: 1,
                    row: 0,
                    column: 0,
                    value: "first".into(),
                },
                Msg::AddTableRow(1),
                Msg::AddTableColumn(1),
                Msg::SetTableCell {
                    id: 1,
                    row: 1,
                    column: 1,
                    value: "second".into(),
                },
            ])
            .unwrap();
        let editing = engine.block(1);
        assert_eq!(editing.content, original);
        assert_eq!(
            editing.draft,
            Some(BlockContent::Table(TableData {
                columns: vec!["name".into(), "column_2".into()],
                rows: vec![
                    vec!["first".into(), "".into()],
                    vec!["".into(), "second".into()]
                ],
            }))
        );
        engine.apply_messages(&[Msg::CommitEdit(1)]).unwrap();
        let committed = engine.block(1);
        assert!(!committed.edit_mode);
        assert_eq!(committed.content, editing.draft.unwrap());
        engine.apply_messages(&[Msg::AddTableRow(1)]).unwrap();
        assert_eq!(engine.block(1).content, committed.content);
    }

    #[test]
    fn lua_projects_run_availability_and_input_guidance() {
        let engine = test_engine();
        engine
            .apply_messages(&[Msg::AddBlock(BlockKind::Code)])
            .unwrap();
        let ready = engine.block(1);
        assert!(ready.run_enabled);
        assert!(ready.inputs_hint.contains("optional"));
        engine.apply_messages(&[Msg::BeginEdit(1)]).unwrap();
        let editing = engine.block(1);
        assert!(!editing.run_enabled);
        assert!(editing.run_hint.contains("Commit first"));
        engine
            .apply_messages(&[Msg::DiscardEdit(1), Msg::RunCode(1)])
            .unwrap();
        let running = engine.block(1);
        assert!(!running.run_enabled);
        assert_eq!(running.run_hint, "Already running");
    }

    #[test]
    fn reducer_creates_and_commits_starlark_code_block() {
        let engine = test_engine();
        engine
            .apply_messages(&[Msg::AddBlock(BlockKind::Code)])
            .unwrap();

        let block = engine.block(1);
        assert_eq!(block.kind, BlockKind::Code);
        let run = block.run.as_ref().unwrap();
        assert_eq!(run.status, RunStatus::Idle);
        assert_eq!(run.label, "not run yet");
        let BlockContent::Code(initial_source) = &block.content else {
            panic!("code blocks should contain code content");
        };
        assert!(initial_source.starts_with("def transform(inputs):"));

        let edited_source =
            "def transform(inputs):\n    return table(columns=[\"answer\"], rows=[[42]])";
        engine
            .apply_messages(&[
                Msg::BeginEdit(1),
                Msg::SetDraft {
                    id: 1,
                    content: BlockContent::Code(edited_source.to_owned()),
                },
            ])
            .unwrap();
        let block = engine.block(1);
        assert!(matches!(&block.content, BlockContent::Code(source) if source == initial_source));
        assert_eq!(
            block.draft,
            Some(BlockContent::Code(edited_source.to_owned()))
        );

        engine.apply_messages(&[Msg::CommitEdit(1)]).unwrap();
        let block = engine.block(1);
        assert_eq!(block.content, BlockContent::Code(edited_source.to_owned()));
        assert!(block.draft.is_none());
        assert!(!block.edit_mode);
    }

    #[test]
    fn the_example_names_inputs_after_table_titles_and_queues_its_runs() {
        let engine = engine_with(Start::Example);
        let snapshot = engine.snapshot().unwrap();
        // Ten example blocks plus the bridge's one empty step.
        assert_eq!(snapshot.blocks.len(), 11);

        let revenue = engine.titled("Revenue by category");
        assert_eq!(revenue.label, "Revenue by category");
        assert!(revenue.detail.starts_with("Code #"), "{}", revenue.detail);
        assert!(
            revenue
                .detail
                .contains("Revenue by category · transform · "),
            "{}",
            revenue.detail
        );
        let bindings: Vec<&str> = snapshot
            .arrows
            .iter()
            .filter(|arrow| arrow.to == revenue.id)
            .map(|arrow| arrow.binding.as_str())
            .collect();
        assert_eq!(bindings, ["orders", "products"]);
        assert_eq!(
            revenue.input_strip[0],
            "inputs.orders · 6 rows · order_id, customer, sku, qty, unit_price"
        );
        assert_eq!(
            revenue.input_strip[1],
            "inputs.products · 3 rows · sku, name, category"
        );

        // Runs wait for the workspace to dispatch them; the exercise is left
        // for the user to run.
        assert_eq!(revenue.run.unwrap().status, RunStatus::Running);
        let exercise = engine.titled("Exercise: fix me");
        assert_eq!(exercise.run.unwrap().status, RunStatus::Idle);
        let requests = engine.take_run_requests().unwrap();
        assert_eq!(requests.len(), 3);

        let want = engine.titled("Expected line totals");
        let badge = want.badge.unwrap();
        assert_eq!(
            (badge.text.as_str(), badge.tone),
            ("Not run yet", Tone::Warn)
        );
    }

    #[test]
    fn the_inputs_menu_and_strip_follow_the_connected_tables() {
        let engine = engine_with(Start::Example);
        let orders = engine.titled("Orders").id;
        let exercise = engine.titled("Exercise: fix me").id;
        let products = engine.titled("Products").id;
        engine
            .apply_messages(&[Msg::ToggleInput {
                code_id: exercise,
                table_id: products,
            }])
            .unwrap();
        let choices = engine.block(exercise).input_choices;
        let orders_choice = choices.iter().find(|c| c.table_id == orders).unwrap();
        assert!(orders_choice.checked);
        assert_eq!(
            orders_choice.label,
            format!("Table #{orders} Orders  →  inputs.orders")
        );
        let products_choice = choices.iter().find(|c| c.table_id == products).unwrap();
        assert!(products_choice.checked && products_choice.enabled);

        // Untitled tables are named after their id.
        engine
            .apply_messages(&[Msg::AddBlock(BlockKind::Table)])
            .unwrap();
        let untitled = engine.snapshot().unwrap().blocks.len() as u64;
        engine
            .apply_messages(&[Msg::ToggleInput {
                code_id: exercise,
                table_id: untitled,
            }])
            .unwrap();
        let strip = engine.block(exercise).input_strip;
        let expected = format!("inputs.table_{untitled} · 1 row · column_1");
        assert!(strip[2].starts_with(&expected), "{strip:?}");
    }

    #[test]
    fn starters_use_the_connected_tables_and_their_columns() {
        let engine = test_engine();
        engine
            .apply_messages(&[
                Msg::AddBlock(BlockKind::Table),
                Msg::BeginEdit(1),
                Msg::SetDraft {
                    id: 1,
                    content: BlockContent::Table(TableData {
                        columns: vec!["customer".into(), "qty".into()],
                        rows: vec![
                            vec!["Ana".into(), "4".into()],
                            vec!["Ben".into(), "2".into()],
                        ],
                    }),
                },
                Msg::CommitEdit(1),
                Msg::AddBlock(BlockKind::Code),
                Msg::ToggleInput {
                    code_id: 2,
                    table_id: 1,
                },
                Msg::InsertSnippet {
                    code_id: 2,
                    snippet: "group".into(),
                },
            ])
            .unwrap();
        let code = engine.block(2);
        assert!(code.edit_mode, "a starter opens the editor");
        let Some(BlockContent::Code(source)) = &code.draft else {
            panic!("expected a code draft");
        };
        assert!(
            source.contains("for row in inputs.table_1.rows:"),
            "{source}"
        );
        assert!(source.contains("key = row[\"customer\"]"), "{source}");
        assert!(source.contains("+ row[\"qty\"]"), "{source}");
        assert!(!source.contains("# Example names"), "{source}");
        let BlockContent::Code(committed) = &code.content else {
            unreachable!()
        };
        assert!(committed.contains("return table(columns=[], rows=[])"));

        // With no inputs, a starter uses example names and says so.
        engine
            .apply_messages(&[
                Msg::AddBlock(BlockKind::Code),
                Msg::InsertSnippet {
                    code_id: 3,
                    snippet: "join".into(),
                },
            ])
            .unwrap();
        let Some(BlockContent::Code(source)) = engine.block(3).draft else {
            panic!("expected a code draft");
        };
        assert!(
            source.starts_with("# Example names: tick two tables"),
            "{source}"
        );
        assert!(source.contains("left = inputs.orders"), "{source}");
        assert!(source.contains("by_key[row[\"sku\"]] = row"), "{source}");

        let menu: Vec<String> = engine
            .snapshot()
            .unwrap()
            .snippets
            .into_iter()
            .map(|snippet| snippet.id)
            .collect();
        assert_eq!(menu, ["filter", "compute", "group", "join", "split"]);
    }

    #[test]
    fn ui_scale_steps_between_presets_and_resets() {
        let engine = test_engine();
        assert_eq!(engine.snapshot().unwrap().ui_scale_label, "100%");
        engine.apply_messages(&[Msg::ScaleUi(1)]).unwrap();
        let snapshot = engine.snapshot().unwrap();
        assert!((snapshot.ui_scale - 1.1).abs() < 1e-6);
        assert_eq!(snapshot.ui_scale_label, "110%");
        engine
            .apply_messages(&(0..20).map(|_| Msg::ScaleUi(-1)).collect::<Vec<_>>())
            .unwrap();
        assert_eq!(engine.snapshot().unwrap().ui_scale_label, "67%");
        engine.apply_messages(&[Msg::ScaleUi(0)]).unwrap();
        assert_eq!(engine.snapshot().unwrap().ui_scale_label, "100%");
    }
}
