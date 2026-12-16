# Canvas Blocks

A local-first desktop app for building small data pipelines on a canvas.
Blocks hold notes, tables or Starlark code; arrows feed tables into code and
code into new tables. Every commit is an immutable, content-hashed revision,
so a result can be checked byte-for-byte against an expected ("want") table.

Built with Rust (`eframe`/`egui` 0.29), an embedded Lua 5.4 state engine
(`mlua`) and a sandboxed Starlark runtime (`starlark-rust`).

- [spec.md](spec.md): design and data formats
- [tasks.md](tasks.md): what is done and what is next
- [user-guide.html](user-guide.html): guide for people using the app
- [docs/Home.md](docs/Home.md): Obsidian-style architecture notes (component and feature pages)

## Run

```sh
make run        # or: cargo run
```

The **current directory is the workspace**: the app reads and writes
`.canvas.yaml` and `.objects/` there. A folder without a `.canvas.yaml`
opens the example canvas. To start a separate canvas, launch the app from
another folder (`cd ~/my-canvas && cargo run --manifest-path …/Cargo.toml`).

`make all` formats, tests, lints, checks, and builds the debug binary, then
starts a release build in the background. Check `target/release-build.log`
for its progress or errors; `make all` does not report its eventual result.
Run `make release` to build the release binary in the foreground and receive
its exit status. Other targets: `make build`, `make check`, `make clippy`,
`make fmt`, `make test`, `make clean`.

Release builds omit native symbol metadata to reduce binary size. To retain
symbols for native debugging, run `CARGO_PROFILE_RELEASE_STRIP=none cargo build --release`.

## The example canvas

In a new workspace, the window opens on a sample canvas (`lua/example.lua`):
an Orders and a Products table, three Code blocks that run as soon as the window opens
(line totals, revenue by category with a join, and a split into two
tables), a want table that the line totals match exactly (`✓ VERIFIED`),
and an exercise that fails until you fix a column name. Notes on the canvas
explain the Starlark rules and what to try. **File → Load example** brings it
back at any time (after confirming).

## A first pipeline in five steps

1. Drop a CSV, TSV or JSON file on the canvas, or press `+ Table` and type
   cells. The file name or title becomes the input name (`Orders` →
   `inputs.orders`).
2. Press `+ Code`. Under **Inputs**, tick the table.
3. Pick a starter from **Snippets**, or write `def transform(inputs):`.
4. Press `Ctrl+Enter` to commit, then **▶ Run** (or `Ctrl+Shift+Enter` to
   do both). The result appears in a derived table to the right.
5. To check the result, add a table with the rows you expect and give it
   the `want` role. When the derived table matches exactly, both show
   `✓ VERIFIED`. (There is no role picker yet: roles are set in
   `.canvas.yaml`, see [Have/Want](#havewant-checks).)

## Controls

| Action | How |
| --- | --- |
| Add a block | `+ Text`, `+ Code`, `+ Table` in the toolbar |
| Import a table | Drop a `.csv`, `.tsv` or `.json` file on the canvas |
| Edit / commit / discard | `✏` button / `Ctrl+Enter` / `Esc` |
| Commit and run | `Ctrl+Shift+Enter` while editing a Code block |
| Run | **▶ Run** in the Code block footer |
| Move a block | Drag its title bar |
| Resize | Drag the grip at the bottom-right corner |
| Pan | Drag the blue `(0, 0)` origin, middle-drag, `Space` + drag, or scroll |
| Fit everything | **Fit all**; click a compact block or **Actual size** to return |
| Switch view | **Canvas** (free placement) or **Flow** (dependency order) |
| Delete / undo | `×`, confirm; then **Undo delete** or `Cmd+Z` / `Ctrl+Z` |
| UI size | `− 100% +` at the bottom right, `Ctrl+Plus`, `Ctrl+Minus`, `Ctrl+0` |
| Screenshot | **File → Screenshot** (saved to `screenshots/`) |

On macOS, commit and run use `Ctrl`, not `Cmd`; undo uses `Cmd`. Mouse-wheel
zoom is not available yet; **Fit all** changes the zoom.

Details:

- **Off-screen blocks:** faint arrows at the canvas edge point toward them.
  Blocks may sit anywhere, including across `(0, 0)`.
- **Flow view** shows the same blocks in dependency order with the same
  editing and Run controls, and never changes their canvas positions. Hover
  a connection to highlight its endpoints and see its binding.
- **Tables:** use `+ row` and `+ column` while editing. On commit, each
  column gets one type: empty is null, then `true`/`false`, whole numbers,
  decimals, otherwise text. Codes like `007` stay text.
- **Commits:** each one saves an immutable revision under `.objects/` and
  shows its short hash in the title bar. Committing unchanged content writes
  nothing. A failed commit (such as a duplicate column name) keeps the draft
  and says why.
- **Undo** restores deleted blocks and their connections during the current
  session only, and only while no block is being edited.

## Writing Starlark

```python
def transform(inputs):
    rows = []
    for row in inputs.orders.rows:          # each row is a dict
        rows.append([row["sku"], row["qty"] * row["unit_price"]])
    return table(columns=["sku", "total"], rows=rows)
```

- `inputs.<name>.rows` is a list of dicts, `.columns` the column names in
  order, `.row_count()` the number of rows.
- `table(columns=..., rows=...)` builds a result; rows may be lists or dicts.
- Return one table (output `result`, shown in a derived table titled like the
  Code block) or a dict of tables (`{"large": ..., "small": ...}`), one
  derived table per key.
- Runs are hermetic and deterministic: no files, network, clock or
  randomness. Recursion, `while` and `load()` are rejected before running.
  Each run is limited to 500,000 steps, 64 MB of heap and 64 nested calls.
- The same code with the same inputs is served from a cache (`✓ cached`).
- Only committed code and tables are run; drafts never feed other blocks.
- Errors point at the line in your Code block (`transform.star:LINE:COL`).
- The status line marks results **out of date** when the code or an input
  changes; run again to refresh.

## Have/Want checks

Tables have a role: `have` (data you start from), `want` (the result you
expect), `derived` (made by a run), `input` (the default for new tables) or
`note`. When a derived table has exactly the same columns, types and rows as a
want table, their hashes are equal and both show `✓ VERIFIED`; hover the
badge to see which table matches. Row order, column order and number types
all count: `4` and `"4"` differ.

Today roles are set by the example canvas or by editing `role:` in
`.canvas.yaml`; a mismatch shows "no match yet" without a diff. A role picker,
Example frames that pair want tables with results, and cell diffs are next
(see the HaveWantContract section of [tasks.md](tasks.md)).

## Workspace files

```text
my-canvas/
  .canvas.yaml              # layout, roles, wiring, head hashes (human-readable)
  .objects/sha256/ab/…json  # immutable revisions, one file per hash, read-only
  logs/watchdog.log         # slow-frame warnings and stuck-frame reports
  screenshots/              # File → Screenshot
```

- `.canvas.yaml` is saved in the background shortly after each change, after
  the objects it points to are written. It can be edited by hand while the
  app is closed; on load it is checked (version, IDs, hashes, geometry,
  arrows, object kinds) and errors name the problem.
- Objects in `.objects/` are never modified. Deleting a block leaves its
  objects in place. Commit `.objects/` together with `.canvas.yaml` if you
  keep a canvas in Git.

## Architecture

The document follows an Elm-style cycle: views render a read-only snapshot
and emit typed messages (`Msg` in `src/app.rs`); Lua applies the messages to
the document, commits drafts and queues runs; Rust performs storage and
worker effects, then sends run results back as messages. Idle frames reuse
the last snapshot. Table edits send cell or column changes rather than a copy
of the whole draft, and tables render only visible rows.

The rule for new code: **app logic goes in Lua** (what a control does, what a
label says, which status to show); Rust hashes, stores, types tables, runs
Starlark and draws.

- `src/app.rs`: app shell, the `Msg` enum, the Rust render snapshot;
  `eframe::App::update` renders, batches messages into Lua and refreshes the
  snapshot after changes.
- `src/view.rs`: toolbar, File menu, UI scale controls and status area; the
  toolbar is on a layer above the blocks.
- `src/canvas.rs`: canvas view, camera transforms, grid, gestures and block
  rendering. It emits messages and owns no document state.
- `src/flow.rs`: Flow view: cards in Lua's dependency order, connections in
  the gaps and a gutter for long edges.
- `src/lua.rs` + `lua/`: Lua VM and reducer. `app.lua` routes messages and
  computes view labels (`refresh_view`), `blocks.lua` manages blocks,
  `dataflow.lua` connections, runs and status, `example.lua` and
  `snippets.lua` the sample canvas and starters. All are embedded in the
  binary.
- `src/workspace.rs`: ties the Lua document to the object store and the
  Starlark workers; `Start::Example` / `Start::Blank`.
- `src/store.rs`: commits: hashes on the caller's thread, writes files on a
  background writer thread, caches recent objects.
- `src/content.rs`: editable content to canonical payloads, including the
  table typing rules shared by user tables and Starlark results.
- `src/import.rs`: CSV, TSV and JSON table import.
- `src/runtime.rs`: sandboxed Starlark on worker threads, execution cache,
  output commits.
- `src/starlark_rules.rs`: rejects recursion, `while` and `load()` before
  running.
- `src/canonical.rs`: RFC 8785 canonical JSON and SHA-256.
- `src/cas.rs`: content-addressed storage (`.objects/sha256/`).
- `src/manifest.rs`: `.canvas.yaml` schema, validation and atomic save.
- `src/graph.rs`: typed connections, cycle checks, input binding names,
  longest-path ranks.
- `src/table_diff.rs`: Have/Want hash check and structured table diff (not
  yet shown in the UI).
- `src/watchdog.rs`: frame watchdog.
- `src/fonts.rs`: bundled fonts (`fonts/`).
- `src/lib.rs` / `src/main.rs`: library modules and the entry point.

## Tests and performance checks

`cargo test` runs unit and workspace tests. Tests start from a blank canvas
and build what they need; separate tests run every sample and starter
snippet, and check that every symbol drawn in the UI exists in the bundled
fonts.

Run the opt-in 10,000-row stress test in an optimized build:

```sh
cargo test --release stress_large_table -- --ignored --nocapture
```

It reports draft transfer, commit, snapshot, cell editing and rendering times,
and checks that rendering stays limited to visible rows. To enforce a limit
on the measured phases and estimated frames, set for example
`CANVAS_STRESS_BUDGET_MS=50` before the command. Results depend on the machine;
the default test run skips this measurement.

## Watchdog

Slow frames are reported to stderr and `logs/watchdog.log` with the time
spent in each phase. The watchdog warns after 50 ms and, if a frame is stuck
for 2 seconds, writes a report (recent messages, block counts, runs in
flight) and exits with an error. Set `CANVAS_WATCHDOG_WARN_MS` and
`CANVAS_WATCHDOG_STUCK_MS` to change the thresholds.
