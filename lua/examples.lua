-- Example frames: one scenario's have tables, want tables and notes, held
-- in a frame drawn behind them. Membership is stored explicitly (block
-- ids), never inferred from geometry. Frames hold data, not code: the
-- members are ordinary blocks and nothing new is hashed.
return function(document, blocks)
    local find_block, new_block = blocks.find_block, blocks.new_block
    -- Frame geometry: room for a title bar plus a two-lane body.
    local LANE_GAP, PAD, TITLE = 24, 24, 34

    local function next_id()
        local id = "example-" .. (document.next_example_id or 1)
        document.next_example_id = (document.next_example_id or 1) + 1
        return id
    end

    local function find(id)
        for _, example in ipairs(document.examples) do
            if example.id == id then
                return example
            end
        end
        return nil
    end

    local function member_ids(example)
        local present = {}
        for _, block in ipairs(document.blocks) do
            present[block.id] = true
        end
        local ids = {}
        for _, id in ipairs(example.members) do
            if present[id] then
                table.insert(ids, id)
            end
        end
        example.members = ids
        return ids
    end

    -- Where the next frame goes: below everything on the canvas.
    local function next_frame_position()
        local bottom = 24
        for _, block in ipairs(document.blocks) do
            bottom = math.max(bottom, block.y + block.height)
        end
        for _, example in ipairs(document.examples) do
            bottom = math.max(bottom, example.y + example.height)
        end
        return 24, bottom + 48
    end

    local function blank_table()
        return { kind = "table", value = { columns = { "column_1" }, rows = { { "" } } } }
    end

    -- New example: one empty have table, one empty want table and a note,
    -- all inside a fresh frame. The note explains the two lanes.
    local function create_new()
        local x, y = next_frame_position()
        local example = {
            id = next_id(),
            title = "Example " .. (#document.examples + 1),
            x = x, y = y, width = 900, height = 420,
            members = {}, compare = "exact",
        }
        local title_bar = example.y + TITLE
        local note = new_block("text", "note", example.x + PAD, title_bar + PAD, {
            kind = "text",
            value = "Describe this example: the starting data on the left, the result you expect on the right.",
        }, { title = "About this example", width = 180, height = 140 })
        local have = new_block("table", "have", example.x + PAD + 200, title_bar + PAD,
            blank_table(), { title = "Have", width = 300, height = 180 })
        local want = new_block("table", "want", have.x + have.width + LANE_GAP, title_bar + PAD,
            blank_table(), { title = "Want", width = 300, height = 180 })
        example.members = { note.id, have.id, want.id }
        example.height = math.max(example.height,
            (title_bar + PAD + note.height) - example.y + PAD)
        example.width = math.max(example.width,
            (want.x + want.width) - example.x + PAD)
        table.insert(document.examples, example)
        document.notice = "Example created: fill in its Have and Want tables, then connect Code to it."
        return example
    end

    -- Make an example from a set of blocks (tables and notes). Tables
    -- without a role get `have`; the frame wraps their bounds with padding.
    -- With `ask`, tables whose role is still the default `input` are left
    -- for the person to name (`have` or `want`), and `document.role_question`
    -- lists them so the view can ask. The frame is created either way.
    local function make_from_ids(ids, ask)
        local members, tables = {}, {}
        for _, id in ipairs(ids or {}) do
            local block = find_block(id)
            if block and block.kind ~= "code" then
                table.insert(members, block)
                if block.kind == "table" then
                    table.insert(tables, block)
                end
            end
        end
        if #tables == 0 then
            document.notice = "To make an example, pick at least one table."
            return nil
        end
        local min_x, min_y, max_x, max_y
        for _, block in ipairs(members) do
            min_x = math.min(min_x or block.x, block.x)
            min_y = math.min(min_y or block.y, block.y)
            max_x = math.max(max_x or (block.x + block.width), block.x + block.width)
            max_y = math.max(max_y or (block.y + block.height), block.y + block.height)
        end
        if min_x == nil then
            return nil
        end
        local example = {
            id = next_id(),
            title = "Example " .. (#document.examples + 1),
            x = min_x - PAD, y = min_y - TITLE - PAD,
            width = (max_x - min_x) + PAD * 2,
            height = (max_y - min_y) + TITLE + PAD * 2,
            members = {}, compare = "exact",
        }
        local unroled = {}
        for _, block in ipairs(members) do
            table.insert(example.members, block.id)
            if block.kind == "table" then
                if block.role == "input" or block.role == "note" then
                    if ask then
                        table.insert(unroled, block.id)
                    else
                        block.role = "have"
                    end
                end
            end
        end
        table.insert(document.examples, example)
        if ask and #unroled > 0 then
            document.role_question = { example_id = example.id, table_ids = unroled }
            document.notice = "Example created. Pick a role (have or want) for each table."
        else
            document.role_question = nil
            document.notice = "Example created from " .. #members .. " block(s)."
        end
        return example
    end

    -- An Example frame around an explicit set of existing blocks, with a
    -- title and the frame wrapped around their bounds. Roles stay as they
    -- are: the sample canvas uses this for its bridge.
    local function create_from_members(title, ids)
        local members = {}
        for _, id in ipairs(ids or {}) do
            local block = find_block(id)
            if block and block.kind ~= "code" then
                table.insert(members, block)
            end
        end
        if #members == 0 then
            return nil
        end
        local min_x, min_y, max_x, max_y
        for _, block in ipairs(members) do
            min_x = math.min(min_x or block.x, block.x)
            min_y = math.min(min_y or block.y, block.y)
            max_x = math.max(max_x or (block.x + block.width), block.x + block.width)
            max_y = math.max(max_y or (block.y + block.height), block.y + block.height)
        end
        local example = {
            id = next_id(),
            title = title or ("Example " .. (#document.examples + 1)),
            x = min_x - PAD, y = min_y - TITLE - PAD,
            width = (max_x - min_x) + PAD * 2,
            height = (max_y - min_y) + TITLE + PAD * 2,
            members = {}, compare = "exact",
        }
        for _, block in ipairs(members) do
            table.insert(example.members, block.id)
        end
        table.insert(document.examples, example)
        return example
    end

    -- Move an Example frame; its members move with it. The frame is a group,
    -- not a region: roles never change when a block is dragged out.
    local function move(id, dx, dy)
        local example = find(id)
        if not example then return false end
        example.x = example.x + dx
        example.y = example.y + dy
        for _, member in ipairs(example.members) do
            local block = find_block(member)
            if block then
                block.x = block.x + dx
                block.y = block.y + dy
            end
        end
        return true
    end

    local function remove(id)
        for index, example in ipairs(document.examples) do
            if example.id == id then
                table.remove(document.examples, index)
                document.notice = "Example frame deleted. Its tables were kept."
                return true
            end
        end
        return false
    end

    -- Drop members that were deleted (delete_block removes blocks directly).
    local function prune()
        for _, example in ipairs(document.examples) do
            member_ids(example)
        end
    end

    -- What the view shows: the frame label and how many members it has.
    local function refresh()
        prune()
        -- A role question is for tables that still have the default role.
        local question = document.role_question
        if question then
            local remaining = {}
            for _, id in ipairs(question.table_ids or {}) do
                local block = find_block(id)
                if block and block.kind == "table" and block.role == "input" then
                    table.insert(remaining, id)
                end
            end
            question.table_ids = remaining
            if #remaining == 0 then
                document.role_question = nil
            end
        end
        for _, example in ipairs(document.examples) do
            example.label = "Example · " .. example.title
            local has_have, has_want = false, false
            for _, id in ipairs(example.members) do
                local block = find_block(id)
                if block then
                    if block.role == "have" then has_have = true end
                    if block.role == "want" then has_want = true end
                end
            end
            example.hints = {}
            if not has_have then table.insert(example.hints, "Add a have table") end
            if not has_want then table.insert(example.hints, "Add a want table") end
        end
    end

    -- Manifest export: members by UUID so membership survives reloads.
    local function export()
        local list = {}
        for _, example in ipairs(document.examples) do
            local members = {}
            for _, id in ipairs(example.members) do
                local block = find_block(id)
                if block then
                    table.insert(members, block.uuid)
                end
            end
            table.insert(list, {
                id = example.id, title = example.title,
                x = example.x, y = example.y, width = example.width, height = example.height,
                members = members, compare = example.compare or "exact",
            })
        end
        return list
    end

    -- Manifest import: members arrive as UUIDs, resolve them to block ids.
    local function restore(saved_rows, id_by_uuid)
        document.examples = {}
        document.next_example_id = 1
        for _, entry in ipairs(saved_rows or {}) do
            local members = {}
            for _, uuid in ipairs(entry.members or {}) do
                local id = id_by_uuid[uuid]
                if id then
                    table.insert(members, id)
                end
            end
            table.insert(document.examples, {
                id = entry.id, title = entry.title or "",
                x = entry.x, y = entry.y, width = entry.width, height = entry.height,
                members = members, compare = entry.compare or "exact",
            })
            local number = tonumber(tostring(entry.id):match("(%d+)$") or "")
            if number then
                document.next_example_id = math.max(document.next_example_id, number + 1)
            end
        end
    end

    return {
        find = find,
        create_new = create_new,
        make_from_ids = make_from_ids,
        create_from_members = create_from_members,
        move = move,
        remove = remove,
        prune = prune,
        refresh = refresh,
        export = export,
        restore = restore,
    }
end
