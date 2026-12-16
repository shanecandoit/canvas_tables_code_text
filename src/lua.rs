//! Embedded Lua (mlua) VM for the application state engine.
//!
//! The Lua VM owns the authoritative in-memory document state.
//! Rust provides typed host API (userdata/FFI) for CAS operations.

pub use mlua::Lua;

use std::sync::Arc;

use serde::Deserialize;
use uuid::Uuid;

use crate::app::{BlockContent, LuaDocument, Msg, RenderSnapshot};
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
    pub fn new(store: Arc<ObjectStore>) -> LuaResult<Self> {
        let lua = Lua::new();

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
        lua.globals().set("host", host)?;
        let manifest = CanvasManifest::new("Untitled".to_owned());
        lua.globals()
            .set("manifest", lua.create_userdata(manifest)?)?;

        lua.load(LUA_APP_SCRIPT).exec()?;
        let initialize: Function = lua.globals().get("initialize")?;
        initialize.call::<()>(())?;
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
}

fn message_value(lua: &Lua, message: &Msg) -> LuaResult<Table> {
    let table = lua.create_table()?;
    match message {
        Msg::AddBlock(kind) => {
            table.set("type", "add_block")?;
            table.set("kind", block_kind_name(*kind))?;
        }
        Msg::AlignBlocks => table.set("type", "align_blocks")?,
        Msg::DeleteBlock(id) => {
            table.set("type", "delete_block")?;
            table.set("id", *id)?;
        }
        Msg::SetDraft { id, content } => {
            table.set("type", "set_draft")?;
            table.set("id", *id)?;
            table.set("content", content_value(lua, content)?)?;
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
        Msg::RunFinished(result) => {
            table.set("type", "run_finished")?;
            table.set("id", result.code_id)?;
            if let Some(error) = &result.error {
                table.set("error", error.as_str())?;
            }
            table.set("cache_hit", result.cache_hit)?;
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
    use crate::app::BlockContent;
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

    fn test_engine() -> Harness {
        let folder = TempWorkspace::new();
        let store = Arc::new(ObjectStore::open(folder.path()).unwrap());
        Harness {
            engine: LuaStateEngine::new(store).unwrap(),
            _folder: folder,
        }
    }

    #[test]
    fn drag_message_moves_block_through_lua_snapshot() {
        let engine = test_engine();
        let before = engine.snapshot().unwrap();
        let original = before
            .blocks
            .iter()
            .find(|block| block.id == 2)
            .unwrap()
            .pos;

        engine
            .apply_messages(&[Msg::DragBlock {
                id: 2,
                delta: Vec2::new(80.0, 40.0),
            }])
            .unwrap();

        let after = engine.snapshot().unwrap();
        let moved = after.blocks.iter().find(|block| block.id == 2).unwrap().pos;
        assert_eq!(moved, original + Vec2::new(80.0, 40.0));
    }

    #[test]
    fn reducer_creates_edits_discards_commits_and_pans() {
        let engine = test_engine();

        engine
            .apply_messages(&[Msg::AddBlock(BlockKind::Text)])
            .unwrap();
        let created = engine.snapshot().unwrap();
        assert_eq!(created.blocks.len(), 4);
        let block = created.blocks.iter().find(|block| block.id == 4).unwrap();
        assert_eq!(block.content, BlockContent::Text(String::new()));

        engine
            .apply_messages(&[
                Msg::BeginEdit(4),
                Msg::SetDraft {
                    id: 4,
                    content: BlockContent::Text("discard this draft".to_owned()),
                },
            ])
            .unwrap();
        let editing = engine.snapshot().unwrap();
        let block = editing.blocks.iter().find(|block| block.id == 4).unwrap();
        assert!(block.edit_mode);
        assert_eq!(block.content, BlockContent::Text(String::new()));
        assert_eq!(
            block.draft,
            Some(BlockContent::Text("discard this draft".to_owned()))
        );

        engine.apply_messages(&[Msg::DiscardEdit(4)]).unwrap();
        let discarded = engine.snapshot().unwrap();
        let block = discarded.blocks.iter().find(|block| block.id == 4).unwrap();
        assert!(!block.edit_mode);
        assert!(block.draft.is_none());
        assert_eq!(block.content, BlockContent::Text(String::new()));

        let original_camera = discarded.camera.offset;
        engine
            .apply_messages(&[
                Msg::BeginEdit(4),
                Msg::SetDraft {
                    id: 4,
                    content: BlockContent::Text("keep this draft".to_owned()),
                },
                Msg::CommitEdit(4),
                Msg::PanBy(Vec2::new(24.0, -12.0)),
            ])
            .unwrap();
        let committed = engine.snapshot().unwrap();
        let block = committed.blocks.iter().find(|block| block.id == 4).unwrap();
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
    fn reducer_creates_and_commits_starlark_code_block() {
        let engine = test_engine();
        engine
            .apply_messages(&[Msg::AddBlock(BlockKind::Code)])
            .unwrap();

        let created = engine.snapshot().unwrap();
        let block = created.blocks.iter().find(|block| block.id == 4).unwrap();
        assert_eq!(block.kind, BlockKind::Code);
        let BlockContent::Code(initial_source) = &block.content else {
            panic!("code blocks should contain code content");
        };
        assert!(initial_source.starts_with("def transform(inputs):"));

        let edited_source =
            "def transform(inputs):\n    return table(columns=[\"answer\"], rows=[[42]])";
        engine
            .apply_messages(&[
                Msg::BeginEdit(4),
                Msg::SetDraft {
                    id: 4,
                    content: BlockContent::Code(edited_source.to_owned()),
                },
            ])
            .unwrap();
        let editing = engine.snapshot().unwrap();
        let block = editing.blocks.iter().find(|block| block.id == 4).unwrap();
        assert!(matches!(&block.content, BlockContent::Code(source) if source == initial_source));
        assert_eq!(
            block.draft,
            Some(BlockContent::Code(edited_source.to_owned()))
        );

        engine.apply_messages(&[Msg::CommitEdit(4)]).unwrap();
        let committed = engine.snapshot().unwrap();
        let block = committed.blocks.iter().find(|block| block.id == 4).unwrap();
        assert_eq!(block.content, BlockContent::Code(edited_source.to_owned()));
        assert!(block.draft.is_none());
        assert!(!block.edit_mode);
    }
}
