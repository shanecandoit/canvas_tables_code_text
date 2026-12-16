-- Connections, run requests, and results.
return function(document, blocks, set_run, plural)
    local find_block, find_block_by_uuid, new_block = blocks.find_block, blocks.find_block_by_uuid, blocks.new_block
    local GRID, OUTPUT_GAP = 24, 60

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

    -- Hand queued runs to Rust: hashes only, so the worker reads the committed
    -- objects and never sees uncommitted drafts.
    local function take_run_requests()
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

    return {
        reaches = reaches,
        connect_input = connect_input,
        mark_downstream_stale = mark_downstream_stale,
        toggle_input = toggle_input,
        run_code = run_code,
        run_finished = run_finished,
        delete_block = delete_block,
        take_run_requests = take_run_requests,
    }
end
