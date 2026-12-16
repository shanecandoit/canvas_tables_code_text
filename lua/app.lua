-- The single mutable document model lives here. Rust sends a frame's
-- messages to apply_messages and reads a snapshot for egui rendering.
-- What the view shows (header labels, badges, menu choices, run status
-- text) is also worked out here, in refresh_view, so Rust only draws it.
--
-- Host services provided by Rust:
--   store:commit(uuid, content, parent_sha256) -> { sha256, content }
--       types and hashes the content, queues the immutable object for a
--       background write, and returns the canonical content to display.
--   host.new_uuid() -> string        time-ordered UUIDv7
--   host.binding_name(text) -> string  a safe Starlark identifier
local snippets = require("snippets")

local document

local DEFAULT_ROLES = { text = "note", code = "transform", table = "input" }
local DEFAULT_SIZES = {
    text = { width = 340, height = 220 },
    code = { width = 420, height = 280 },
    table = { width = 372, height = 220 },
}
local KIND_NAMES = { text = "Text", code = "Code", table = "Table" }
-- One dot-grid step: the gap between stacked blocks.
local GRID = 24
-- The gap between a Code block and the tables it writes.
local OUTPUT_GAP = 60
-- Steps for the UI scale controls and Ctrl+Plus / Ctrl+Minus.
local UI_SCALES = { 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0 }

-- Messages that leave the toolbar notice alone (frequent, low-level ones).
local QUIET_MESSAGES = {
    move_block = true, resize_block = true, bring_to_front = true,
    pan_by = true, zoom = true, set_draft = true, run_finished = true,
    scale_ui = true, noop = true,
}

-- What a Code block's footer says in each run state. Finished runs get a
-- summary instead (see run_finished).
local RUN_STATES = {
    idle = { label = "not run yet", tone = "muted" },
    running = { label = "running…", tone = "busy" },
    error = { label = "failed, see below", tone = "error" },
    stale = {
        label = "out of date, run again", tone = "warn",
        hint = "The code or one of its input tables changed since the last run.",
    },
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

local function plural(count, word)
    if count == 1 then
        return "1 " .. word
    end
    return count .. " " .. word .. "s"
end

local function set_run(code, status, fields)
    local run = { status = status }
    for key, value in pairs(RUN_STATES[status] or {}) do
        run[key] = value
    end
    for key, value in pairs(fields or {}) do
        run[key] = value
    end
    code.run = run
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

-- `fields` may set title, width, height and uuid. Without `content` the
-- caller fills in content and head_sha256 (a run's output already stored).
local function new_block(kind, role, x, y, content, fields)
    fields = fields or {}
    local size = DEFAULT_SIZES[kind] or error("unknown block kind: " .. tostring(kind))
    local id = document.next_id
    document.next_id = id + 1
    local block = {
        id = id, uuid = fields.uuid or host.new_uuid(), kind = kind, role = role,
        title = fields.title, x = x, y = y,
        width = fields.width or size.width, height = fields.height or size.height,
        hidden = false, edit_mode = false, draft = nil, head_sha256 = nil, run = nil,
    }
    if kind == "code" then
        set_run(block, "idle")
    end
    if content then
        -- Placing a block commits its first revision (parent_sha256 = nil).
        commit_content(block, content)
    end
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

    local y = GRID
    for _, block in ipairs(ordered_blocks) do
        block.x = GRID
        block.y = y
        y = y + block.height + GRID
    end
end

local function begin_edit(block)
    block.draft = copy_value(block.content)
    block.edit_mode = true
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

-- A finished or failed run no longer describes the current code and inputs.
local function mark_stale(code)
    local status = code.run and code.run.status
    if status == "ok" or status == "error" then
        set_run(code, "stale")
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

-- The name a table has inside a Code block: from its title (`Orders` is
-- `inputs.orders`), or `table_<id>` without one. Unique per Code block.
local function input_binding(code_id, source)
    local base = host.binding_name(source.title or ("table " .. source.id))
    local taken = {}
    for _, arrow in ipairs(document.arrows) do
        if arrow.to == code_id then
            taken[arrow.binding] = true
        end
    end
    local name, suffix = base, 2
    while taken[name] do
        name = base .. "_" .. suffix
        suffix = suffix + 1
    end
    return name
end

-- Connect a table to a Code block. Returns the arrow, or nil and why not.
local function connect_input(code, source)
    if reaches(code.id, source.id) then
        return nil, string.format(
            "Not connected: Table #%d is computed from Code #%d, so using it as an input would make a loop.",
            source.id, code.id)
    end
    return add_arrow(source.id, code.id, input_binding(code.id, source))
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
    local arrow, refusal = connect_input(code, source)
    if not arrow then
        document.notice = refusal
        return
    end
    mark_stale(code)
end

-- Runs -----------------------------------------------------------------

local function run_code(id)
    local code = find_block(id)
    if not code or code.kind ~= "code" or code.edit_mode then
        return
    end
    set_run(code, "running")
    table.insert(document.run_requests, code.id)
end

-- Where the next table a Code block writes goes: to its right, below the
-- tables it already writes.
local function next_output_position(code)
    local x, y = code.x + code.width + OUTPUT_GAP, code.y
    for _, arrow in ipairs(document.arrows) do
        if arrow.from == code.id then
            local output = find_block(arrow.to)
            if output then
                y = math.max(y, output.y + output.height + GRID)
            end
        end
    end
    return x, y
end

-- A plain table result takes the Code block's title, so a Code block that
-- reads it later gets a matching name; a named output takes its key.
local function output_title(code, binding)
    if binding == "result" then
        return code.title
    end
    return binding
end

-- The first result for a binding: a new derived table, already stored by
-- the worker under `output.uuid`.
local function place_output(code, output)
    local x, y = next_output_position(code)
    local block = new_block("table", "derived", x, y, nil,
        { uuid = output.uuid, title = output_title(code, output.binding) })
    add_arrow(code.id, block.id, output.binding)
    return block
end

local function format_elapsed(ms)
    if ms < 1 then
        return "under 1 ms"
    elseif ms < 1000 then
        return string.format("%d ms", math.floor(ms + 0.5))
    end
    return string.format("%.1f s", ms / 1000)
end

-- `6 rows × 4 cols`, or `large 3 rows · small 3 rows` for several outputs.
local function describe_outputs(outputs)
    if #outputs == 1 then
        local value = outputs[1].content.value
        return plural(#value.rows, "row") .. " × " .. plural(#value.columns, "col")
    end
    local parts = {}
    for _, output in ipairs(outputs) do
        table.insert(parts, output.binding .. " " .. plural(#output.content.value.rows, "row"))
    end
    return table.concat(parts, " · ")
end

local function run_finished(message)
    local code = find_block(message.id)
    local returned = {}
    for _, output in ipairs(message.outputs) do
        returned[output.binding] = true
        local target = find_block_by_uuid(output.uuid)
        if not target and code then
            target = place_output(code, output)
        end
        if target and target.head_sha256 ~= output.sha256 then
            target.head_sha256 = output.sha256
            target.content = output.content
            mark_downstream_stale(target)
        end
    end
    if not code then
        return
    end
    if message.error then
        set_run(code, "error", { message = message.error })
        return
    end

    local parts = { message.cache_hit and "✓ cached" or "✓ done", describe_outputs(message.outputs) }
    if not message.cache_hit then
        table.insert(parts, format_elapsed(message.elapsed_ms or 0))
    end
    local fields = { cache_hit = message.cache_hit, tone = "ok" }
    -- Tables this block wrote before but did not return this time keep
    -- their old rows; say so rather than deleting them.
    local missing = {}
    for _, arrow in ipairs(document.arrows) do
        if arrow.from == code.id and not returned[arrow.binding] then
            table.insert(missing, string.format("%s (Table #%d)", arrow.binding, arrow.to))
        end
    end
    if #missing > 0 then
        table.insert(parts, plural(#missing, "output") .. " not returned")
        fields.tone = "warn"
        fields.hint = "Not returned by this run, so they keep their old rows: "
            .. table.concat(missing, ", ") .. ". Return them again, or delete those tables."
    end
    fields.label = table.concat(parts, " · ")
    set_run(code, "ok", fields)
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

-- Snippets and UI scale ------------------------------------------------

-- What a starter program needs to know: the connected tables, in the
-- order they were connected.
local function snippet_context(code)
    local inputs = {}
    for _, arrow in ipairs(document.arrows) do
        if arrow.to == code.id then
            local source = find_block(arrow.from)
            if source and source.kind == "table" then
                table.insert(inputs, {
                    binding = arrow.binding,
                    columns = source.content.value.columns,
                    rows = source.content.value.rows,
                })
            end
        end
    end
    return { inputs = inputs }
end

-- Replace the draft with a starter. The committed code is untouched, so
-- Esc brings it back.
local function insert_snippet(code_id, snippet_id)
    local code = find_block(code_id)
    if not code or code.kind ~= "code" then
        return
    end
    local source, problem = snippets.build(snippet_id, snippet_context(code))
    if not source then
        document.notice = problem
        return
    end
    if not code.edit_mode then
        begin_edit(code)
    end
    code.draft = { kind = "code", value = source }
    document.notice = "Starter inserted. Ctrl+Shift+Enter commits and runs it; Esc brings back the committed code."
end

local function scale_ui(step)
    if step == 0 then
        document.ui_scale = 1.0
        return
    end
    local nearest, distance = 1, math.huge
    for index, scale in ipairs(UI_SCALES) do
        if math.abs(scale - document.ui_scale) < distance then
            nearest, distance = index, math.abs(scale - document.ui_scale)
        end
    end
    local index = math.max(1, math.min(#UI_SCALES, nearest + step))
    document.ui_scale = UI_SCALES[index]
end

-- View: what Rust draws ------------------------------------------------

-- `Code #4 · Line totals · transform · 3f9a2c1b`
local function block_label(block)
    local parts = { KIND_NAMES[block.kind] .. " #" .. block.id }
    if block.title and block.title ~= "" then
        table.insert(parts, block.title)
    end
    if block.edit_mode then
        table.insert(parts, "editing")
    else
        table.insert(parts, block.role)
        if block.head_sha256 then
            table.insert(parts, block.head_sha256:sub(1, 8))
        end
    end
    return table.concat(parts, " · ")
end

local function table_name(block)
    if block.title and block.title ~= "" then
        return string.format("Table #%d %s", block.id, block.title)
    end
    return "Table #" .. block.id
end

-- The Inputs menu: every table, ticked when connected, and greyed out
-- when it is computed from this block (connecting it would make a loop).
local function input_choices(code, tables)
    local choices = {}
    for _, source in ipairs(tables) do
        local choice = { table_id = source.id, checked = false, enabled = true }
        local binding
        for _, arrow in ipairs(document.arrows) do
            if arrow.from == source.id and arrow.to == code.id then
                binding = arrow.binding
            end
        end
        if binding then
            choice.checked = true
            choice.label = table_name(source) .. "  →  inputs." .. binding
        elseif reaches(code.id, source.id) then
            choice.enabled = false
            choice.label = table_name(source) .. " (computed from this block)"
        else
            choice.label = table_name(source) .. " (" .. source.role .. ")"
        end
        table.insert(choices, choice)
    end
    return choices
end

-- One line per input above the code, so its names are in view while
-- writing: `inputs.orders · 6 rows · order_id, customer, sku, qty`.
local function input_strip(code)
    local lines = {}
    for _, arrow in ipairs(document.arrows) do
        if arrow.to == code.id then
            local source = find_block(arrow.from)
            if source and source.kind == "table" then
                local value = source.content.value
                local columns = "no columns yet"
                if #value.columns > 0 then
                    columns = table.concat(value.columns, ", ")
                end
                table.insert(lines, string.format("inputs.%s · %s · %s",
                    arrow.binding, plural(#value.rows, "row"), columns))
            end
        end
    end
    return lines
end

-- Have/Want check. Equal hashes mean exactly the same rows, columns and
-- types, so a derived table that hashes like a want table is VERIFIED.
local function refresh_badges(tables)
    local wants_by_hash = {}
    for _, block in ipairs(tables) do
        block.badge = nil
        if block.role == "want" and block.head_sha256 then
            local wants = wants_by_hash[block.head_sha256] or {}
            table.insert(wants, block)
            wants_by_hash[block.head_sha256] = wants
        end
    end
    local matched_by = {}
    for _, block in ipairs(tables) do
        local wants = block.role == "derived" and block.head_sha256 and wants_by_hash[block.head_sha256]
        if wants then
            local names = {}
            for _, want in ipairs(wants) do
                table.insert(names, "#" .. want.id)
                matched_by[want.id] = matched_by[want.id] or {}
                table.insert(matched_by[want.id], "#" .. block.id)
            end
            block.badge = {
                text = "✓ VERIFIED", tone = "ok",
                hint = "Same rows, columns and types as want table " .. table.concat(names, ", ") .. ".",
            }
        end
    end
    for _, block in ipairs(tables) do
        if block.role == "want" then
            if matched_by[block.id] then
                block.badge = {
                    text = "✓ VERIFIED", tone = "ok",
                    hint = "Derived table " .. table.concat(matched_by[block.id], ", ") .. " matches this exactly.",
                }
            else
                block.badge = {
                    text = "no match yet", tone = "warn",
                    hint = "No derived table has exactly these rows, columns and types yet.",
                }
            end
        end
    end
end

local function refresh_view()
    local tables = {}
    for _, block in ipairs(document.blocks) do
        if block.kind == "table" then
            table.insert(tables, block)
        end
    end
    table.sort(tables, function(left, right)
        return left.id < right.id
    end)
    refresh_badges(tables)
    for _, block in ipairs(document.blocks) do
        block.label = block_label(block)
        if block.kind == "code" then
            block.input_choices = input_choices(block, tables)
            block.input_strip = input_strip(block)
        end
    end
    document.ui_scale_label = string.format("%d%%", math.floor(document.ui_scale * 100 + 0.5))
end

-- Example canvas -------------------------------------------------------

local function example_content(item)
    if item.kind == "text" then
        return { kind = "text", value = item.text }
    elseif item.kind == "code" then
        return { kind = "code", value = item.source }
    end
    return { kind = "table", value = { columns = item.columns, rows = item.rows } }
end

-- Build lua/example.lua: commit each block, connect its inputs and queue
-- its first run.
local function build_example()
    local by_key = {}
    for _, item in ipairs(require("example").blocks) do
        local block = new_block(item.kind, item.role or DEFAULT_ROLES[item.kind], item.x, item.y,
            example_content(item), { title = item.title, width = item.width, height = item.height })
        by_key[item.key] = block
        for _, key in ipairs(item.inputs or {}) do
            local source = by_key[key] or error("example input '" .. key .. "' must come before '" .. item.key .. "'")
            assert(connect_input(block, source))
        end
        if item.run then
            run_code(block.id)
        end
    end
end

-- Reducer --------------------------------------------------------------

function initialize(options)
    options = options or {}
    document = {
        next_id = 1,
        next_arrow_id = 1,
        camera = { zoom = 1, offset_x = 20, offset_y = 20 },
        blocks = {},
        arrows = {},
        run_requests = {},
        notice = nil,
        snippets = snippets.menu(),
        ui_scale = 1.0,
    }
    if options.example then
        build_example()
    end
    refresh_view()
end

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
            begin_edit(block)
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
    elseif kind == "insert_snippet" then
        insert_snippet(message.id, message.snippet)
    elseif kind == "run_finished" then
        run_finished(message)
    elseif kind == "scale_ui" then
        scale_ui(message.step)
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
    local ok, problem = pcall(function()
        for _, message in ipairs(messages) do
            update_one(message)
        end
    end)
    -- Keep the view in step with whatever was applied, even after an error.
    refresh_view()
    if not ok then
        error(problem, 0)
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
