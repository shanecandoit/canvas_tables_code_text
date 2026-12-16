-- The scripted `--demo` scenario (`cargo run -- --demo`).
--
-- The app opens the example canvas in a temporary folder, applies each
-- step's messages `at_ms` milliseconds after start through the same path
-- as real UI events, and closes shortly after the last step. Screenshots
-- go to `screenshots/` in the folder the app was launched from.
--
-- Message tables use the same `type` names and fields as the messages
-- Rust sends to app.lua; src/lua.rs (`DemoMessage`) lists the ones allowed.

-- The example canvas numbers its blocks in order, so look IDs up by key.
local id = {}
for index, item in ipairs(require("example").blocks) do
    id[item.key] = index
end

local fixed_exercise = [==[
def transform(inputs):
    # Fixed by the demo: the column is called qty.
    rows = []
    for row in inputs.orders.rows:
        rows.append([row["customer"], row["qty"]])
    columns = ["customer", "qty"]
    return table(columns=columns, rows=rows)
]==]

return {
    steps = {
        -- The example's runs start on the first frame.
        { at_ms = 1500, messages = { { type = "screenshot" } } },

        -- The exercise fails until its column name is fixed.
        { at_ms = 2000, messages = { { type = "run_code", id = id.exercise } } },
        { at_ms = 3000, messages = { { type = "screenshot" } } },
        {
            at_ms = 3500,
            messages = {
                { type = "begin_edit", id = id.exercise },
                { type = "set_draft", id = id.exercise, source = fixed_exercise },
                { type = "commit_edit", id = id.exercise },
                { type = "run_code", id = id.exercise },
            },
        },
        { at_ms = 4500, messages = { { type = "screenshot" } } },

        -- The same document in Flow view, then a larger UI scale.
        { at_ms = 5000, messages = { { type = "set_flow_mode", enabled = true } } },
        { at_ms = 6000, messages = { { type = "screenshot" } } },
        {
            at_ms = 6500,
            messages = {
                { type = "set_flow_mode", enabled = false },
                { type = "scale_ui", step = 1 },
            },
        },
        { at_ms = 7500, messages = { { type = "screenshot" } } },
    },
}
