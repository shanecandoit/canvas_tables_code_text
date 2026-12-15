# Canvas Text Boxes

Basic `egui`/`eframe` app with movable, editable text boxes on a dotted canvas.

## Run

```sh
make run        # or: cargo run
```

Other Makefile targets: `make build`, `make check`, `make clippy`,
`make fmt`, `make test`, `make clean`.

## Controls

- **Move:** drag a box by its title bar (six-dot grip `⠿`)
- **Resize:** drag the bottom-right corner handle
- **Edit:** click the `✎` button or double-click to enter Edit mode;
  `Ctrl+Enter` to commit, `Esc` to cancel
- **Hide:** click the `×` button to delete, or use Lua API for hiding
- **Pan (Excalidraw-style):** middle-mouse drag, `Space` + left-drag
  (cursor becomes a hand; box drags are suppressed while panning), or
  mouse-wheel / trackpad scroll over the canvas
- **Zoom:** mouse-wheel / trackpad pinch over the canvas (centered on cursor)
- **Screenshot:** click **Screenshot** in the toolbar; PNG files are saved to
  `screenshots/` relative to the directory where the app was launched

## Architecture

Elm-style split, factored into four layers:

- `src/app.rs` — **App shell + Elm core.** Owns `Model` (boxes, camera,
  Lua VM), defines `Msg` (`AddBox`, `DeleteBox`, `SetText`, `DragBox`,
  `ResizeBox`, `SetHidden`, `ToggleEditMode`, `CommitEdit`,
  `BringToFront`, `PanBy`, `Zoom`), and is the only place state changes,
  in `Model::update`. The `eframe::App` impl is just glue: render view →
  collect msgs → apply each.
- `src/view.rs` — **View.** Toolbar + layout as a function of `&Model`
  that emits messages; delegates the spatial area to the canvas.
- `src/canvas.rs` — **Canvas.** Owns `Camera` (offset + zoom) and the
  world→screen transform, draws the dot grid/axes/origin in world space,
  detects pan/zoom gestures, and renders boxes (emitting drag/resize/edit
  messages). Box editors stay inside their stored dimensions.
- `src/lua.rs` — **Lua VM.** Embedded `mlua` VM owning the authoritative
  document state (viewport, selection, tool modes, read/edit state). Rust
  provides typed host API for CAS operations, manifest manipulation.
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

## Origin rule

Boxes live in world coordinates: the `(0, 0)` origin is a world point,
and everything stays beneath and to the right of it. The dot grid is
anchored in world space, so it moves with the content when panning.
Dragging a box above/left of the origin pins that box at the origin edge
and pushes every other box down/right by the overflow, so no box ever
crosses `(0, 0)`. Panning only moves the camera offset — it never moves
box data, so panned-away boxes are still at their world positions.

## Persistence

- **CAS (Content-Addressed Storage):** Immutable objects in
  `.objects/sha256/<prefix>/<hash>.json`, keyed by SHA-256 of RFC 8785
  Canonical JSON.
- **Manifest:** Human-readable `.canvas.yaml` with layout, viewport, and
  head hashes pointing into the CAS.
