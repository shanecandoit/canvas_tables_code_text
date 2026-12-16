-- Block construction, editing, and placement.
return function(document, set_run)
    local DEFAULT_ROLES = { text = "note", code = "transform", table = "input" }
    local DEFAULT_SIZES = {
        text = { width = 340, height = 220 },
        code = { width = 420, height = 280 },
        table = { width = 372, height = 220 },
    }
    local GRID = 24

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

    return {
        find_block = find_block,
        find_block_by_uuid = find_block_by_uuid,
        commit_content = commit_content,
        new_block = new_block,
        add_block = add_block,
        align_blocks = align_blocks,
        begin_edit = begin_edit,
    }
end
