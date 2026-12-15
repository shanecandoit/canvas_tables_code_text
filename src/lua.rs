//! Embedded Lua (mlua) VM for the application state engine.
//!
//! The Lua VM owns the authoritative in-memory document state.
//! Rust provides typed host API (userdata/FFI) for CAS operations.

pub use mlua::Lua;

use crate::app::{BlockContent, LuaDocument, Msg, RenderSnapshot};
use crate::canonical::Sha256Hash;
use crate::cas::{BlockKind, BlockPayload, Cas, CasObject};
use crate::manifest::{BlockEntry, BlockRole, CanvasManifest};
use mlua::{
    Error as LuaError, Function, LuaSerdeExt, Result as LuaResult, Table, UserData,
    UserDataMethods, Value,
};

/// Embedded Lua reducer. It is the single owner of mutable document state;
/// Rust keeps only the latest projection needed by egui for rendering.
pub struct LuaStateEngine {
    lua: Lua,
}

impl LuaStateEngine {
    pub fn new() -> LuaResult<Self> {
        let lua = Lua::new();

        // Register Rust-owned effects and persistence services.
        let cas = Cas::new(".").map_err(LuaError::external)?;
        lua.globals().set("cas", lua.create_userdata(cas)?)?;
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

    /// Return a read-only projection for the Rust renderer.
    pub fn snapshot(&self) -> LuaResult<RenderSnapshot> {
        let snapshot: Function = self.lua.globals().get("snapshot")?;
        let value: Value = snapshot.call(())?;
        let document: LuaDocument = self.lua.from_value(value)?;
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

/// The embedded Lua application script.
const LUA_APP_SCRIPT: &str = r#"
-- The single mutable document model lives here. Rust sends a frame's
-- messages to apply_messages and reads a snapshot for egui rendering.
local document

function initialize()
    document = {
        next_id = 4,
        camera = { zoom = 1, offset_x = 20, offset_y = 20 },
        blocks = {
            {
                id = 1, kind = "text", x = 20, y = 40, width = 340, height = 220,
                hidden = false, edit_mode = false,
                content = { kind = "text", value = [=[Welcome!

- Add Text, Code, or Table blocks from the toolbar.
- Drag a title bar to move a block anywhere on the canvas.
- Drag the blue origin handle to move the canvas.
- Middle-drag, Space+drag, or scroll to pan.
- Zoom is currently disabled.
- Use the pencil button to edit; Ctrl+Enter commits and Esc discards.]=] }
            },
            {
                id = 2, kind = "text", x = 300, y = 110, width = 340, height = 220,
                hidden = false, edit_mode = false,
                content = { kind = "text", value = "Drag me around.\n\nThis is a plain text block." }
            },
            {
                id = 3, kind = "table", x = 110, y = 290, width = 340, height = 220,
                hidden = false, edit_mode = false,
                content = {
                    kind = "table",
                    value = {
                        columns = { "sku", "qty", "price" },
                        rows = {
                            { "A-100", "4", "12.50" },
                            { "B-205", "2", "30.00" }
                        }
                    }
                }
            }
        }
    }
end

local function find_block(id)
    for _, block in ipairs(document.blocks) do
        if block.id == id then
            return block
        end
    end
    return nil
end

local function copy_value(value)
    if type(value) ~= "table" then
        return value
    end
    local result = {}
    for key, child in pairs(value) do
        result[key] = copy_value(child)
    end
    return result
end

local function blank_content(kind)
    if kind == "text" then
        return { kind = "text", value = "" }
    elseif kind == "code" then
        return {
            kind = "code",
            value = "def transform(inputs):\n    return table(columns=[], rows=[])"
        }
    elseif kind == "table" then
        return {
            kind = "table",
            value = { columns = { "column_1" }, rows = { { "" } } }
        }
    end
    error("unknown block kind: " .. tostring(kind))
end

local function add_block(kind)
    local offset = (#document.blocks % 8) * 28
    local id = document.next_id
    document.next_id = id + 1
    table.insert(document.blocks, {
        id = id,
        kind = kind,
        x = 60 + offset,
        y = 60 + offset,
        width = 340,
        height = 220,
        hidden = false,
        edit_mode = false,
        content = blank_content(kind),
        draft = nil
    })
end

local function update_one(message)
    local kind = message.type
    if kind == "add_block" then
        add_block(message.kind)
    elseif kind == "delete_block" then
        for index, block in ipairs(document.blocks) do
            if block.id == message.id then
                table.remove(document.blocks, index)
                return
            end
        end
    elseif kind == "set_draft" then
        local block = find_block(message.id)
        if block and block.edit_mode then
            block.draft = message.content
        end
    elseif kind == "move_block" then
        local block = find_block(message.id)
        if block then
            block.x = block.x + message.dx
            block.y = block.y + message.dy
        end
    elseif kind == "resize_block" then
        local block = find_block(message.id)
        if block then
            block.width = math.max(100, message.width)
            block.height = math.max(100, message.height)
        end
    elseif kind == "begin_edit" then
        local block = find_block(message.id)
        if block then
            block.draft = copy_value(block.content)
            block.edit_mode = true
        end
    elseif kind == "commit_edit" then
        local block = find_block(message.id)
        if block then
            if block.draft ~= nil then
                block.content = block.draft
            end
            block.draft = nil
            block.edit_mode = false
        end
    elseif kind == "discard_edit" then
        local block = find_block(message.id)
        if block then
            block.draft = nil
            block.edit_mode = false
        end
    elseif kind == "bring_to_front" then
        for index, block in ipairs(document.blocks) do
            if block.id == message.id then
                table.remove(document.blocks, index)
                table.insert(document.blocks, block)
                return
            end
        end
    elseif kind == "pan_by" then
        document.camera.offset_x = document.camera.offset_x + message.dx
        document.camera.offset_y = document.camera.offset_y + message.dy
    elseif kind == "zoom" then
        local camera = document.camera
        local world_x = (message.center_x - message.canvas_min_x - camera.offset_x) / camera.zoom
        local world_y = (message.center_y - message.canvas_min_y - camera.offset_y) / camera.zoom
        camera.zoom = math.max(0.1, math.min(10, camera.zoom * message.factor))
        camera.offset_x = message.center_x - message.canvas_min_x - world_x * camera.zoom
        camera.offset_y = message.center_y - message.canvas_min_y - world_y * camera.zoom
    elseif kind ~= "noop" then
        error("unknown canvas message: " .. tostring(kind))
    end
end

function apply_messages(messages)
    for _, message in ipairs(messages) do
        update_one(message)
    end
end

function snapshot()
    return document
end
"#;

/// Userdata wrapper for CAS.
impl UserData for Cas {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("write_object", |lua, this, obj: Table| {
            let kind: String = obj.get("kind")?;
            let payload = match kind.as_str() {
                "text" => {
                    let body: String = obj.get("body")?;
                    BlockPayload::Text { body }
                }
                "code" => {
                    let entry: String = obj.get("entry")?;
                    let source: String = obj.get("source")?;
                    BlockPayload::Code { entry, source }
                }
                "table" => {
                    return Err(LuaError::external("table kind not yet implemented"));
                }
                _ => return Err(LuaError::external(format!("unknown kind: {kind}"))),
            };

            let parent_sha256: Option<String> = obj.get("parent_sha256").unwrap_or(None);
            let parent_hash = parent_sha256.and_then(|s| s.parse().ok());

            let cas_obj = CasObject {
                schema_version: 1,
                uuid: uuid::Uuid::now_v7(),
                sha256: Sha256Hash::from_bytes(&[0u8; 32]), // placeholder, will be computed by write()
                parent_sha256: parent_hash,
                kind: match kind.as_str() {
                    "text" => BlockKind::Text,
                    "code" => BlockKind::Code,
                    "table" => BlockKind::Table,
                    _ => unreachable!(),
                },
                created_at: chrono::Utc::now().to_rfc3339(),
                payload,
            };

            let hash = this.write(cas_obj).map_err(LuaError::external)?;
            lua.create_string(hash.as_hex())
        });

        methods.add_method("read_object", |lua, this, hash: String| {
            let hash = hash.parse().map_err(LuaError::external)?;
            let obj = this.read(&hash).map_err(LuaError::external)?;
            let table = lua.create_table()?;
            table.set("schema_version", obj.schema_version)?;
            table.set("uuid", obj.uuid.to_string())?;
            table.set("sha256", obj.sha256.as_hex())?;
            table.set(
                "parent_sha256",
                obj.parent_sha256.map(|h| h.as_hex().to_string()),
            )?;
            table.set("kind", format!("{:?}", obj.kind).to_lowercase())?;
            table.set("created_at", obj.created_at)?;
            Ok(Value::Table(table))
        });

        methods.add_method("exists", |_, this, hash: String| {
            let hash = hash.parse().map_err(LuaError::external)?;
            Ok(this.exists(&hash))
        });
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

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Vec2;

    #[test]
    fn drag_message_moves_block_through_lua_snapshot() {
        let engine = LuaStateEngine::new().unwrap();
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
