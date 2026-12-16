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

local function align_blocks()
    local ordered_blocks = {}
    for _, block in ipairs(document.blocks) do
        table.insert(ordered_blocks, block)
    end
    table.sort(ordered_blocks, function(left, right)
        return left.id < right.id
    end)

    local x = 24
    local y = 24
    local gap = 24
    for _, block in ipairs(ordered_blocks) do
        block.x = x
        block.y = y
        y = y + block.height + gap
    end
end

local function update_one(message)
    local kind = message.type
    if kind == "add_block" then
        add_block(message.kind)
    elseif kind == "align_blocks" then
        align_blocks()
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
