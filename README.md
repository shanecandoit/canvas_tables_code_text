# Canvas Text Boxes

Basic `egui`/`eframe` app with movable, editable text boxes on a dotted canvas.

## Run

```sh
make run        # or: cargo run
```

Other Makefile targets: `make build`, `make check`, `make clippy`,
`make fmt`, `make test`, `make clean`.

## Controls

- **Add blocks:** use `+ Text`, `+ Code`, or `+ Table` in the toolbar
- **Move:** drag a block by its title bar; blocks can cross the origin
- **Move the canvas:** drag the blue `(0, 0)` origin handle, middle-drag,
  `Space` + left-drag, or scroll over the canvas
- **Find off-screen blocks:** faint arrows at the canvas edge point toward
  blocks outside the current view
- **Zoom:** disabled for now
- **Resize:** drag the diagonal grip at a block's bottom-right corner
- **Edit:** click the `✏` button; `Ctrl+Enter` commits and `Esc` discards.
  Every commit saves an immutable revision under `.objects/` and shows its
  short hash in the block's title bar
- **Edit tables:** use `+ row` and `+ column` while editing a table block.
  On commit, cells are typed: empty is null, then `true`/`false`, whole
  numbers, decimals, otherwise text. Codes like `007` stay text
- **Run code:** in a Code block, tick tables under **Inputs** (each becomes
  `inputs.table_<id>`), then press **▶ Run**. The result is written to a
  derived table to the right. Errors show under the code with the line number
- **Screenshot:** click **Screenshot** in the toolbar; PNG files are saved to
  `screenshots/` relative to the directory where the app was launched

## Architecture

Elm-style split, factored into four layers:

- `src/app.rs` — **App shell + typed messages.** Holds the Rust render
  snapshot and defines `Msg` (`AddBlock`, `DeleteBlock`, `SetDraft`,
  `DragBlock`, `ResizeBlock`, `BeginEdit`, `CommitEdit`, `DiscardEdit`,
  `BringToFront`, `PanBy`, `Zoom`). `eframe::App::update` renders the view,
  batches messages into Lua, then refreshes the snapshot.
- `src/view.rs` — **View.** Toolbar + layout as a function of a read-only
  render snapshot that emits messages; delegates the spatial area to canvas.
- `src/canvas.rs` — **Canvas view and transforms.** Converts the Lua camera
  snapshot to screen coordinates, draws the grid/origin, detects gestures,
  and renders blocks while emitting messages; it does not own document state.
- `src/lua.rs` + `lua/app.lua` — **Lua VM and reducer.** Embedded `mlua`
  VM owns the authoritative blocks, drafts, camera, arrows, run status and
  the run queue (including the cycle check). Rust provides host APIs to
  commit objects and make UUIDs; the view receives a snapshot.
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

## Canvas coordinates

Blocks live at unbounded world coordinates and may cross `(0, 0)`. Dragging
the origin handle pans the camera, moving every block together on screen
without changing its world position. Blocks outside the viewport remain on
the canvas; faint edge arrows point toward them. Zoom can be re-enabled when
large canvases need closer inspection.

## Persistence

- **CAS (Content-Addressed Storage):** Immutable objects in
  `.objects/sha256/<prefix>/<hash>.json`, keyed by SHA-256 of RFC 8785
  Canonical JSON.
- **Manifest:** Human-readable `.canvas.yaml` with layout, viewport, and
  head hashes pointing into the CAS.
