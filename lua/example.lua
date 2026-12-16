-- The sample canvas a new window opens with; app.lua builds it.
--
-- Each block is committed as its first revision. `inputs` connects earlier
-- tables to a Code block, where each one is read as `inputs.<name>`, the
-- name coming from the table's title (`Orders` -> `inputs.orders`).
-- `run = true` queues a run, so derived tables appear as soon as the window
-- opens; they are placed to the right of the Code block that writes them.
--
-- Table cells are written as a user would type them and typed on commit
-- (see src/content.rs). Coordinates are world units; one dot-grid step is
-- 24. Columns: input tables at x = 24, Code blocks at x = 396 (the 48-unit
-- gap leaves room for arrow labels), results at x = 876. Code lines stay
-- within 55 characters so they fit a 420-wide block. Prices are multiples
-- of 0.25 so totals print exactly.

return {
    -- A bridge on the example canvas: the Orders (have) table at the top and
    -- Expected line totals (want, paired explicitly) at the bottom, with one
    -- empty Code step between them. The frame holds the two tables as its
    -- members; the step is a bridge step, an ordinary Code block.
    bridge = {
        title = "Order line totals",
        members = { "orders", "expected" },
        want = "expected",
    },
    blocks = {
        {
            key = "welcome", kind = "text", title = "Start here",
            x = 24, y = 24, width = 348, height = 384,
            text = [[
This canvas turns tables into new tables with small Starlark programs.

- Tables on the left hold data; "have" marks data you already have.
- Code blocks in the middle read connected tables as inputs.<name>.
- Their results appear on the right as derived tables.
- A want table holds the result you expect. A derived table that matches one exactly makes both say VERIFIED.

Drag a title bar to move a block. Scroll or Space+drag to pan. Change the UI size at the bottom right, or with Ctrl+Plus and Ctrl+Minus.]],
        },
        {
            key = "cheatsheet", kind = "text", title = "Starlark in a Code block",
            x = 396, y = 24, width = 420, height = 384,
            text = [==[
Every Code block defines one function:

def transform(inputs):
    return table(columns=["a", "b"], rows=[[1, 2]])

- inputs.orders.rows: a list of rows; row["qty"] reads a cell.
- inputs.orders.columns: the column names, in order.
- inputs.orders.row_count(): the number of rows.

Return one table, or a dict of tables for several outputs:
    return {"large": table(...), "small": table(...)}

Cells are None, True or False, whole numbers, decimals or text. Each column of a result gets one type when it is stored.

Not allowed: recursion, while loops and load(). Loop over rows with for. A run never changes its inputs, and the same code and inputs always give the same result, so repeat runs come from a cache.]==],
        },
        {
            key = "try", kind = "text", title = "Try it",
            x = 876, y = 24, width = 372, height = 384,
            text = [[
- Edit Orders: press its pencil button, change a qty, then Ctrl+Enter. The Code blocks that read Orders turn "out of date", and Expected line totals loses its match until Line totals runs again.

- Change a Code block, then press Ctrl+Shift+Enter to commit and run it in one step.

- Fix the exercise at the bottom.

- Add a Code block (+ Code), tick a table under Inputs, and pick a starter from Snippets.

- While editing, Esc throws the draft away and keeps the committed version.]],
        },
        {
            key = "orders", kind = "table", role = "have", title = "Orders",
            x = 24, y = 432, width = 324, height = 216,
            columns = { "order_id", "customer", "sku", "qty", "unit_price" },
            rows = {
                { "1001", "Ana", "A-100", "4", "12.50" },
                { "1002", "Ana", "B-205", "1", "30.00" },
                { "1003", "Ben", "A-100", "2", "12.50" },
                { "1004", "Ben", "C-310", "3", "4.25" },
                { "1005", "Chen", "B-205", "2", "30.00" },
                { "1006", "Chen", "C-310", "10", "4.25" },
            },
        },
        {
            key = "line_totals", kind = "code", title = "Line totals",
            x = 396, y = 432, width = 420, height = 264,
            inputs = { "orders" }, run = true,
            source = [==[
def transform(inputs):
    rows = []
    for row in inputs.orders.rows:
        total = row["qty"] * row["unit_price"]
        rows.append([row["order_id"], row["sku"],
                     row["qty"], total])
    columns = ["order_id", "sku", "qty", "line_total"]
    return table(columns=columns, rows=rows)
]==],
        },
        {
            key = "expected", kind = "table", role = "want", title = "Expected line totals",
            x = 876, y = 676, width = 372, height = 216,
            columns = { "order_id", "sku", "qty", "line_total" },
            rows = {
                { "1001", "A-100", "4", "50.0" },
                { "1002", "B-205", "1", "30.0" },
                { "1003", "A-100", "2", "25.0" },
                { "1004", "C-310", "3", "12.75" },
                { "1005", "B-205", "2", "60.0" },
                { "1006", "C-310", "10", "42.5" },
            },
        },
        {
            key = "products", kind = "table", role = "have", title = "Products",
            x = 24, y = 916, width = 324, height = 168,
            columns = { "sku", "name", "category" },
            rows = {
                { "A-100", "Desk lamp", "Lighting" },
                { "B-205", "Office chair", "Furniture" },
                { "C-310", "Cable ties", "Supplies" },
            },
        },
        {
            key = "revenue", kind = "code", title = "Revenue by category",
            x = 396, y = 916, width = 420, height = 432,
            inputs = { "orders", "products" }, run = true,
            source = [==[
def transform(inputs):
    # Each product's category, by sku.
    category_of = {}
    for product in inputs.products.rows:
        sku = product["sku"]
        category_of[sku] = product["category"]

    # Add up revenue per category.
    revenue = {}
    for order in inputs.orders.rows:
        name = category_of.get(order["sku"], "Unknown")
        amount = order["qty"] * order["unit_price"]
        revenue[name] = revenue.get(name, 0) + amount

    rows = [[n, revenue[n]] for n in sorted(revenue)]
    columns = ["category", "revenue"]
    return table(columns=columns, rows=rows)
]==],
        },
        {
            key = "split", kind = "code", title = "Split by order size",
            x = 396, y = 1372, width = 420, height = 384,
            inputs = { "orders" }, run = true,
            source = [==[
def transform(inputs):
    orders = inputs.orders
    large = []
    small = []
    for row in orders.rows:
        values = [row[name] for name in orders.columns]
        if row["qty"] * row["unit_price"] >= 40:
            large.append(values)
        else:
            small.append(values)
    # A dict of tables makes one derived table per key.
    columns = orders.columns
    return {
        "large": table(columns=columns, rows=large),
        "small": table(columns=columns, rows=small),
    }
]==],
        },
        {
            key = "exercise", kind = "code", title = "Exercise: fix me",
            x = 396, y = 1780, width = 420, height = 360,
            inputs = { "orders" },
            source = [==[
def transform(inputs):
    # This fails on purpose: press Run to see why,
    # then fix the column name on line 6.
    rows = []
    for row in inputs.orders.rows:
        rows.append([row["customer"], row["quantity"]])
    columns = ["customer", "qty"]
    return table(columns=columns, rows=rows)
]==],
        },
    },
}
