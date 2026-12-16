-- Wording, highlighting and navigation for a typed table diff from the host.
local M = {}

local TYPE_NAMES = {
    string = "text", int = "integer", float = "decimal number", bool = "true/false", null = "empty",
}
local CONVERSIONS = {
    int = "Use int(value) for whole-number text such as `007` when the expected column is numeric.",
    float = "Use float(value) for numeric text or integer values when the expected column uses decimals.",
    string = "Use str(value) for text. If leading zeros are significant, preserve them from the input.",
    bool = "Return True or False. For text, compare it explicitly, for example value == \"true\".",
    null = "Return None for an empty cell.",
}

-- The same pair can feed a badge, bridge progress, suggestions and inspection.
-- Retain only the pairs used by the latest refresh. A navigation click
-- can reuse the same immutable diff without keeping old revisions alive.
local last_diffs = {}
function M.begin_refresh()
    local previous, current = last_diffs, {}
    last_diffs = current
    return function(want, actual)
        local key = want.head_sha256 .. ":" .. actual.head_sha256
        if not current[key] then
            current[key] = previous[key] or host.diff_tables(want.content.value, actual.content.value)
        end
        return current[key]
    end
end

local function indices(table_data)
    local result = {}
    for index, name in ipairs(table_data.columns) do result[name] = index - 1 end
    return result
end

local function mark(text, tone)
    return { text = text, tone = tone }
end

function M.describe(want, actual, diff, include_entries)
    local expected_data, actual_data = want.content.value, actual.content.value
    local expected_index, actual_index = indices(expected_data), indices(actual_data)
    local expected_marks, actual_marks = { columns = {}, cells = {} }, { columns = {}, cells = {} }
    local entries = {}
    local function add(description, expected, found, explanation, row, column)
        if not include_entries then return end
        table.insert(entries, { description = description, expected = expected, actual = found,
            explanation = explanation or "", row = row and row - 1 or nil,
            expected_column = expected_index[column], actual_column = actual_index[column] })
    end
    local function header(marks, index, text, tone)
        table.insert(marks.columns, { column = index, badge = mark(text, tone) })
    end
    local function cell(marks, index, row, hint, tone)
        table.insert(marks.cells, { column = index, row = row - 1, badge = mark(hint, tone) })
    end
    for _, column in ipairs(diff.missing_columns) do
        local text = "Missing from actual: " .. column
        add("Missing column: " .. column, "Present", "Missing", nil, nil, column)
        header(expected_marks, expected_index[column], text, "warn")
    end
    for _, column in ipairs(diff.extra_columns) do
        local text = "Extra in actual: " .. column
        add("Extra column: " .. column, "Not present", "Present", nil, nil, column)
        header(actual_marks, actual_index[column], text, "error")
    end
    if #diff.missing_columns > 0 then
        actual_marks.caption = "Missing columns: " .. table.concat(diff.missing_columns, ", ")
    end
    for _, item in ipairs(diff.type_mismatches) do
        local expected = TYPE_NAMES[item.expected] or item.expected
        local found = TYPE_NAMES[item.actual] or item.actual
        local summary = "Expected " .. expected .. " · Actual " .. found
        local guidance = "Values stored as different types can look alike. " .. (CONVERSIONS[item.expected] or "")
        add("Column type: " .. item.column, expected, found, guidance, nil, item.column)
        header(expected_marks, expected_index[item.column], summary .. "\n" .. guidance, "ok")
        header(actual_marks, actual_index[item.column], summary .. "\n" .. guidance, "error")
    end
    if diff.column_order_mismatch then
        add("Column order", table.concat(expected_data.columns, ", "), table.concat(actual_data.columns, ", "))
    end
    local common_rows = math.min(diff.expected_rows, diff.actual_rows)
    for _, difference in ipairs(diff.cell_differences) do
        if difference.row <= common_rows then
            local expected, found = difference.expected or "(missing)", difference.actual or "(missing)"
            local hint = "Expected: " .. expected .. "\nActual: " .. found
            cell(expected_marks, expected_index[difference.column], difference.row, hint, "ok")
            cell(actual_marks, actual_index[difference.column], difference.row, hint, "error")
        end
    end
    local function values(data, row)
        local result = {}
        for index, column in ipairs(data.columns) do
            local value = data.rows[row][index]
            table.insert(result, column .. ": " .. (value and value ~= "" and value or "(empty)"))
        end
        return #result > 0 and table.concat(result, ", ") or "(no columns)"
    end
    local function set_unpaired(marks, start, hint, tone)
        marks.unpaired = { start = start, badge = mark(hint, tone) }
    end
    if diff.expected_rows > diff.actual_rows then
        set_unpaired(expected_marks, common_rows, "Missing row from actual", "warn")
        set_unpaired(actual_marks, common_rows, "Missing row from actual", "error")
        local summary = diff.expected_rows == common_rows + 1 and ("Missing row " .. diff.expected_rows)
            or string.format("Missing rows %d–%d", common_rows + 1, diff.expected_rows)
        actual_marks.caption = actual_marks.caption and (actual_marks.caption .. " · " .. summary) or summary
    elseif diff.actual_rows > diff.expected_rows then
        set_unpaired(expected_marks, common_rows, "Extra row in actual", "warn")
        set_unpaired(actual_marks, common_rows, "Extra row in actual", "error")
    end
    if include_entries then
        for _, difference in ipairs(diff.cell_differences) do
            if difference.row <= common_rows then
                add("Row " .. difference.row .. " · " .. difference.column,
                    difference.expected or "(missing)", difference.actual or "(missing)", nil,
                    difference.row, difference.column)
            end
        end
        for row = common_rows + 1, math.max(diff.expected_rows, diff.actual_rows) do
            if row <= diff.expected_rows then
                add("Missing row: " .. row, values(expected_data, row), "(missing)", nil, row)
            else
                add("Extra row: " .. row, "(missing)", values(actual_data, row), nil, row)
            end
        end
    end
    return { entries = entries, expected = expected_marks, actual = actual_marks }
end

function M.navigate(state, action, available)
    if action == "open" and available then
        state.diff_open, state.diff_index = true, 1
    elseif action == "close" then
        state.diff_open = false
    elseif state.diff_open and action == "next" then
        state.diff_index = (state.diff_index or 1) + 1
    elseif state.diff_open and action == "previous" then
        state.diff_index = (state.diff_index or 1) - 1
    end
end

function M.view(want, actual, description, selection)
    local entries = description.entries
    if #entries == 0 then return nil end
    local index = math.max(1, math.min(selection or 1, #entries))
    local entry = entries[index]
    return {
        position = string.format("Difference %d of %d", index, #entries),
        description = entry.description, expected = entry.expected, actual = entry.actual,
        explanation = entry.explanation, has_multiple = #entries > 1,
        can_previous = index > 1, can_next = index < #entries,
        expected_id = want.id, actual_id = actual.id,
        expected_marks = description.expected, actual_marks = description.actual,
        row = entry.row, expected_column = entry.expected_column, actual_column = entry.actual_column,
        revision = want.head_sha256 .. ":" .. actual.head_sha256,
    }, index
end

return M
