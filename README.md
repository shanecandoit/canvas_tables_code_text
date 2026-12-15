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
- **Edit:** click the `✎` button; `Ctrl+Enter` commits and `Esc` discards
- **Edit tables:** use `+ row` and `+ column` while editing a table block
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
- `src/lua.rs` — **Lua VM and reducer.** Embedded `mlua` VM owns the
  authoritative block, draft, and camera state. Rust provides host APIs for
  CAS operations and manifest manipulation; the view receives a snapshot.
- `src/canonical.rs` — **RFC 8785 Canonical JSON + SHA-256.**
- `src/cas.rs` — **Content-Addressed Storage** (`.objects/sha256/`).
- `src/manifest.rs` — **YAML Manifest** (`.canvas.yaml`).
- `src/graph.rs` — typed connections, cycle checks, safe input binding
  names, and longest-path linear ranks.
- `src/runtime.rs` — sandboxed Starlark evaluator on background workers,
  deterministic execution cache, and CAS output commits.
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
