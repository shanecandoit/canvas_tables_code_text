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
-- What a table's role means, offered by the header's role picker. `derived`
-- is deliberately absent: only runs set it.
local ROLE_CHOICES = {
    { role = "have", hint = "Starting data you transform." },
    { role = "want", hint = "The result you expect. A run passes when its result matches this table exactly." },
    { role = "input", hint = "A table that code reads." },
    { role = "note", hint = "An annotation, not data." },
}
local KIND_NAMES = { text = "Text", code = "Code", table = "Table" }
-- Steps for the UI scale controls and Ctrl+Plus / Ctrl+Minus.
local UI_SCALES = { 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0 }
-- Window size bounds for the remembered size between sessions. The minimum
-- matches what the host window allows; the default opens on a laptop screen.
local WINDOW_MIN = { width = 400, height = 300 }
local WINDOW_DEFAULT = { width = 1280, height = 800 }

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

local make_blocks = require("blocks")
local make_dataflow = require("dataflow")
local find_block, commit_content, new_block, add_block, align_blocks, begin_edit
local reaches, connect_input, mark_downstream_stale, toggle_input, run_code, run_finished, delete_block, undo_delete, take_runs
local examples
local bridge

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

-- Keep a remembered UI scale on one of the offered preset steps: a hand-edited
-- value like 1.3 becomes the closest preset, and nonsense falls back to 100%.
local function nearest_ui_scale(value)
    if type(value) ~= "number" or value ~= value or value == math.huge or value == -math.huge then
        return 1.0
    end
    local nearest, distance = 1.0, math.huge
    for _, scale in ipairs(UI_SCALES) do
        if math.abs(scale - value) < distance then
            nearest, distance = scale, math.abs(scale - value)
        end
    end
    return nearest
end

-- A remembered window dimension, or `nil` when it is missing or nonsense.
-- Values outside the bounds clamp instead of being thrown away.
local function restore_window_size(saved)
    local width = saved and saved.width
    local height = saved and saved.height
    if type(width) ~= "number" or width ~= width or type(height) ~= "number" or height ~= height then
        return nil
    end
    return {
        width = math.max(WINDOW_MIN.width, math.floor(width + 0.5)),
        height = math.max(WINDOW_MIN.height, math.floor(height + 0.5)),
    }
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

-- Technical header: `Code #4 · Line totals · transform · 3f9a2c1b`.
-- Simple header (the default): the title, or the kind when untitled.
-- `detail` is always the technical form, for the hover tooltip.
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
    local detail = table.concat(parts, " · ")
    if document.technical then
        return detail, detail
    end
    local simple = block.title and block.title ~= "" and block.title or KIND_NAMES[block.kind]
    if block.edit_mode then
        simple = simple .. " · editing"
    end
    return simple, detail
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
-- Why a want and an actual table differ, in one short line. The structured
-- diff comes from Rust; Lua words it: `✗ 2 of 3 rows differ · missing
-- column total`. A `✓` line means they match, which hash comparison would
-- have caught first.
local function format_diff(diff, want)
    if diff.equal then
        return "matches"
    end
    local parts = {}
    if diff.expected_rows ~= diff.actual_rows then
        table.insert(parts, string.format("expected %s, got %s",
            plural(diff.expected_rows, "row"), plural(diff.actual_rows, "row")))
    elseif diff.differing_rows > 0 then
        table.insert(parts, string.format("%d of %d rows differ",
            diff.differing_rows, diff.expected_rows))
    end
    if #diff.missing_columns > 0 then
        table.insert(parts, (#diff.missing_columns == 1 and "missing column " or "missing columns ")
            .. table.concat(diff.missing_columns, ", "))
    end
    if #diff.extra_columns > 0 then
        table.insert(parts, (#diff.extra_columns == 1 and "extra column " or "extra columns ")
            .. table.concat(diff.extra_columns, ", "))
    end
    for _, mismatch in ipairs(diff.type_mismatches) do
        table.insert(parts, string.format("`%s` is %s in want, %s in result",
            mismatch.column, mismatch.expected, mismatch.actual))
    end
    if #parts == 0 and diff.column_order_mismatch then
        table.insert(parts, "column order differs")
    end
    if #parts == 0 and #diff.cell_differences > 0 then
        local columns = want and want.content and want.content.value
            and #want.content.value.columns or 0
        local total = diff.expected_rows * columns
        if total > 0 then
            table.insert(parts, string.format("%d of %d cells differ",
                #diff.cell_differences, total))
        else
            table.insert(parts, plural(#diff.cell_differences, "cell") .. " differ")
        end
    end
    if #parts == 0 then
        return "✗ differs (numbers, text and order must match exactly)"
    end
    return "✗ " .. table.concat(parts, " · ")
end

-- The badge is one header line; the hover hint keeps the full wording.
local function short_diff(text, limit)
    if #text > limit then
        return text:sub(1, limit - 1):gsub("%s+$", "") .. "…"
    end
    return text
end

-- The derived table a want is currently furthest from matching, if any:
-- pick the closest one (fewest differences) so the summary explains the
-- gap the analyst is actually looking at. Hash equality stays the judge of
-- `✓ VERIFIED`; this only words a mismatch.
local function closest_diff(want, derived)
    local best, best_count
    for _, block in ipairs(derived) do
        if block.head_sha256 and block.content and block.content.kind == "table" then
            local diff = host.diff_tables(want.content.value, block.content.value)
            if diff.difference_count < (best_count or math.huge) then
                best, best_count = { block = block, diff = diff }, diff.difference_count
            end
        end
    end
    return best
end

local function refresh_badges(tables)
    -- Old outputs remain on the canvas after a failure or edit. Only a
    -- current producer and current derived inputs can verify a Want.
    local checked, visiting = {}, {}
    local function current_output(block)
        if checked[block.id] ~= nil then return checked[block.id] end
        if visiting[block.id] then return false end
        visiting[block.id] = true
        local current = false
        for _, arrow in ipairs(document.arrows) do
            if arrow.to == block.id then
                local producer = find_block(arrow.from)
                if producer and producer.kind == "code" and producer.run and producer.run.status == "ok"
                    and producer.run.returned and producer.run.returned[arrow.binding] then
                    current = true
                    for _, input in ipairs(document.arrows) do
                        if input.to == producer.id then
                            local source = find_block(input.from)
                            if source and source.role == "derived" and not current_output(source) then
                                current = false
                                break
                            end
                        end
                    end
                    break
                end
            end
        end
        visiting[block.id] = nil
        checked[block.id] = current
        return current
    end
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
        local wants = block.role == "derived" and block.head_sha256 and current_output(block)
            and wants_by_hash[block.head_sha256]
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
    local derived = {}
    for _, block in ipairs(tables) do
        if block.role == "derived" and block.head_sha256 and current_output(block) and block.content
            and block.content.kind == "table" then
            table.insert(derived, block)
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
                local closest = block.head_sha256 and closest_diff(block, derived)
                if closest and not closest.diff.equal then
                    local full = format_diff(closest.diff, block)
                    block.badge = {
                        text = short_diff(full, 44),
                        tone = "warn",
                        hint = string.format(
                            "Compared with derived Table #%d%s: %s",
                            closest.block.id,
                            closest.block.title and (" (" .. closest.block.title .. ")") or "",
                            full),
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
    if examples then
        examples.refresh()
    end
    if bridge then
        bridge.refresh()
    end
    for _, block in ipairs(document.blocks) do
        block.label, block.detail = block_label(block)
        if block.kind == "code" then
            block.input_choices = input_choices(block, tables)
            block.input_strip = input_strip(block)
            block.inputs_hint = #block.input_strip == 0
                and "No tables connected. Use Inputs to connect one; inputs are optional."
                or "Choose which tables this code can read."
            local running = block.run and block.run.status == "running"
            block.run_enabled = not block.edit_mode and not running
            if block.edit_mode then
                block.run_hint = "Commit first: Ctrl+Enter, or Ctrl+Shift+Enter to commit and run"
            elseif running then
                block.run_hint = "Already running"
            else
                block.run_hint = "Run the committed code on a background worker"
            end
        elseif block.kind == "table" then
            block.empty_hint = block.role == "derived"
                and "Empty. Run the Code block that writes here." or "Empty table."
            local choices = {}
            for _, choice in ipairs(ROLE_CHOICES) do
                table.insert(choices, {
                    role = choice.role,
                    label = choice.role == block.role and (choice.role .. " ✓") or choice.role,
                    hint = choice.hint,
                    checked = choice.role == block.role,
                })
            end
            block.role_choices = choices
        end
    end
    document.ui_scale_label = string.format("%d%%", math.floor(document.ui_scale * 100 + 0.5))
    document.can_undo_delete = #document.deleted_history > 0
    -- Longest dependency path gives inputs, transforms and outputs a stable
    -- reading order. The projection never changes saved spatial positions.
    local by_id, incoming, ranks, visible = {}, {}, {}, {}
    for _, block in ipairs(document.blocks) do
        if not block.hidden then
            by_id[block.id], incoming[block.id], ranks[block.id] = block, 0, 0
            table.insert(visible, block)
        end
    end
    for _, arrow in ipairs(document.arrows) do
        if by_id[arrow.from] and by_id[arrow.to] and by_id[arrow.from].kind ~= "text" then
            incoming[arrow.to] = incoming[arrow.to] + 1
        end
    end
    local queue = {}
    for _, block in ipairs(visible) do
        if incoming[block.id] == 0 then table.insert(queue, block.id) end
    end
    local index = 1
    while index <= #queue do
        local id = queue[index]
        index = index + 1
        for _, arrow in ipairs(document.arrows) do
            if arrow.from == id and by_id[arrow.to] and by_id[id].kind ~= "text" then
                ranks[arrow.to] = math.max(ranks[arrow.to], ranks[id] + 1)
                incoming[arrow.to] = incoming[arrow.to] - 1
                if incoming[arrow.to] == 0 then table.insert(queue, arrow.to) end
            end
        end
    end
    local max_rank = 0
    for _, block in ipairs(visible) do
        if block.role ~= "want" and block.role ~= "derived" then
            max_rank = math.max(max_rank, ranks[block.id])
        end
    end
    for _, block in ipairs(visible) do
        if block.role == "want" or block.role == "derived" then
            local has_output = false
            for _, arrow in ipairs(document.arrows) do
                if arrow.from == block.id and by_id[arrow.to] then has_output = true; break end
            end
            if not has_output then ranks[block.id] = math.max(ranks[block.id], max_rank + 1) end
        end
    end
    table.sort(visible, function(a, b)
        if ranks[a.id] ~= ranks[b.id] then return ranks[a.id] < ranks[b.id] end
        local function priority(block)
            if block.kind == "table" and (block.role == "input" or block.role == "have") then return 0 end
            if block.kind == "text" then return 1 end
            return 2
        end
        if priority(a) ~= priority(b) then return priority(a) < priority(b) end
        return a.id < b.id
    end)
    document.flow_order = {}
    for _, block in ipairs(visible) do table.insert(document.flow_order, block.id) end
    if bridge then
        bridge.order()
    end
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
    -- A bridge in the sample: wrap its Have and Want tables in an Example
    -- frame and add the bridge with one empty step, paired with the want.
    local spec = require("example").bridge
    if spec and bridge then
        local members = {}
        for _, key in ipairs(spec.members or {}) do
            local block = by_key[key]
            if block then table.insert(members, block.id) end
        end
        local example = examples.create_from_members(spec.title, members)
        if example then
            local created = bridge.create(example.id)
            if created then
                created.title = spec.title or created.title
                if spec.want and by_key[spec.want] then
                    created.want = by_key[spec.want].id
                end
                document.flow_mode = false
                document.notice = nil
            end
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
        window = { width = WINDOW_DEFAULT.width, height = WINDOW_DEFAULT.height },
        flow_mode = false,
        technical = false,
        deleted_history = {},
        examples = {},
        next_example_id = 1,
        bridges = {},
        next_bridge_id = 1,
        active_bridge = nil,
        selection = {},
        role_question = nil,
    }
    local blocks = make_blocks(document, set_run)
    find_block, commit_content, new_block = blocks.find_block, blocks.commit_content, blocks.new_block
    add_block, align_blocks, begin_edit = blocks.add_block, blocks.align_blocks, blocks.begin_edit
    local flow = make_dataflow(document, blocks, set_run, plural)
    reaches, connect_input, mark_downstream_stale = flow.reaches, flow.connect_input, flow.mark_downstream_stale
    toggle_input, run_code, run_finished = flow.toggle_input, flow.run_code, flow.run_finished
    delete_block, undo_delete, take_runs = flow.delete_block, flow.undo_delete, flow.take_run_requests
    examples = require("examples")(document, blocks)
    bridge = require("bridge")(document, blocks, examples,
        { mark_downstream_stale = mark_downstream_stale, run_code = run_code }, snippets)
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
    elseif kind == "import_table" then
        new_block("table", "input", message.x, message.y, message.content, { title = message.title })
    elseif kind == "align_blocks" then
        align_blocks()
    elseif kind == "new_example" then
        examples.create_new()
    elseif kind == "make_example" then
        examples.make_from_ids(message.member_ids, message.ask_roles)
    elseif kind == "delete_example" then
        examples.remove(message.example_id)
    elseif kind == "move_example" then
        examples.move(message.example_id, message.dx, message.dy)
    elseif kind == "select_block" then
        local id = message.id
        local selected = document.selection
        local at
        for index, current in ipairs(selected) do
            if current == id then at = index break end
        end
        if message.toggle then
            if at then table.remove(selected, at) else table.insert(selected, id) end
        elseif at then
            table.remove(selected, at)
        else
            document.selection = { id }
        end
    elseif kind == "new_bridge" then
        bridge.create(message.example_id)
    elseif kind == "add_bridge_step" then
        bridge.add_step(message.bridge_id, message.after_step)
    elseif kind == "remove_bridge_step" then
        bridge.remove_step(message.bridge_id, message.step_id)
    elseif kind == "move_bridge_step" then
        bridge.move_step(message.bridge_id, message.step_id, message.to_index)
    elseif kind == "bridge_suggestion" then
        bridge.apply_suggestion(message.bridge_id, message.suggestion_id)
    elseif kind == "bridge_form" then
        bridge.insert_form(message.bridge_id, message.after_step, message.kind, message.fields)
    elseif kind == "set_bridge_auto_run" then
        bridge.toggle_auto_run(message.bridge_id, message.enabled)
    elseif kind == "set_bridge_diff" then
        bridge.set_diff(message.bridge_id, message.action)
    elseif kind == "set_flow_mode" then
        document.flow_mode = message.enabled
    elseif kind == "set_technical" then
        document.technical = message.enabled
    elseif kind == "set_role" then
        local block = find_block(message.id)
        local allowed = false
        for _, choice in ipairs(ROLE_CHOICES) do
            if choice.role == message.role then allowed = true end
        end
        if not block then
            document.notice = "No such block."
        elseif block.kind ~= "table" then
            document.notice = "Only tables have a have/want role; code is a transform and text is a note."
        elseif not allowed then
            document.notice = "Unknown role '" .. tostring(message.role) .. "'. Runs set derived; pick have, want, input or note."
        elseif block.role ~= message.role then
            block.role = message.role
            document.notice = "Role set to " .. message.role .. "."
        end
    elseif kind == "fit_all" then
        local min_x, min_y, max_x, max_y
        for _, block in ipairs(document.blocks) do
            if not block.hidden then
                min_x = math.min(min_x or block.x, block.x)
                min_y = math.min(min_y or block.y, block.y)
                max_x = math.max(max_x or (block.x + block.width), block.x + block.width)
                max_y = math.max(max_y or (block.y + block.height), block.y + block.height)
            end
        end
        if min_x then
            local width, height = math.max(1, message.width), math.max(1, message.height)
            local zoom = math.max(0.000001, math.min(1, (width - 48) / math.max(1, max_x - min_x),
                (height - 48) / math.max(1, max_y - min_y)))
            document.camera.zoom = zoom
            document.camera.offset_x = (width - (max_x - min_x) * zoom) / 2 - min_x * zoom
            document.camera.offset_y = (height - (max_y - min_y) * zoom) / 2 - min_y * zoom
        end
    elseif kind == "actual_size" then
        local camera = document.camera
        local center_x, center_y = message.width / 2, message.height / 2
        camera.offset_x = center_x - (center_x - camera.offset_x) / camera.zoom
        camera.offset_y = center_y - (center_y - camera.offset_y) / camera.zoom
        document.camera.zoom = 1
    elseif kind == "focus_block" then
        local block = find_block(message.id)
        if block then
            document.camera.zoom = 1
            document.camera.offset_x = message.width / 2 - block.x - block.width / 2
            document.camera.offset_y = message.height / 2 - block.y - block.height / 2
        end
    elseif kind == "new_canvas" or kind == "load_example" then
        initialize({ example = kind == "load_example" })
    elseif kind == "delete_block" then
        delete_block(message.id)
    elseif kind == "undo_delete" then
        undo_delete()
    elseif kind == "set_draft" then
        local block = find_block(message.id)
        if block and block.edit_mode then
            block.draft = message.content
        end
    elseif kind == "add_table_row" or kind == "add_table_column"
        or kind == "set_table_cell" or kind == "rename_table_column" then
        local block = find_block(message.id)
        local draft = block and block.edit_mode and block.draft
        if draft and draft.kind == "table" then
            local table_data = draft.value
            if kind == "add_table_row" then
                local row = {}
                for index = 1, #table_data.columns do row[index] = "" end
                table.insert(table_data.rows, row)
            elseif kind == "add_table_column" then
                table.insert(table_data.columns, "column_" .. (#table_data.columns + 1))
                for _, row in ipairs(table_data.rows) do
                    while #row < #table_data.columns do table.insert(row, "") end
                end
            elseif kind == "set_table_cell" then
                local row = table_data.rows[message.row]
                if row and table_data.columns[message.column] then
                    while #row < message.column do table.insert(row, "") end
                    row[message.column] = message.value
                end
            elseif table_data.columns[message.column] then
                table_data.columns[message.column] = message.value
            end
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
            if block.kind == "code" and bridge then
                bridge.run_after(block.id)
            end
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

function take_run_requests()
    return take_runs()
end

-- The window size the host should restore. Read before the window exists, so
-- the manifest load can still report an error instead of half-opening.
function restored_window_size()
    return document.window.width, document.window.height
end

-- The host reports its window size; `true` when the manifest should be saved.
function remember_window_size(width, height)
    if type(width) == "number" and type(height) == "number" and width == width and height == height then
        width, height = math.floor(width + 0.5), math.floor(height + 0.5)
        if document.window.width ~= width or document.window.height ~= height then
            document.window = { width = width, height = height }
            return true
        end
    end
    return false
end

function snapshot()
    return document
end

-- Only committed state belongs in the workspace manifest.
function workspace_manifest()
    local result = {
        version = 1, title = document.title or "Untitled",
        viewport = { pan_x = document.camera.offset_x, pan_y = document.camera.offset_y,
            zoom = document.camera.zoom },
        -- Remember the UI scale between sessions, like the camera above.
        ui_scale = document.ui_scale,
        window = { width = document.window.width, height = document.window.height },
        blocks = {}, arrows = {},
    }
    local uuids = {}
    for _, block in ipairs(document.blocks) do
        uuids[block.id] = block.uuid
        table.insert(result.blocks, {
            id = block.id, uuid = block.uuid, kind = block.kind, role = block.role,
            title = block.title or "", head_sha256 = block.head_sha256,
            x = block.x, y = block.y, width = block.width, height = block.height,
            hidden = block.hidden,
        })
    end
    for _, arrow in ipairs(document.arrows) do
        table.insert(result.arrows, {
            id = tostring(arrow.id), from_uuid = uuids[arrow.from],
            to_uuid = uuids[arrow.to], binding = arrow.binding,
        })
    end
    result.examples = examples and examples.export() or {}
    result.bridges = bridge and bridge.export() or {}
    return result
end

-- Rust validates the manifest and resolves object hashes before handing it
-- to Lua, so a failed load cannot replace the current document.
function restore_workspace(saved)
    document.title = saved.title
    -- Older manifests predate `ui_scale`; absent means 100%.
    document.ui_scale = nearest_ui_scale(saved.ui_scale)
    -- Older manifests predate `window`; the host keeps the default size then.
    document.window = restore_window_size(saved.window)
        or { width = WINDOW_DEFAULT.width, height = WINDOW_DEFAULT.height }
    document.camera = { offset_x = saved.viewport.pan_x, offset_y = saved.viewport.pan_y,
        zoom = saved.viewport.zoom }
    document.blocks, document.arrows, document.run_requests = {}, {}, {}
    document.selection, document.role_question, document.active_bridge = {}, nil, nil
    document.next_id, document.next_arrow_id = 1, 1
    local ids = {}
    for _, entry in ipairs(saved.blocks) do
        local id = entry.id
        document.next_id = math.max(document.next_id, id + 1)
        ids[entry.uuid] = id
        local block = {
            id = id, uuid = entry.uuid, kind = entry.kind, role = entry.role,
            title = entry.title ~= "" and entry.title or nil,
            x = entry.x, y = entry.y, width = entry.width, height = entry.height,
            hidden = entry.hidden, edit_mode = false, head_sha256 = entry.head_sha256,
            content = entry.content,
        }
        if block.kind == "code" then set_run(block, "stale") end
        table.insert(document.blocks, block)
    end
    for _, entry in ipairs(saved.arrows) do
        local id = tonumber(entry.id)
        document.next_arrow_id = math.max(document.next_arrow_id, id + 1)
        table.insert(document.arrows, { id = id, from = ids[entry.from_uuid],
            to = ids[entry.to_uuid], binding = entry.binding })
    end
    if examples then
        examples.restore(saved.examples, ids)
    end
    if bridge then
        bridge.restore(saved.bridges, ids)
    end
    refresh_view()
end
