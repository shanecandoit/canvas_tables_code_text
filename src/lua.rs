//! Embedded Lua (mlua) VM for the application state engine.
//!
//! The Lua VM owns the authoritative in-memory document state.
//! Rust provides typed host API (userdata/FFI) for CAS operations.

pub use mlua::Lua;

use mlua::{Error as LuaError, Result as LuaResult, Table, UserData, UserDataMethods, Value};

use crate::app::Model;
use crate::canonical::Sha256Hash;
use crate::cas::{BlockKind, BlockPayload, Cas, CasObject};
use crate::manifest::{BlockEntry, BlockRole, CanvasManifest};

/// Initialize the Lua VM and register the host API.
pub fn init_lua(_model: &Model) -> LuaResult<Lua> {
    let lua = Lua::new();

    // Register the CAS as a global userdata.
    let cas = Cas::new(".").map_err(LuaError::external)?;
    lua.globals().set("cas", lua.create_userdata(cas)?)?;

    // Register the manifest as a global userdata.
    let manifest = CanvasManifest::new("Untitled".to_string());
    lua.globals()
        .set("manifest", lua.create_userdata(manifest)?)?;

    // Load the Lua application script (embedded as string).
    lua.load(LUA_APP_SCRIPT).exec()?;

    Ok(lua)
}

/// The embedded Lua application script.
const LUA_APP_SCRIPT: &str = r#"
-- Canvas application state machine in Lua
-- This replaces the Rust-side view logic for interactive state

local cas = cas
local manifest = manifest

-- Viewport state
local viewport = { pan_x = 0, pan_y = 0, zoom = 1.0 }

-- Tool state
local tool = "select"  -- select, pan, create_box, create_arrow
local selection = {}
local drag_state = nil

-- Read/Edit mode per block
local edit_mode_blocks = {}

-- Command queue for batching
local command_queue = {}

-- Undo/redo stacks
local undo_stack = {}
local redo_stack = {}

-- Helper: queue a command
local function queue_command(cmd)
    table.insert(command_queue, cmd)
end

-- Helper: flush command queue
local function flush_commands()
    for _, cmd in ipairs(command_queue) do
        if cmd.type == "add_block" then
            manifest:add_block(cmd.entry)
        elseif cmd.type == "remove_block" then
            manifest:remove_block(cmd.uuid)
        elseif cmd.type == "move_block" then
            local b = manifest:get_block(cmd.uuid)
            if b then
                b.x = cmd.x
                b.y = cmd.y
            end
        elseif cmd.type == "resize_block" then
            local b = manifest:get_block(cmd.uuid)
            if b then
                b.width = cmd.width
                b.height = cmd.height
            end
        elseif cmd.type == "set_hidden" then
            local b = manifest:get_block(cmd.uuid)
            if b then
                b.hidden = cmd.hidden
            end
        elseif cmd.type == "set_text" then
            -- Write new CAS object for text block
            local obj = {
                kind = "text",
                body = cmd.text,
                parent_sha256 = cmd.parent_sha256
            }
            local hash = cas:write_object(obj)
            local b = manifest:get_block(cmd.uuid)
            if b then
                b.head_sha256 = hash
            end
        elseif cmd.type == "pan" then
            viewport.pan_x = viewport.pan_x + cmd.dx
            viewport.pan_y = viewport.pan_y + cmd.dy
        elseif cmd.type == "zoom" then
            viewport.zoom = viewport.zoom * cmd.factor
        end
    end
    command_queue = {}
end

-- Expose API to Rust
function get_viewport()
    return viewport
end

function get_tool()
    return tool
end

function set_tool(t)
    tool = t
end

function get_selection()
    return selection
end

function is_edit_mode(uuid)
    return edit_mode_blocks[uuid] == true
end

function set_edit_mode(uuid, editing)
    edit_mode_blocks[uuid] = editing
end

function queue_add_block(entry)
    queue_command({ type = "add_block", entry = entry })
end

function queue_remove_block(uuid)
    queue_command({ type = "remove_block", uuid = uuid })
end

function queue_move_block(uuid, x, y)
    queue_command({ type = "move_block", uuid = uuid, x = x, y = y })
end

function queue_resize_block(uuid, width, height)
    queue_command({ type = "resize_block", uuid = uuid, width = width, height = height })
end

function queue_set_hidden(uuid, hidden)
    queue_command({ type = "set_hidden", uuid = uuid, hidden = hidden })
end

function queue_set_text(uuid, text, parent_sha256)
    queue_command({ type = "set_text", uuid = uuid, text = text, parent_sha256 = parent_sha256 })
end

function queue_pan(dx, dy)
    queue_command({ type = "pan", dx = dx, dy = dy })
end

function queue_zoom(factor)
    queue_command({ type = "zoom", factor = factor })
end

function flush()
    flush_commands()
end

function save_canvas(path)
    manifest:save(path)
end

function load_canvas(path)
    manifest:load(path)
end

-- Initialize with some default blocks
function init_defaults()
    local blocks = {
        {
            uuid = "019b24e8-7c10-7a2b-8f31-4e920a11c004",
            kind = "text",
            role = "note",
            title = "Welcome",
            head_sha256 = "0000000000000000000000000000000000000000000000000000000000000000",
            x = 20, y = 40, width = 300, height = 200, hidden = false
        },
        {
            uuid = "019b24e8-8102-7d44-9c12-77a1b002e910",
            kind = "text",
            role = "note",
            title = "Drag me",
            head_sha256 = "0000000000000000000000000000000000000000000000000000000000000000",
            x = 300, y = 110, width = 300, height = 150, hidden = false
        },
        {
            uuid = "019b24e8-89a0-7119-b301-19f44d82a311",
            kind = "text",
            role = "note",
            title = "HAVE example",
            head_sha256 = "0000000000000000000000000000000000000000000000000000000000000000",
            x = 110, y = 290, width = 300, height = 150, hidden = false
        }
    }
    for _, b in ipairs(blocks) do
        manifest:add_block(b)
    end
end

init_defaults()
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
