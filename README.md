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

## Origin rule

The dot grid is anchored at the `(0, 0)` origin (marked top-left of the
canvas). Boxes always stay beneath and to the right of it. Dragging a box
above/left of the origin pins that box at the origin edge and pushes every
other box down/right by the overflow, so no box ever crosses `(0, 0)`.
