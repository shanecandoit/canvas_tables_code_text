# Canvas Text Boxes

Basic `egui`/`eframe` app with movable, editable text boxes on a dotted canvas.

## Run

```sh
make run        # or: cargo run
```

Other Makefile targets: `make build`, `make check`, `make clippy`,
`make fmt`, `make test`, `make clean`.

## Controls

- **Move:** drag a box by its title bar (`⠿ Text box`)
- **Edit:** click inside a box and type
- **Add:** use the `+ Add text box` button in the toolbar
- **Delete:** click the `×` on a box's title bar
- Clicking a box brings it to the front
- **Pan (Excalidraw-style):** middle-mouse drag, `Space` + left-drag
  (cursor becomes a hand; box drags are suppressed while panning), or
  mouse-wheel / trackpad scroll over the canvas

## Architecture

Elm-style split, factored into three layers:

- `src/app.rs` — **App shell + Elm core.** Owns `Model` (boxes, camera),
  defines `Msg` (`AddBox`, `DeleteBox`, `SetText`, `DragBox`,
  `BringToFront`, `PanBy`), and is the only place state changes, in
  `Model::update`. The `eframe::App` impl is a thin glue loop:
  render view → collect messages → apply each via `update`.
- `src/view.rs` — **View.** Toolbar + layout; a function of `&Model`
  that emits messages and never mutates state.
- `src/canvas.rs` — **Canvas.** Owns `Camera` and the world→screen
  transform, draws the dot grid/axes/origin in world space, detects pan
  gestures, and renders boxes (emitting drag/edit/delete messages).
- `src/main.rs` — entry point only: declares modules, calls `run_native`.

## Origin rule

Boxes live in world coordinates: the `(0, 0)` origin is a world point,
and everything stays beneath and to the right of it. The dot grid is
anchored in world space, so it moves with the content when panning.
Dragging a box above/left of the origin pins that box at the origin edge
and pushes every other box down/right by the overflow, so no box ever
crosses `(0, 0)`. Panning only moves the camera offset — it never moves
box data, so panned-away boxes are still at their world positions.
