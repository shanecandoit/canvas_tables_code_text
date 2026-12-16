-- Starter programs for the Code block Snippets menu.
--
-- A starter fills in the tables connected to the block (in the order they
-- were connected) and picks sensible columns, so it runs as soon as it is
-- committed. With nothing suitable connected it uses example names and a
-- comment says what to change. Starters use plain `for` loops, because
-- Code blocks may not recurse or use `while`.
--
-- build(id, context) takes { inputs = { { binding, columns, rows } } },
-- where rows hold cells as the strings a table block shows.

local M = {}

-- Stand-ins used when the block has too few usable inputs.
local PLACEHOLDERS = {
    {
        binding = "orders",
        columns = { "order_id", "customer", "sku", "qty", "unit_price" },
        rows = { { "1001", "Ana", "A-100", "4", "12.50" } },
    },
    {
        binding = "products",
        columns = { "sku", "name", "category" },
        rows = { { "A-100", "Desk lamp", "Lighting" } },
    },
}

-- A Starlark string literal.
local function quote(text)
    local escaped = text:gsub("\\", "\\\\"):gsub('"', '\\"'):gsub("\n", "\\n")
    return '"' .. escaped .. '"'
end

-- Like src/content.rs: a cell is a number unless it is empty or spelled
-- like a code with a leading zero (`007`).
local function is_number(cell)
    return tonumber(cell) ~= nil and not cell:match("^[-+]?0%d")
end

local function is_numeric_column(input, index)
    local any = false
    for _, row in ipairs(input.rows) do
        local cell = row[index]
        if cell ~= nil and cell ~= "" then
            if not is_number(cell) then
                return false
            end
            any = true
        end
    end
    return any
end

-- Split an input's columns into numbers and the rest.
local function describe(input, placeholder)
    local described = {
        binding = input.binding, columns = input.columns, rows = input.rows,
        numbers = {}, texts = {}, placeholder = placeholder,
    }
    for index, name in ipairs(input.columns) do
        if is_numeric_column(input, index) then
            table.insert(described.numbers, name)
        else
            table.insert(described.texts, name)
        end
    end
    return described
end

-- The first `count` connected inputs that have columns, topped up with
-- placeholders.
local function pick_inputs(context, count)
    local picked, used = {}, {}
    for _, input in ipairs(context.inputs) do
        if #picked < count and #input.columns > 0 then
            table.insert(picked, describe(input, false))
            used[input.binding] = true
        end
    end
    for _, placeholder in ipairs(PLACEHOLDERS) do
        if #picked < count and not used[placeholder.binding] then
            table.insert(picked, describe(placeholder, true))
        end
    end
    return picked
end

-- The middle value of a number column, so a test keeps about half the rows.
local function middle_value(input, column)
    local index
    for position, name in ipairs(input.columns) do
        if name == column then
            index = position
        end
    end
    local values = {}
    for _, row in ipairs(input.rows) do
        local number = tonumber(row[index] or "")
        if number then
            table.insert(values, number)
        end
    end
    if #values == 0 then
        return "0"
    end
    table.sort(values)
    return tostring(values[(#values + 1) // 2])
end

-- A column name not already in `columns`.
local function new_column_name(columns, wanted)
    local taken = {}
    for _, name in ipairs(columns) do
        taken[name] = true
    end
    local name = wanted
    while taken[name] do
        name = name .. "_new"
    end
    return name
end

local function placeholder_note(inputs, what)
    for _, input in ipairs(inputs) do
        if input.placeholder then
            return {
                "# Example names: tick " .. what .. " under Inputs, then change",
                "# the `inputs.` names and column names below to match.",
            }
        end
    end
    return {}
end

-- Join lines and lists of lines into a program.
local function program(parts)
    local lines = {}
    for _, part in ipairs(parts) do
        if type(part) == "table" then
            for _, line in ipairs(part) do
                table.insert(lines, line)
            end
        else
            table.insert(lines, part)
        end
    end
    return table.concat(lines, "\n") .. "\n"
end

-- `row["qty"] != None and row["qty"] >= 4`, or a not-empty test when the
-- table has no number column.
local function row_test(input)
    local column = input.numbers[1]
    if column then
        return string.format("row[%s] != None and row[%s] >= %s",
            quote(column), quote(column), middle_value(input, column))
    end
    return string.format("row[%s] != None", quote(input.columns[1]))
end

local STARTERS = {
    {
        id = "filter",
        name = "Keep matching rows",
        hint = "Keep the rows where a number column is at least its middle value",
        build = function(context)
            local input = pick_inputs(context, 1)[1]
            return program {
                placeholder_note({ input }, "a table"),
                "def transform(inputs):",
                "    source = inputs." .. input.binding,
                "    rows = []",
                "    for row in source.rows:",
                "        if " .. row_test(input) .. ":",
                "            rows.append([row[name] for name in source.columns])",
                "    return table(columns=source.columns, rows=rows)",
            }
        end,
    },
    {
        id = "compute",
        name = "Add a computed column",
        hint = "Copy every row and add a column worked out from the others",
        build = function(context)
            local input = pick_inputs(context, 1)[1]
            local a, b = input.numbers[1], input.numbers[2]
            local compute, name
            if a and b then
                compute = {
                    string.format("        if row[%s] != None and row[%s] != None:", quote(a), quote(b)),
                    string.format("            value = row[%s] * row[%s]", quote(a), quote(b)),
                }
                name = a .. "_x_" .. b
            elseif a then
                compute = {
                    string.format("        if row[%s] != None:", quote(a)),
                    string.format("            value = row[%s] * 2", quote(a)),
                }
                name = a .. "_x2"
            else
                local first = input.columns[1]
                compute = { string.format("        value = len(str(row[%s]))", quote(first)) }
                name = first .. "_length"
            end
            name = new_column_name(input.columns, name)
            return program {
                placeholder_note({ input }, "a table"),
                "def transform(inputs):",
                "    source = inputs." .. input.binding,
                "    rows = []",
                "    for row in source.rows:",
                "        value = None",
                compute,
                "        rows.append([row[name] for name in source.columns] + [value])",
                "    return table(columns=source.columns + [" .. quote(name) .. "], rows=rows)",
            }
        end,
    },
    {
        id = "group",
        name = "Group and sum",
        hint = "One row per value of a text column, adding up a number column",
        build = function(context)
            local input = pick_inputs(context, 1)[1]
            local key = input.texts[1] or input.columns[1]
            local amount = input.numbers[1]
            if amount == key then
                amount = input.numbers[2]
            end
            local skip, add, total
            if amount then
                skip = string.format("        if key == None or row[%s] == None:", quote(amount))
                add = string.format("row[%s]", quote(amount))
                total = amount
            else
                skip = "        if key == None:"
                add = "1"
                total = "count"
            end
            total = new_column_name({ key }, total)
            return program {
                placeholder_note({ input }, "a table"),
                "def transform(inputs):",
                "    totals = {}",
                "    for row in inputs." .. input.binding .. ".rows:",
                "        key = row[" .. quote(key) .. "]",
                skip,
                "            continue",
                "        totals[key] = totals.get(key, 0) + " .. add,
                "    rows = [[key, totals[key]] for key in sorted(totals)]",
                "    return table(columns=[" .. quote(key) .. ", " .. quote(total) .. "], rows=rows)",
            }
        end,
    },
    {
        id = "join",
        name = "Join two tables",
        hint = "Add columns from a second table to the rows whose key matches",
        build = function(context)
            local picked = pick_inputs(context, 2)
            local left, right = picked[1], picked[2]
            local left_key, right_key
            for _, name in ipairs(left.columns) do
                for _, other in ipairs(right.columns) do
                    if not left_key and name == other then
                        left_key, right_key = name, other
                    end
                end
            end
            local note = {}
            if not left_key then
                left_key, right_key = left.columns[1], right.columns[1]
                note = { "# These tables share no column name: pick the two key columns." }
            end
            return program {
                placeholder_note(picked, "two tables"),
                note,
                "def transform(inputs):",
                "    left = inputs." .. left.binding,
                "    right = inputs." .. right.binding,
                "    # Rows of the right table, looked up by their key.",
                "    by_key = {}",
                "    for row in right.rows:",
                "        by_key[row[" .. quote(right_key) .. "]] = row",
                "    extra = [name for name in right.columns if name not in left.columns]",
                "    rows = []",
                "    for row in left.rows:",
                "        partner = by_key.get(row[" .. quote(left_key) .. "])",
                "        if partner == None:",
                "            continue  # no partner, so the row is left out",
                "        rows.append([row[name] for name in left.columns] + [partner[name] for name in extra])",
                "    return table(columns=left.columns + extra, rows=rows)",
            }
        end,
    },
    {
        id = "split",
        name = "Split into two tables",
        hint = "Return a dict of tables: each key becomes its own derived table",
        build = function(context)
            local input = pick_inputs(context, 1)[1]
            local yes, no = "high", "low"
            if not input.numbers[1] then
                yes, no = "filled", "empty"
            end
            return program {
                placeholder_note({ input }, "a table"),
                "def transform(inputs):",
                "    source = inputs." .. input.binding,
                "    " .. yes .. " = []",
                "    " .. no .. " = []",
                "    for row in source.rows:",
                "        values = [row[name] for name in source.columns]",
                "        if " .. row_test(input) .. ":",
                "            " .. yes .. ".append(values)",
                "        else:",
                "            " .. no .. ".append(values)",
                "    # A dict of tables makes one derived table per key.",
                "    return {",
                "        " .. quote(yes) .. ": table(columns=source.columns, rows=" .. yes .. "),",
                "        " .. quote(no) .. ": table(columns=source.columns, rows=" .. no .. "),",
                "    }",
            }
        end,
    },
}

-- The menu entries: { id, name, hint }.
function M.menu()
    local entries = {}
    for _, starter in ipairs(STARTERS) do
        table.insert(entries, { id = starter.id, name = starter.name, hint = starter.hint })
    end
    return entries
end

-- The source of starter `id` for a Code block, or nil and a reason.
function M.build(id, context)
    for _, starter in ipairs(STARTERS) do
        if starter.id == id then
            return starter.build(context)
        end
    end
    return nil, "No starter called '" .. tostring(id) .. "'."
end

return M
