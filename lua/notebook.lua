-- Project the document into a notebook without changing its blocks or edges.
local M = {}

local KIND = { code = "Code", table = "Table", text = "Text" }
local STATUS = {
    idle = { text = "·", tone = "muted", hint = "Not run yet" },
    running = { text = "…", tone = "busy", hint = "Running" },
    ok = { text = "✓", tone = "ok", hint = "Run finished" },
    stale = { text = "·", tone = "warn", hint = "Out of date. Run again to refresh the result." },
    error = { text = "✗", tone = "error", hint = "Run failed. Jump to the cell to see the error." },
}

local function title(block)
    return block.title and block.title ~= "" and block.title or KIND[block.kind]
end

local function add(list, id, value)
    list[id] = list[id] or {}
    table.insert(list[id], value)
end

local function note_preview(block, view)
    local text = block.content.value:gsub("\n$", "")
    local lines = {}
    for line in (text .. "\n"):gmatch("(.-)\n") do
        table.insert(lines, line)
        if #lines == 7 then break end
    end
    if #lines < 7 then return end
    view.toggle_preview = block.flow_expanded and "less" or "more"
    if block.flow_expanded then return end
    local last = 6
    for index = 6, 2, -1 do
        if lines[index]:match("^%s*$") then
            last = index - 1
            break
        end
    end
    view.note_preview = table.concat(lines, "\n", 1, last):gsub("%s+$", "")
end

function M.refresh(document, current_output)
    local by_id, ids, reads, feeds, annotations = {}, {}, {}, {}, {}
    for _, block in ipairs(document.blocks) do
        by_id[block.id] = block
        block.flow = { title = document.technical and block.label or title(block) }
        if not block.hidden then table.insert(ids, block.id) end
    end
    table.sort(ids)
    for _, arrow in ipairs(document.arrows) do
        local source, target = by_id[arrow.from], by_id[arrow.to]
        if source and target then
            if source.kind == "table" and target.kind == "code" then
                add(reads, target.id, arrow)
                add(feeds, source.id, arrow)
            elseif source.kind == "code" and target.kind == "table" then
                add(feeds, source.id, arrow)
                add(reads, target.id, arrow)
            elseif source.kind == "text" and not source.hidden and not target.hidden then
                add(annotations, source.id, target.id)
            end
        end
    end

    local function chip(other, label, hint)
        return { text = label, hint = hint .. (other.hidden and " (hidden in Flow)" or ""),
            target = not other.hidden and other.id or nil }
    end

    for _, id in ipairs(ids) do
        local block = by_id[id]
        local view = block.flow
        if block.kind == "code" then
            view.marker = STATUS[block.run and block.run.status or "idle"]
            view.chips = {}
            for _, arrow in ipairs(reads[id] or {}) do
                local source = by_id[arrow.from]
                local binding = "inputs." .. arrow.binding
                table.insert(view.chips, chip(source, binding, "Reads " .. title(source) .. " as " .. binding))
            end
            if #view.chips == 0 then
                view.hint = "No connected inputs. This code can run on its own."
            end
            for _, arrow in ipairs(feeds[id] or {}) do
                local target = by_id[arrow.to]
                table.insert(view.chips, chip(target, "→ " .. arrow.binding, "Produces " .. title(target)))
            end
        elseif block.kind == "table" then
            local value = block.content.value
            local rows, columns = #value.rows, #value.columns
            view.rows = block.flow_expanded and rows or math.min(5, rows)
            view.table_summary = string.format("%d %s · %d %s", rows, rows == 1 and "row" or "rows",
                columns, columns == 1 and "column" or "columns")
            if rows > 5 then
                view.toggle_preview = block.flow_expanded and ("Show first 5 of " .. rows .. " rows")
                    or ("Show all " .. rows .. " rows")
            end
            local producer = reads[id] and reads[id][1]
            if producer and block.role == "derived" then
                local code = by_id[producer.from]
                local status = code.run and code.run.status or "idle"
                view.table_summary = producer.binding .. " · " .. view.table_summary
                if not current_output(block) then
                    local reason = ({
                        error = "Run failed",
                        running = "Running",
                        stale = "Out of date",
                        ok = code.run and code.run.returned and code.run.returned[producer.binding]
                            and "Upstream result out of date" or "Output not returned",
                    })[status] or "Not run yet"
                    view.output_status = { text = reason .. " · Previous result", tone = status == "error" and "error" or "warn" }
                else
                    view.table_summary = view.table_summary .. " · Current result"
                end
            end
            if view.output_status then
                view.marker = view.output_status.tone == "error" and STATUS.error or STATUS.stale
            elseif block.badge and block.badge.tone == "ok" then
                view.marker = { text = "✓", tone = "ok", hint = block.badge.text }
            elseif block.badge and block.badge.text:sub(1, #"✗") == "✗" then
                view.marker = { text = "✗", tone = "error", hint = block.badge.text }
            end
        else
            note_preview(block, view)
        end
    end

    -- Rank the full data graph, including hidden intermediates, so a
    -- downstream cell always follows its producers. IDs break ties.
    local incoming, rank, queue = {}, {}, {}
    for id in pairs(by_id) do
        incoming[id], rank[id] = #(reads[id] or {}), 0
        if incoming[id] == 0 then table.insert(queue, id) end
    end
    local index = 1
    while index <= #queue do
        local id = queue[index]
        index = index + 1
        for _, arrow in ipairs(feeds[id] or {}) do
            local target = arrow.to
            rank[target] = math.max(rank[target], rank[id] + 1)
            incoming[target] = incoming[target] - 1
            if incoming[target] == 0 then table.insert(queue, target) end
        end
    end

    local function visible_producer(id)
        for _, arrow in ipairs(reads[id] or {}) do
            if not by_id[arrow.from].hidden then return true end
        end
        return false
    end
    local intro, shared, wants, loose, steps, sections, placed = {}, {}, {}, {}, {}, {}, {}
    local function put(group, id)
        if not placed[id] then
            table.insert(group, id)
            placed[id] = true
        end
    end
    local function section(title_text, group)
        if #group > 0 then
            table.insert(sections, { title = title_text, blocks = group })
        end
    end
    for _, id in ipairs(ids) do
        local block = by_id[id]
        if block.kind == "code" then
            table.insert(steps, id)
        elseif block.kind == "table" then
            local consumers = 0
            for _, arrow in ipairs(feeds[id] or {}) do
                if not by_id[arrow.to].hidden then consumers = consumers + 1 end
            end
            if not visible_producer(id) and consumers > 1 then put(shared, id) end
        end
    end
    table.sort(steps, function(a, b)
        if rank[a] ~= rank[b] then return rank[a] < rank[b] end
        return a < b
    end)
    section("Data", shared)
    for _, id in ipairs(steps) do
        local group = {}
        for _, arrow in ipairs(reads[id] or {}) do
            local source = by_id[arrow.from]
            if not source.hidden and not visible_producer(source.id) then put(group, source.id) end
        end
        put(group, id)
        for _, arrow in ipairs(feeds[id] or {}) do
            if not by_id[arrow.to].hidden then put(group, arrow.to) end
        end
        section(nil, group)
    end
    for _, id in ipairs(ids) do
        local block = by_id[id]
        if block.kind ~= "text" then put(block.role == "want" and wants or loose, id) end
    end
    section("Other blocks", loose)
    section("Expected results", wants)

    -- Attach each note once, to its first documented block on the page.
    -- Unattached notes introduce the notebook in ID order.
    local positions, notes = {}, {}
    local position = 0
    for _, group in ipairs(sections) do
        for _, id in ipairs(group.blocks) do
            position = position + 1
            positions[id] = position
        end
    end
    for _, id in ipairs(ids) do
        if by_id[id].kind == "text" then
            local first
            for _, target in ipairs(annotations[id] or {}) do
                if positions[target] and (not first or positions[target] < positions[first]) then
                    first = target
                end
            end
            if first then add(notes, first, id) else table.insert(intro, id) end
        end
    end
    if #intro > 0 then table.insert(sections, 1, { blocks = intro }) end
    document.flow_order = {}
    for _, group in ipairs(sections) do
        local blocks = {}
        for _, id in ipairs(group.blocks) do
            for _, note in ipairs(notes[id] or {}) do table.insert(blocks, note) end
            table.insert(blocks, id)
        end
        group.blocks = blocks
        for _, id in ipairs(blocks) do table.insert(document.flow_order, id) end
    end
    document.flow_sections = sections
end

return M
