-- Bridges: the notebook form of the Have/Want loop (`spec.md` §7).
-- A bridge is an Example (its have and want tables) plus an ordered list of
-- Code steps connected in a chain by ordinary arrows. The last step's
-- result output is paired with the example's want table explicitly (stored
-- on the bridge, never inferred from equal hashes), and a goal bar says how
-- far the last result is from the want.
return function(document, blocks, examples, flow)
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
        local want_cols = want.content.value.columns or {}
        local column_count = math.max(#want_cols, #result.content.value.columns or {})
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
        local matching_rows = total_rows - diff.differing_rows
        local cell_total = diff.expected_rows * #want_cols
        local bad_cells = #diff.cell_differences
        for _ in ipairs(diff.missing_columns) do
            bad_cells = bad_cells + diff.expected_rows
        end
        if diff.actual_rows < diff.expected_rows then
            bad_cells = bad_cells + (diff.expected_rows - diff.actual_rows) * #want_cols
        end
        local percent = cell_total > 0 and math.floor((cell_total - bad_cells) / cell_total * 100 + 0.5) or 0
        local parts = {
            string.format("%d of %d columns match", matching_columns, column_count),
            string.format("%d of %d rows match", matching_rows, total_rows),
            string.format("%d%% of cells match", percent),
        }
        if diff.column_order_mismatch and matching_columns == #want_cols then
            table.insert(parts, "column order differs")
        end
        return { text = "✗ " .. table.concat(parts, " · "), tone = "warn",
            hint = "Compared with " .. want_title .. ". The diff opens from the goal bar." }
    end

    -- Keep the pairing explicit: a bridge's want is one want table of its
    -- example, chosen when the bridge is created and kept across step
    -- changes. If it was deleted, the first want table of the example takes
    -- its place (and the status line says so).
    local function pair(bridge)
        local wants = member_tables(bridge, "want")
        local current = bridge.want and find_block(bridge.want)
        if current and current.kind == "table" and current.role == "want" then
            -- Still a valid want table of the example.
            for _, want in ipairs(wants) do
                if want.id == current.id then
                    return want
                end
            end
        end
        local replacement = wants[1]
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

    local function refresh()
        for _, bridge in ipairs(document.bridges) do
            local steps = wire(bridge)
            local want = pair(bridge)
            local last = steps[#steps]
            local result = last and result_of(last) or nil
            bridge.goal = goal_for(bridge, result, want)
            local want_title = want and (want.title and want.title ~= "" and want.title or ("Table #" .. want.id)) or nil
            bridge.paired_label = want_title and ("Compared with: " .. want_title) or "No want table yet"
            bridge.step_ids = {}
            for _, step in ipairs(steps) do
                table.insert(bridge.step_ids, step.id)
            end
        end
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

    local function add_step(id, after_step)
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
        local step = new_block("code", "transform", x, y, nil, { title = "Step" })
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
            document.notice = string.format("Added %s after %s; it reads the previous result.",
                step_title(index), source)
        elseif #steps == 0 then
            document.notice = string.format("Added %s; it reads the Have tables. Write its transform and run it.",
                step_title(index))
        else
            document.notice = string.format("Added %s at the end; it reads the previous result.",
                step_title(index))
        end
        return step, index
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
        local wants = member_tables(bridge, "want")
        bridge.want = wants[1] and wants[1].id or nil
        add_step(id, nil)
        document.flow_mode = true
        document.notice = "Bridge created: the Have tables are at the top, the Want at the bottom. Add a step or run Step 1."
        return bridge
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
    end

    return {
        find = find,
        create = create,
        add_step = add_step,
        refresh = refresh,
        result_of = result_of,
        steps_of = steps_of,
        export = export,
        restore = restore,
        plural = plural,
    }
end
