# Canvas Text Boxes

Basic `egui`/`eframe` app with movable, editable text boxes on a dotted canvas.

## Run

```sh
make run        # or: cargo run
```

`make all` formats, tests, lints, checks, and builds the debug binary, then
starts a release build in the background. Check `target/release-build.log`
for its progress or errors; `make all` does not report its eventual result.
Run `make release` to build the release binary in the foreground and receive
its exit status. Other targets: `make build`, `make check`, `make clippy`,
`make fmt`, `make test`, `make clean`.

## The example canvas

In a new workspace, the window opens on a sample canvas (`lua/example.lua`):
an Orders and a Products table, three Code blocks that run as soon as the window opens
(line totals, revenue by category with a join, and a split into two
tables), a want table that the line totals match exactly (`✓ VERIFIED`),
and an exercise that fails until you fix a column name. Notes on the canvas
explain the Starlark rules and what to try.

## Controls

- **Add blocks:** use `+ Text`, `+ Code`, or `+ Table` in the toolbar
- **Views:** use **Canvas** for free placement or **Flow** for a scrollable,
  dependency-ordered stack. Flow keeps the same blocks, editing and Run
  controls without changing their canvas positions. Hover a connection to
  highlight its endpoints and see its binding; long connections use a gutter
- **Fit all:** fit the freeform canvas into the window. Click a compact block
  or **Actual size** to return to full size
- **New canvas / example:** use the **File** menu. Replacing the current
  canvas asks for confirmation
- **Import tables:** drop a CSV, TSV, or JSON file on the canvas. JSON can
  contain row objects or column arrays; the file name becomes the table title
- **Move:** drag a block by its title bar; blocks can cross the origin
- **Move the canvas:** drag the blue `(0, 0)` origin handle, middle-drag,
  `Space` + left-drag, or scroll over the canvas
- **Find off-screen blocks:** faint arrows at the canvas edge point toward
  blocks outside the current view
- **Zoom:** Fit all changes canvas zoom; mouse-wheel zoom is not yet available
- **Resize:** drag the diagonal grip at a block's bottom-right corner
- **Edit:** click the `✏` button; `Ctrl+Enter` commits and `Esc` discards.
  Every commit saves an immutable revision under `.objects/` and shows its
  short hash in the block's title bar
- **Delete:** confirm the deletion, then use **Undo delete** or `Ctrl+Z`
  (Cmd+Z on macOS) to restore deleted blocks and their connections during
  the current session. The shortcut is available when no block is being edited
- **Edit tables:** use `+ row` and `+ column` while editing a table block.
  On commit, cells are typed: empty is null, then `true`/`false`, whole
  numbers, decimals, otherwise text. Codes like `007` stay text
- **Run code:** in a Code block, tick tables under **Inputs**, then press
  **▶ Run**, or `Ctrl+Shift+Enter` while editing to commit and run. A table
  is named after its title (`Orders` is `inputs.orders`), or
  `inputs.table_<id>` without one; the line above the code lists each
  input's rows and columns. The result is written to a derived table to the
  right; returning a dict of tables makes one derived table per key. The
  status shows row and column counts and the run time. Errors show under
  the code with the line number
- **Starter programs:** a Code block's **Snippets** menu replaces the draft
  with a starter (keep rows, add a column, group and sum, join, split) that
  uses the connected tables' names and columns. `Esc` brings back the
  committed code
- **Have/Want:** a derived table whose hash equals a `want` table's hash
  shows `✓ VERIFIED`, and so does the want table
- **UI size:** the `− 100% +` control at the bottom right, or `Ctrl+Plus`,
  `Ctrl+Minus` and `Ctrl+0`
- **Screenshot:** choose **File → Screenshot**; PNG files are saved to
  `screenshots/` relative to the directory where the app was launched

## Architecture

The document follows an Elm-style cycle: views render a read-only snapshot
and emit typed messages; Lua applies the messages to the model, invokes the
commit service and queues runs; Rust performs storage and worker effects,
then sends run results back as messages. The app reuses the snapshot on idle
frames and rebuilds it when the
document changes. Table edits send cell or column changes rather than a copy
of the whole draft; tables render only visible rows.

- `src/app.rs` — **App shell + typed messages.** Holds the Rust render
  snapshot and defines `Msg` (`AddBlock`, `DeleteBlock`, `SetDraft`,
  `DragBlock`, `ResizeBlock`, `BeginEdit`, `CommitEdit`, `DiscardEdit`,
  `BringToFront`, `PanBy`, `Zoom`). `eframe::App::update` renders the view,
  batches messages into Lua, and refreshes the snapshot after changes.
- `src/view.rs` — **View.** Toolbar, UI scale controls and layout as a
  function of a read-only render snapshot that emits messages; delegates
  the spatial area to canvas. The toolbar is on a layer above the blocks,
  so blocks slide under it.
- `src/canvas.rs` — **Canvas view and transforms.** Converts the Lua camera
  snapshot to screen coordinates, draws the grid/origin, detects gestures,
  and renders blocks while emitting messages; it does not own document state.
- `src/flow.rs` — **Flow view.** Renders the Lua dependency order as cards,
  with connection paths in the gaps and a gutter for longer edges.
- `src/lua.rs` + `lua/` — **Lua VM and reducer.** Lua owns the document,
  run queue, UI scale and view projections. `app.lua` routes messages,
  `blocks.lua` manages blocks, and `dataflow.lua` handles connections and
  runs. `example.lua` and `snippets.lua` provide the sample and starters.
  All modules are embedded; Rust provides storage and other host services.
- `src/workspace.rs` — ties the Lua document to the object store and the
  Starlark workers. The UI thread only applies messages and results.
- `src/store.rs` — commits: hashes on the caller's thread, writes files on a
  background writer thread, and caches recent objects in memory.
- `src/content.rs` — editable content to canonical payloads, including the
  table typing rules shared by user tables and Starlark results.
- `src/starlark_rules.rs` — rejects recursion in Code blocks before running.
- `src/canonical.rs` — **RFC 8785 Canonical JSON + SHA-256.**
- `src/cas.rs` — **Content-Addressed Storage** (`.objects/sha256/`).
- `src/manifest.rs` — **YAML Manifest** (`.canvas.yaml`).
- `src/graph.rs` — typed connections, cycle checks, safe input binding
  names, and longest-path linear ranks.
- `src/runtime.rs` — sandboxed Starlark evaluator on background workers
  (no `load()`, no recursion, tick/heap/stack limits), deterministic
  execution cache, and CAS output commits.
- `src/table_diff.rs` — Have/Want hash verification and structured schema,
  row-count, and cell differences.
- `src/lib.rs` — public core-library modules for pipeline integrations.
- `src/main.rs` — entry point only (module declarations + `run_native`).

## Performance checks

Run the opt-in 10,000-row stress test in an optimized build:

```sh
cargo test --release stress_large_table -- --ignored --nocapture
```

It reports draft transfer, commit, snapshot, cell editing and rendering times,
and checks that rendering stays limited to visible rows. To enforce a limit
on the measured phases and estimated frames, set for example
`CANVAS_STRESS_BUDGET_MS=50` before the command. Results depend on the machine;
the default test run skips this measurement.

## Canvas coordinates

Blocks live at unbounded world coordinates and may cross `(0, 0)`. Dragging
the origin handle pans the camera, moving every block together on screen
without changing its world position. Blocks outside the viewport remain on
the canvas; faint edge arrows point toward them. **Fit all** zooms to the
visible blocks; **Actual size** returns to full scale.

## Persistence

- **CAS (Content-Addressed Storage):** Immutable objects in
  `.objects/sha256/<prefix>/<hash>.json`, keyed by SHA-256 of RFC 8785
  Canonical JSON.
- **Manifest:** Human-readable `.canvas.yaml` with layout, viewport, and
  head hashes pointing into the CAS. Changes are saved in the background;
  reopening the folder restores the canvas. A new folder opens the example.

Slow frames are reported to stderr and `logs/watchdog.log`. The watchdog
defaults to a 50 ms warning and exits if a frame is stuck for 2 seconds; set
`CANVAS_WATCHDOG_WARN_MS` and `CANVAS_WATCHDOG_STUCK_MS` to change them.
