-- The single mutable document model lives here. Rust sends a frame's
-- messages to apply_messages and reads a snapshot for egui rendering.
--
-- Host services provided by Rust:
--   store:commit(uuid, content, parent_sha256) -> { sha256, content }
--       types and hashes the content, queues the immutable object for a
--       background write, and returns the canonical content to display.
--   host.new_uuid() -> string        time-ordered UUIDv7
--   host.binding_name(text) -> string  a safe Starlark identifier
local document

local DEFAULT_ROLES = { text = "note", code = "transform", table = "input" }

-- Messages that leave the toolbar notice alone (frequent, low-level ones).
local QUIET_MESSAGES = {
    move_block = true, resize_block = true, bring_to_front = true,
    pan_by = true, zoom = true, set_draft = true, run_finished = true, noop = true,
}

local function find_block(id)
    for _, block in ipairs(document.blocks) do
        if block.id == id then
            return block
        end
    end
    return nil
end

local function find_block_by_uuid(uuid)
    for _, block in ipairs(document.blocks) do
        if block.uuid == uuid then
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

-- Persist content as the block's next revision. Raises on failure before
-- touching the block, so a failed commit leaves the draft in place.
local function commit_content(block, content)
    local committed = store:commit(block.uuid, content, block.head_sha256)
    local changed = committed.sha256 ~= block.head_sha256
    block.head_sha256 = committed.sha256
    block.content = committed.content
    return changed
end

local function new_block(kind, role, x, y, content)
    local id = document.next_id
    document.next_id = id + 1
    local block = {
        id = id, uuid = host.new_uuid(), kind = kind, role = role,
        x = x, y = y, width = 340, height = 220,
        hidden = false, edit_mode = false, draft = nil, head_sha256 = nil, run = nil,
    }
    -- Placing a block commits its first revision (parent_sha256 = nil).
    commit_content(block, content)
    table.insert(document.blocks, block)
    return block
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

function initialize()
    document = {
        next_id = 1,
        next_arrow_id = 1,
        camera = { zoom = 1, offset_x = 20, offset_y = 20 },
        blocks = {},
        arrows = {},
        run_requests = {},
        notice = nil,
    }
    local welcome = new_block("text", "note", 20, 40, { kind = "text", value = [=[Welcome!

- Add Text, Code, or Table blocks from the toolbar.
- Drag a title bar to move a block anywhere on the canvas.
- Drag the blue origin handle to move the canvas.
- Middle-drag, Space+drag, or scroll to pan.
- Use the pencil button to edit; Ctrl+Enter commits and Esc discards.
- In a Code block, pick tables under Inputs, then press Run.
  The result appears in a new derived table to the right.]=] })
    welcome.height = 260
    new_block("text", "note", 300, 110,
        { kind = "text", value = "Drag me around.\n\nThis is a plain text block." })
    new_block("table", "input", 110, 290, {
        kind = "table",
        value = {
            columns = { "sku", "qty", "price" },
            rows = {
                { "A-100", "4", "12.50" },
                { "B-205", "2", "30.00" }
            }
        }
    })
end

local function add_block(kind)
    local offset = (#document.blocks % 8) * 28
    new_block(kind, DEFAULT_ROLES[kind], 60 + offset, 60 + offset, blank_content(kind))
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

-- Dataflow wiring ------------------------------------------------------

local function add_arrow(from_id, to_id, binding)
    local arrow = { id = document.next_arrow_id, from = from_id, to = to_id, binding = binding }
    document.next_arrow_id = document.next_arrow_id + 1
    table.insert(document.arrows, arrow)
    return arrow
end

-- Depth-first search: can `goal` be reached from `start` along arrows?
-- Iterative, with a visited set, so it stays linear on any graph.
local function reaches(start, goal)
    local stack, seen = { start }, { [start] = true }
    while #stack > 0 do
        local current = table.remove(stack)
        if current == goal then
            return true
        end
        for _, arrow in ipairs(document.arrows) do
            if arrow.from == current and not seen[arrow.to] then
                seen[arrow.to] = true
                table.insert(stack, arrow.to)
            end
        end
    end
    return false
end

local function mark_stale(code)
    if code.run ~= nil and code.run.status ~= "running" then
        code.run = { status = "stale" }
    end
end

-- A new revision of `block` makes results computed from it out of date.
local function mark_downstream_stale(block)
    if block.kind == "code" then
        mark_stale(block)
    end
    for _, arrow in ipairs(document.arrows) do
        if arrow.from == block.id then
            local target = find_block(arrow.to)
            if target and target.kind == "code" then
                mark_stale(target)
            end
        end
    end
end

local function toggle_input(code_id, table_id)
    local code, source = find_block(code_id), find_block(table_id)
    if not code or not source or code.kind ~= "code" or source.kind ~= "table" then
        return
    end
    for index, arrow in ipairs(document.arrows) do
        if arrow.from == table_id and arrow.to == code_id then
            table.remove(document.arrows, index)
            mark_stale(code)
            return
        end
    end
    if reaches(code_id, table_id) then
        document.notice = string.format(
            "Not connected: Table #%d is computed from Code #%d, so using it as an input would make a loop.",
            table_id, code_id)
        return
    end
    add_arrow(table_id, code_id, host.binding_name("table " .. table_id))
    mark_stale(code)
end

-- Give a Code block somewhere to put its result the first time it runs.
local function ensure_output(code)
    for _, arrow in ipairs(document.arrows) do
        if arrow.from == code.id then
            return
        end
    end
    local output = new_block("table", "derived", code.x + code.width + 60, code.y,
        { kind = "table", value = { columns = {}, rows = {} } })
    add_arrow(code.id, output.id, "result")
end

local function run_code(id)
    local code = find_block(id)
    if not code or code.kind ~= "code" or code.edit_mode then
        return
    end
    ensure_output(code)
    code.run = { status = "running" }
    table.insert(document.run_requests, code.id)
end

local function run_finished(message)
    local code = find_block(message.id)
    for _, output in ipairs(message.outputs) do
        local target = find_block_by_uuid(output.uuid)
        if target and target.head_sha256 ~= output.sha256 then
            target.head_sha256 = output.sha256
            target.content = output.content
            mark_downstream_stale(target)
        end
    end
    if code then
        if message.error then
            code.run = { status = "error", message = message.error }
        else
            code.run = { status = "ok", cache_hit = message.cache_hit }
        end
    end
end

local function delete_block(id)
    for index, block in ipairs(document.blocks) do
        if block.id == id then
            table.remove(document.blocks, index)
            break
        end
    end
    for index = #document.arrows, 1, -1 do
        local arrow = document.arrows[index]
        if arrow.from == id or arrow.to == id then
            local downstream = find_block(arrow.to)
            if downstream and downstream.kind == "code" then
                mark_stale(downstream)
            end
            table.remove(document.arrows, index)
        end
    end
    for index = #document.run_requests, 1, -1 do
        if document.run_requests[index] == id then
            table.remove(document.run_requests, index)
        end
    end
end

-- Reducer --------------------------------------------------------------

local function update_one(message)
    local kind = message.type
    if not QUIET_MESSAGES[kind] then
        document.notice = nil
    end
    if kind == "add_block" then
        add_block(message.kind)
    elseif kind == "align_blocks" then
        align_blocks()
    elseif kind == "delete_block" then
        delete_block(message.id)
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
        if block and block.edit_mode then
            if block.draft ~= nil then
                local ok, result = pcall(commit_content, block, block.draft)
                if not ok then
                    document.notice = "Not committed: " .. tostring(result)
                    return
                end
                if result then
                    mark_downstream_stale(block)
                end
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
    elseif kind == "run_code" then
        run_code(message.id)
    elseif kind == "toggle_input" then
        toggle_input(message.code_id, message.table_id)
    elseif kind == "run_finished" then
        run_finished(message)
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

-- Hand queued runs to Rust: hashes only, so the worker reads the committed
-- objects and never sees uncommitted drafts.
function take_run_requests()
    local jobs = {}
    for _, id in ipairs(document.run_requests) do
        local code = find_block(id)
        if code then
            local job = { code_id = id, code_sha256 = code.head_sha256, inputs = {}, targets = {} }
            for _, arrow in ipairs(document.arrows) do
                if arrow.to == id then
                    local source = find_block(arrow.from)
                    if source then
                        table.insert(job.inputs,
                            { binding = arrow.binding, head_sha256 = source.head_sha256 })
                    end
                elseif arrow.from == id then
                    local target = find_block(arrow.to)
                    if target then
                        table.insert(job.targets, {
                            binding = arrow.binding, uuid = target.uuid,
                            head_sha256 = target.head_sha256,
                        })
                    end
                end
            end
            table.insert(jobs, job)
        end
    end
    document.run_requests = {}
    return jobs
end

function snapshot()
    return document
end
