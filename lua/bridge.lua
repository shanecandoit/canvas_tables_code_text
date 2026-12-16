-- Bridges: the notebook form of the Have/Want loop (`spec.md` §7).
-- A bridge is an Example (its have and want tables) plus an ordered list of
-- Code steps connected in a chain by ordinary arrows. The last step's
-- result output is paired with the example's want table explicitly (stored
-- on the bridge, never inferred from equal hashes), and a goal bar says how
-- far the last result is from the want.
--
-- The view shows: the Have tables pinned at the top, one empty step in the
-- middle, and the Want pinned at the bottom. All bridge state (steps, the
-- explicit pairing, progress chips, suggestions) is Lua-owned; Rust only
-- draws it.
return function(document, blocks, examples, flow, snippets)
    local find_block, new_block = blocks.find_block, blocks.new_block
    local STEP_GAP, FRAME_PAD = 60, 24

    local function find(id)
        for _, bridge in ipairs(document.bridges) do
            if bridge.id == id then
                return bridge
            end
        end
        return nil
    end

    -- The active bridge shown in Flow: the last one created or opened.
    local function active()
        return document.bridges[document.active_bridge or 1]
    end

    local function example_of(bridge)
        return examples.find(bridge.example)
    end

    -- Tables of the bridge's example with the given role, in member order.
    local function member_tables(bridge, role)
        local example = example_of(bridge)
        local tables = {}
        if not example then
            return tables
        end
        for _, id in ipairs(example.members) do
            local block = find_block(id)
            if block and block.kind == "table" and block.role == role then
                table.insert(tables, block)
            end
        end
        return tables
    end

    local function steps_of(bridge)
        local steps = {}
        for _, id in ipairs(bridge.steps) do
            local block = find_block(id)
            if block and block.kind == "code" then
                table.insert(steps, block)
            end
        end
        local ids = {}
        for _, block in ipairs(steps) do
            table.insert(ids, block.id)
        end
        bridge.steps = ids
        return steps
    end

    -- The result output table of a Code block: the derived table its run
    -- produced (the `result` binding, or the first derived output).
    local function result_of(code)
        local first
        for _, arrow in ipairs(document.arrows) do
            if arrow.from == code.id then
                local target = find_block(arrow.to)
                if target and target.kind == "table" and target.role == "derived" then
                    if arrow.binding == "result" then
                        return target
                    end
                    first = first or target
                end
            end
        end
        return first
    end

    local function add_arrow(from, to, binding)
        for _, arrow in ipairs(document.arrows) do
            if arrow.from == from and arrow.to == to then
                arrow.binding = binding
                return arrow
            end
        end
        local arrow = { id = document.next_arrow_id, from = from, to = to, binding = binding }
        document.next_arrow_id = arrow.id + 1
        table.insert(document.arrows, arrow)
        return arrow
    end

    local function binding_for(block)
        return host.binding_name(block.title or ("table " .. block.id))
    end

    -- Ensure the arrow set into `step` is exactly `sources` (binding from
    -- each source's title). Returns true when arrows changed, so the caller
    -- can mark the step out of date.
    local function set_inputs(step, sources)
        local wanted = {}
        for _, source in ipairs(sources) do
            wanted[source.id] = binding_for(source)
        end
        local changed = false
        for index = #document.arrows, 1, -1 do
            local arrow = document.arrows[index]
            if arrow.to == step.id and not wanted[arrow.from] then
                table.remove(document.arrows, index)
                changed = true
            end
        end
        for _, source in ipairs(sources) do
            local existed = false
            for _, arrow in ipairs(document.arrows) do
                if arrow.to == step.id and arrow.from == source.id then
                    existed = true
                    break
                end
            end
            if not existed then
                add_arrow(source.id, step.id, wanted[source.id])
                changed = true
            end
        end
        return changed
    end

    -- Re-establish the chain: the first step reads the example's have
    -- tables; every later step reads the previous step's result output
    -- (once it exists) and nothing else. Safe to call after every change.
    local function wire(bridge)
        local steps = steps_of(bridge)
        local haves = member_tables(bridge, "have")
        for index, step in ipairs(steps) do
            local sources
            if index == 1 then
                sources = haves
            else
                local result = result_of(steps[index - 1])
                sources = result and { result } or {}
            end
            if set_inputs(step, sources) and flow and flow.mark_downstream_stale then
                flow.mark_downstream_stale(step)
            end
        end
        return steps
    end

    local function plural(count, word)
        return count == 1 and ("1 " .. word) or (count .. " " .. word .. "s")
    end

    -- How much of the Want the result already has: matching columns, rows
    -- and cells, from the Rust diff. `nil` when there is nothing to compare.
    local function progress(diff, want)
        if diff.equal then
            return { percent = 100, columns = #want.content.value.columns, want_columns = #want.content.value.columns }
        end
        local want_cols = want.content.value.columns or {}
        local column_count = #want_cols + #diff.extra_columns
        local missing = {}
        for _, name in ipairs(diff.missing_columns) do missing[name] = true end
        local typed = {}
        for _, mismatch in ipairs(diff.type_mismatches) do typed[mismatch.column] = true end
        local dirty_columns = {}
        for _, cell in ipairs(diff.cell_differences) do dirty_columns[cell.column] = true end
        local matching_columns = 0
        for _, name in ipairs(want_cols) do
            if not missing[name] and not typed[name] and not dirty_columns[name] then
                matching_columns = matching_columns + 1
            end
        end
        local total_rows = math.max(diff.expected_rows, diff.actual_rows)
        local schema_differs = #diff.missing_columns > 0 or #diff.extra_columns > 0 or #diff.type_mismatches > 0
        local matching_rows = schema_differs and 0 or (total_rows - diff.differing_rows)
        local cell_total = diff.expected_rows * #want_cols
        local shared_rows = math.min(diff.expected_rows, diff.actual_rows)
        local bad_cells = 0
        for _, cell in ipairs(diff.cell_differences) do
            if cell.row <= shared_rows then bad_cells = bad_cells + 1 end
        end
        for _ in ipairs(diff.missing_columns) do
            bad_cells = bad_cells + shared_rows
        end
        if diff.actual_rows < diff.expected_rows then
            bad_cells = bad_cells + (diff.expected_rows - diff.actual_rows) * #want_cols
        end
        local percent = cell_total > 0 and math.max(0, math.floor((cell_total - bad_cells) / cell_total * 100 + 0.5)) or 0
        return {
            matching_columns = matching_columns, column_count = column_count,
            matching_rows = matching_rows, total_rows = total_rows,
            percent = percent, column_order_mismatch = diff.column_order_mismatch,
        }
    end

    -- A retained output is not a current result if any step is out of date,
    -- failed, or running. Runs may also stop returning an old output binding.
    local function unavailable(steps, result)
        for _, step in ipairs(steps) do
            local status = step.run and step.run.status or "idle"
            if status == "error" then return "A step failed · run it again to compare" end
            if status == "running" then return "Running · waiting for a current result" end
            if status ~= "ok" and result and result.head_sha256 then
                return "Out of date · run the steps again to compare"
            end
        end
        if not result or not result.head_sha256 then return nil end
        local last = steps[#steps]
        local returned = last and last.run and last.run.returned
        if returned then
            for _, arrow in ipairs(document.arrows) do
                if arrow.from == last.id and arrow.to == result.id and not returned[arrow.binding] then
                    return "Output not returned · the previous result is not current"
                end
            end
        end
        return nil
    end

    -- Keep the selection and wording in Lua. Every entry has a pair of values,
    -- including schema and row-count differences that have no matching cell.
    local function differences(diff)
        local list = {}
        local function add(description, expected, actual, explanation)
            table.insert(list, { description = description, expected = expected, actual = actual,
                explanation = explanation or "" })
        end
        for _, column in ipairs(diff.missing_columns) do
            add("Missing column: " .. column, "Present", "Missing")
        end
        for _, column in ipairs(diff.extra_columns) do
            add("Extra column: " .. column, "Not present", "Present")
        end
        local names = { string = "text", int = "integer", float = "decimal number", bool = "true/false", null = "empty" }
        for _, item in ipairs(diff.type_mismatches) do
            local expected, actual = names[item.expected] or item.expected, names[item.actual] or item.actual
            add("Column type: " .. item.column, expected, actual,
                "The values are stored as different types, even if they look alike. Check the input values and conversion in the step.")
        end
        if diff.column_order_mismatch then
            add("Column order", "Expected column order", "Columns appear in a different order")
        end
        if diff.expected_rows ~= diff.actual_rows then
            add("Number of rows", tostring(diff.expected_rows), tostring(diff.actual_rows),
                "Rows are compared by position; rows beyond the shorter table have no counterpart.")
        end
        for _, cell in ipairs(diff.cell_differences) do
            if cell.row <= math.min(diff.expected_rows, diff.actual_rows) then
                add("Row " .. cell.row .. " · " .. cell.column,
                    cell.expected or "(missing)", cell.actual or "(missing)")
            end
        end
        return list
    end

    -- `✓ Matches Expected line totals`, or the gap in numbers:
    -- `✗ 2 of 4 columns match · 5 of 6 rows match · 83% of cells match`.
    local function goal_for(bridge, result, want)
        local want_title = want and (want.title and want.title ~= "" and want.title or ("Table #" .. want.id))
            or "the want"
        if not want then
            return { text = "Add a want table to this Example", tone = "warn",
                hint = "A bridge compares the last step's result with the Example's want table." }
        end
        if not result or not result.head_sha256 then
            return { text = "Not run yet · compared with " .. want_title, tone = "muted",
                hint = "Run the last step to compare its result with " .. want_title .. "." }
        end
        if result.head_sha256 == want.head_sha256 then
            return { text = "✓ Matches " .. want_title, tone = "ok",
                hint = "The last step's result has the same rows, columns and types as " .. want_title .. "." }
        end
        local diff = host.diff_tables(want.content.value, result.content.value)
        local progress = progress(diff, want)
        local parts = {
            string.format("%d of %d columns match", progress.matching_columns, progress.column_count),
            string.format("%d of %d rows match", progress.matching_rows, progress.total_rows),
            string.format("%d%% of cells match", progress.percent),
        }
        if diff.column_order_mismatch and progress.matching_columns == #want.content.value.columns then
            table.insert(parts, "column order differs")
        end
        return { text = "✗ " .. table.concat(parts, " · "), tone = "warn",
            hint = "Compared with " .. want_title .. ". The diff opens from the goal bar." }
    end

    -- Per-step progress: a chip on each step's output saying how many want
    -- columns it already has with matching values, so the analyst can see
    -- which step moved them closer and which made things worse.
    local function step_chip(step, want)
        local result = result_of(step)
        if not want or not result or not result.head_sha256 then
            return nil
        end
        if result.head_sha256 == want.head_sha256 then
            return "✓ matches the want"
        end
        local diff = host.diff_tables(want.content.value, result.content.value)
        local progress = progress(diff, want)
        local text = string.format("%d of %d want columns match", progress.matching_columns, #want.content.value.columns)
        if progress.percent > 0 then
            text = text .. string.format(" · %d%% of cells", progress.percent)
        end
        return text
    end

    -- Keep the pairing explicit: a bridge's want is one want table of its
    -- example, chosen when the bridge is created and kept across step
    -- changes. If it was deleted, the first want table of the example takes
    -- its place (and the status line says so).
    local function pair(bridge)
        local wants = member_tables(bridge, "want")
        local current = bridge.want and find_block(bridge.want)
        if current and current.kind == "table" and current.role == "want" then
            for _, want in ipairs(wants) do
                if want.id == current.id then
                    return want
                end
            end
        end
        local replacement = wants[1]
        if bridge.want and bridge.want ~= (replacement and replacement.id) then
            document.notice = "The paired want table was removed; paired with "
                .. (replacement and (replacement.title or "Table #" .. replacement.id) or "nothing") .. "."
        end
        bridge.want = replacement and replacement.id or nil
        return replacement
    end

    local function step_title(index)
        return "Step " .. index
    end

    -- Renumber default titles only; a title the person typed stays.
    local function renumber(steps)
        for index, step in ipairs(steps) do
            if step.title == nil or step.title == "" or step.title:match("^Step %d+$") then
                step.title = step_title(index)
            end
        end
    end

    -- Suggestions from the diff, in plain words, each with the snippet that
    -- writes the step. A first step that has not been written yet (its
    -- result has no columns) starts from the Have columns; then a Want
    -- column is missing → add column; extra columns → choose columns; extra
    -- rows → keep only matching rows; fewer rows and a column of totals →
    -- group and sum; same rows in another order → sort. Hints only: nothing
    -- is inserted without a click.
    local function suggestions_for(bridge, steps, result, want)
        local list = {}
        if not want or not result or not result.head_sha256 or result.head_sha256 == want.head_sha256 then
            return list
        end
        local diff = host.diff_tables(want.content.value, result.content.value)
        local function add(id, text, hint, kind, fields, target_step)
            table.insert(list, {
                id = id, text = text, hint = hint, kind = kind, fields = fields or {},
                target_step = target_step,
            })
        end
        local last = steps[#steps]
        local actual_columns = result.content.value.columns or {}
        if #actual_columns == 0 and #steps == 1 and last then
            local haves = member_tables(bridge, "have")
            local source = haves[1]
            if source then
                local columns = source.content.value.columns or {}
                if #columns > 0 then
                    add("copy_columns", "Start from the " .. (source.title or "Have") .. " columns",
                        "Fill this first step with every column of the Have table; you can drop columns later.",
                        "choose_columns", { columns = columns }, last.id)
                end
            end
        end
        for _, column in ipairs(diff.missing_columns) do
            add("add_column_" .. column, "Add column `" .. column .. "`",
                "A column the want has is missing from the result.", "add_column",
                { column = column, name = column })
        end
        if #diff.extra_columns > 0 then
            add("choose_columns", "Choose columns",
                "Keep only the columns the want has: " .. table.concat(want.content.value.columns, ", ") .. ".",
                "choose_columns", { columns = want.content.value.columns })
        end
        local want_rows = want.content.value.rows or {}
        local result_rows = result.content.value.rows or {}
        if diff.actual_rows > diff.expected_rows then
            add("keep_rows", "Keep only matching rows",
                "The result has more rows than the want.", "keep_rows", {})
        elseif diff.actual_rows < diff.expected_rows then
            local total_like
            for _, column in ipairs(want.content.value.columns) do
                if column:lower():find("total") or column:lower():find("sum") or column:lower():find("count") then
                    total_like = column
                    break
                end
            end
            if total_like then
                add("group_sum", "Group and sum",
                    "The want has fewer rows and a totals column `" .. total_like .. "`.",
                    "group_sum", { column = total_like })
            elseif #result_rows == 0 then
                add("group_sum", "Group and sum",
                    "The want has rows and the result has none yet.", "group_sum", {})
            end
        end
        if #diff.cell_differences == 0 and diff.actual_rows == diff.expected_rows
            and #diff.missing_columns == 0 and #diff.extra_columns == 0
            and not diff.equal then
            add("sort", "Sort",
                "The same rows in another order; sort to match.", "sort", {})
        end
        return list
    end

    local function refresh_active(bridge, steps, want)
        local last = steps[#steps]
        local result = last and result_of(last) or nil
        local problem = unavailable(steps, result)
        bridge.goal = problem and { text = problem, tone = "warn", hint = "Run the affected steps before comparing." }
            or goal_for(bridge, result, want)
        bridge.diff_available = not problem and want ~= nil and result ~= nil
            and want.head_sha256 ~= nil and result.head_sha256 ~= nil
            and want.head_sha256 ~= result.head_sha256
        bridge.diff_action = "Show differences"
        bridge.diff_view = nil
        if bridge.diff_open and bridge.diff_available then
            local entries = differences(host.diff_tables(want.content.value, result.content.value))
            if #entries > 0 then
                bridge.diff_index = math.max(1, math.min(bridge.diff_index or 1, #entries))
                local entry = entries[bridge.diff_index]
                bridge.diff_view = { position = string.format("Difference %d of %d", bridge.diff_index, #entries),
                    description = entry.description, expected = entry.expected, actual = entry.actual,
                    explanation = entry.explanation, has_multiple = #entries > 1 }
            end
        elseif not bridge.diff_available then
            bridge.diff_open = false
        end
        local want_title = want and (want.title and want.title ~= "" and want.title or ("Table #" .. want.id)) or nil
        bridge.paired_label = want_title and ("Compared with: " .. want_title) or "No want table yet"
        bridge.step_ids = {}
        bridge.step_chips = {}
        local prefix = {}
        for _, step in ipairs(steps) do
            table.insert(bridge.step_ids, step.id)
            table.insert(prefix, step)
            local output = result_of(step)
            if not unavailable(prefix, output) then
                bridge.step_chips[tostring(step.id)] = step_chip(step, want)
            end
        end
        bridge.suggestions = problem and {} or suggestions_for(bridge, steps, result, want)
        bridge.have_ids = {}
        for _, block in ipairs(member_tables(bridge, "have")) do
            table.insert(bridge.have_ids, block.id)
        end
        bridge.want_id = want and want.id or nil
        bridge.title = bridge.title and bridge.title ~= "" and bridge.title or "Bridge"
        bridge.auto_run = bridge.auto_run ~= false
        bridge.goal = bridge.goal or { text = "", tone = "muted" }
        bridge.paired_label = bridge.paired_label or ""
        bridge.suggestions = bridge.suggestions or {}
    end

    local function refresh()
        for _, bridge in ipairs(document.bridges) do
            local steps = wire(bridge)
            local want = pair(bridge)
            refresh_active(bridge, steps, want)
        end
    end

    -- The Flow order for a bridge: Have pinned at the top, the steps in
    -- order with each step's result right under it, the Want pinned at
    -- the bottom. Called after the generic dependency ordering.
    local function order()
        local bridge = active()
        if not bridge or not document.flow_mode then
            return
        end
        local order_ids, seen = {}, {}
        local function push(id)
            local block = find_block(id)
            if block and not block.hidden and not seen[id] then
                seen[id] = true
                table.insert(order_ids, id)
            end
        end
        for _, id in ipairs(bridge.have_ids or {}) do push(id) end
        for _, step in ipairs(steps_of(bridge)) do
            push(step.id)
            for _, arrow in ipairs(document.arrows) do
                if arrow.from == step.id then
                    local target = find_block(arrow.to)
                    if target and target.kind == "table" and target.role == "derived" then
                        push(target.id)
                    end
                end
            end
        end
        if bridge.want_id then push(bridge.want_id) end
        for _, block in ipairs(document.blocks) do
            if not block.hidden and not seen[block.id] then
                table.insert(order_ids, block.id)
            end
        end
        document.flow_order = order_ids
    end

    -- Where a new step goes on the Canvas: below the step it follows (same
    -- column), or below the have tables when it starts the chain.
    local function step_position(bridge, after)
        if after then
            return after.x, after.y + after.height + STEP_GAP
        end
        local steps = steps_of(bridge)
        local last = steps[#steps]
        if last then
            return last.x, last.y + last.height + STEP_GAP
        end
        local haves = member_tables(bridge, "have")
        local anchor = haves[1]
        if anchor then
            return anchor.x, anchor.y + anchor.height + STEP_GAP
        end
        return 60, 60
    end

    -- Snippet context for a step: the tables wired into it, as the starter
    -- library expects them.
    local function step_context(step)
        local inputs = {}
        for _, arrow in ipairs(document.arrows) do
            if arrow.to == step.id then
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

    local function set_step_source(step, source, title)
        if not step.edit_mode then
            blocks.begin_edit(step)
        end
        step.draft = { kind = "code", value = source }
        if title then
            step.title = title
        end
    end

    local function add_step(id, after_step, fields)
        local bridge = find(id)
        if not bridge then
            document.notice = "No such bridge."
            return nil
        end
        if after_step then
            local block = find_block(after_step)
            if not block or block.kind ~= "code" then
                document.notice = "A bridge step is a Code cell; pick one of the bridge's steps."
                return nil
            end
        end
        local after = after_step and find_block(after_step) or nil
        local x, y = step_position(bridge, after)
        -- An empty step commits the smallest valid transform, so it has a
        -- head hash; the person rewrites it (or a form does) before running.
        local blank = {
            kind = "code",
            value = "def transform(inputs):\n    return table(columns=[], rows=[])",
        }
        local step = new_block("code", "transform", x, y, blank, { title = "Step" })
        local steps = steps_of(bridge)
        local index = #steps + 1
        if after then
            for position, block in ipairs(steps) do
                if block.id == after.id then
                    index = position + 1
                    break
                end
            end
        end
        table.insert(bridge.steps, index, step.id)
        renumber(steps_of(bridge))
        wire(bridge)
        local source = after and (after.title or ("Code #" .. after.id)) or nil
        if after then
            document.notice = string.format("Added %s after %s · reads: previous result.",
                step_title(index), source)
        elseif #steps == 0 then
            document.notice = string.format("Added %s · reads: %s. Write its transform and run it.",
                step_title(index),
                (function()
                    local haves = {}
                    for _, block in ipairs(member_tables(bridge, "have")) do
                        table.insert(haves, block.title or ("Table #" .. block.id))
                    end
                    return #haves > 0 and table.concat(haves, ", ") or "no Have tables yet"
                end)())
        else
            document.notice = string.format("Added %s at the end · reads: previous result.",
                step_title(index))
        end
        return step, index
    end

    -- Remove a step from the chain: its block and arrows stay on the
    -- Canvas, but the bridge no longer runs it and the following step reads
    -- the step before it.
    local function remove_step(id, step_id)
        local bridge = find(id)
        if not bridge then return nil end
        for index, block_id in ipairs(bridge.steps) do
            if block_id == step_id then
                table.remove(bridge.steps, index)
                local steps = steps_of(bridge)
                renumber(steps)
                wire(bridge)
                document.notice = "Step removed from the bridge; its block stays on the Canvas."
                return index
            end
        end
        document.notice = "No such step in this bridge."
        return nil
    end

    local function is_step(bridge, block_id)
        for _, id in ipairs(bridge.steps or {}) do
            if id == block_id then return true end
        end
        return false
    end

    local function create(example_id)
        local id = "bridge-" .. (document.next_bridge_id or 1)
        document.next_bridge_id = (document.next_bridge_id or 1) + 1
        local example
        if example_id then
            example = examples.find(example_id)
            if not example then
                document.notice = "No such example."
                return nil
            end
        else
            example = examples.create_new()
        end
        local bridge = {
            id = id,
            title = example.title ~= "" and example.title or "Bridge " .. (document.next_bridge_id - 1),
            example = example.id,
            steps = {},
            auto_run = true,
        }
        table.insert(document.bridges, bridge)
        document.active_bridge = #document.bridges
        local wants = member_tables(bridge, "want")
        bridge.want = wants[1] and wants[1].id or nil
        add_step(id, nil)
        document.flow_mode = true
        document.notice = "Bridge created: the Have tables are at the top, the Want at the bottom. Add a step or run Step 1."
        return bridge
    end

    -- The bridge for a block, if the block is one of its steps.
    local function of_step(block_id)
        for _, bridge in ipairs(document.bridges) do
            if is_step(bridge, block_id) then
                return bridge
            end
        end
        return nil
    end

    -- Form steps: the common operations write plain Starlark from the
    -- starter library; a form only shapes the snippet's context and title.
    -- `kind` is one of filter, add_column, choose_columns, group_sum, join
    -- and sort.
    local function form_source(kind, step, fields)
        fields = fields or {}
        local context = step_context(step)
        local input = context.inputs[1]
        if not input then
            return nil, "Connect a Have table or a previous step first."
        end
        local source, problem = snippets.form(kind, context, fields)
        if not source then
            return nil, problem or ("No form called '" .. tostring(kind) .. "'.")
        end
        return source, nil
    end

    local function insert_form(bridge_id, after_step, kind, fields)
        local step = add_step(bridge_id, after_step)
        if not step then return nil end
        local source, problem = form_source(kind, step, fields)
        if not source then
            remove_step(bridge_id, step.id)
            document.notice = problem
            return nil
        end
        local title = snippets.form_title(kind, fields)
        set_step_source(step, source, title)
        document.notice = string.format("%s added · %s. Commit and run it.", title, "Show code to edit")
        wire(find(bridge_id))
        return step
    end

    local function apply_suggestion(bridge_id, suggestion_id)
        local bridge = find(bridge_id)
        if not bridge then return nil end
        local chosen
        for _, suggestion in ipairs(bridge.suggestions or {}) do
            if suggestion.id == suggestion_id then chosen = suggestion break end
        end
        if not chosen then
            document.notice = "That suggestion no longer applies."
            return nil
        end
        -- A suggestion aimed at an existing step (the empty first step)
        -- fills that step in instead of adding another one.
        local existing = chosen.target_step and find_block(chosen.target_step) or nil
        local step
        if existing and existing.kind == "code" and is_step(bridge, existing.id) then
            step = existing
        else
            step = add_step(bridge_id, nil)
            if not step then return nil end
        end
        local source, problem = form_source(chosen.kind, step, chosen.fields)
        if not source then
            if step ~= existing then
                remove_step(bridge_id, step.id)
            end
            document.notice = problem
            return nil
        end
        local title = snippets.form_title(chosen.kind, chosen.fields)
        set_step_source(step, source, title)
        document.notice = string.format("%s from the suggestion. Commit and run it.", title)
        wire(bridge)
        return step
    end

    -- Reordering: move a step to a new index in the chain (1-based).
    local function move_step(id, step_id, to_index)
        local bridge = find(id)
        if not bridge then return nil end
        local from_index
        for index, block_id in ipairs(bridge.steps) do
            if block_id == step_id then from_index = index break end
        end
        if not from_index then return nil end
        local item = table.remove(bridge.steps, from_index)
        to_index = math.max(1, math.min(#bridge.steps + 1, math.floor(to_index or #bridge.steps)))
        table.insert(bridge.steps, to_index, item)
        renumber(steps_of(bridge))
        wire(bridge)
        document.notice = "Steps reordered; the pairing with the Want stays the same."
        return to_index
    end

    -- Auto-run: after a step is committed in a bridge, queue the steps that
    -- follow it (only committed code, cached, so this is cheap and safe).
    local function run_after(block_id)
        local bridge = of_step(block_id)
        if not bridge or bridge.auto_run == false then
            return
        end
        local queue = {}
        local seen = false
        for _, id in ipairs(bridge.steps) do
            if seen then table.insert(queue, id) end
            if id == block_id then seen = true end
        end
        for _, id in ipairs(queue) do
            local step = find_block(id)
            if step and not step.edit_mode and step.head_sha256 then
                local status = step.run and step.run.status
                if status ~= "running" and status ~= "ok" then
                    flow.run_code(id)
                end
            end
        end
    end

    local function toggle_auto_run(id, enabled)
        local bridge = find(id)
        if not bridge then return end
        bridge.auto_run = enabled
        document.notice = enabled and "Bridge auto-run is on: committing a step runs the steps after it."
            or "Bridge auto-run is off: run each step yourself."
    end

    local function set_diff(id, action)
        local item = find(id)
        if not item then return end
        if action == "open" and item.diff_available then
            item.diff_open, item.diff_index = true, 1
        elseif action == "close" then
            item.diff_open = false
        elseif item.diff_open and action == "next" then
            item.diff_index = (item.diff_index or 1) + 1
        elseif item.diff_open and action == "previous" then
            item.diff_index = (item.diff_index or 1) - 1
        end
    end

    local function step_summary(bridge, step, index)
        local chip = bridge.step_chips and bridge.step_chips[tostring(step.id)] or nil
        return {
            step_id = step.id,
            index = index,
            title = step.title and step.title ~= "" and step.title or step_title(index),
            chip = chip,
            title_hint = step.title and step.title ~= "" and step.title or nil,
        }
    end

    local function export()
        local list = {}
        local uuids = {}
        for _, block in ipairs(document.blocks) do
            uuids[block.id] = block.uuid
        end
        for _, bridge in ipairs(document.bridges) do
            local steps = {}
            for _, id in ipairs(bridge.steps) do
                if uuids[id] then
                    table.insert(steps, uuids[id])
                end
            end
            table.insert(list, {
                id = bridge.id, title = bridge.title, example = bridge.example,
                steps = steps, want = bridge.want and uuids[bridge.want] or nil,
                auto_run = bridge.auto_run ~= false,
            })
        end
        return list
    end

    local function restore(saved_rows, ids)
        document.bridges = {}
        document.next_bridge_id = 1
        document.active_bridge = nil
        for _, entry in ipairs(saved_rows or {}) do
            local steps = {}
            for _, uuid in ipairs(entry.steps or {}) do
                if ids[uuid] then
                    table.insert(steps, ids[uuid])
                end
            end
            table.insert(document.bridges, {
                id = entry.id, title = entry.title or "",
                example = entry.example, steps = steps,
                want = entry.want and ids[entry.want] or nil,
                auto_run = entry.auto_run ~= false,
            })
            local number = tonumber(tostring(entry.id):match("(%d+)$") or "")
            if number then
                document.next_bridge_id = math.max(document.next_bridge_id, number + 1)
            end
        end
        document.active_bridge = #document.bridges > 0 and 1 or nil
    end

    return {
        find = find,
        active = active,
        create = create,
        add_step = add_step,
        remove_step = remove_step,
        move_step = move_step,
        insert_form = insert_form,
        apply_suggestion = apply_suggestion,
        run_after = run_after,
        toggle_auto_run = toggle_auto_run,
        set_diff = set_diff,
        refresh = refresh,
        order = order,
        result_of = result_of,
        steps_of = steps_of,
        of_step = of_step,
        export = export,
        restore = restore,
        plural = plural,
    }
end
