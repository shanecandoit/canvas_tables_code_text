# [[Home|← Home]] · Spatial Canvas

The freeform view: an unbounded 2D plane where blocks sit at `(x, y)` and
arrows connect tables to code. Implemented in
[src/canvas.rs](../src/canvas.rs) — it emits messages and **owns no document
state** ([[RustLuaHost]]).

![Canvas view](../screenshots/guide-canvas-view.png)
*The example canvas: Orders and Products tables, three Code blocks, a want table
showing `✓ VERIFIED`, and an exercise that fails until you fix a column name.*

## What you can do

| Action | How |
| --- | --- |
| Add a block | `+ Text`, `+ Code`, `+ Table` in the toolbar |
| Import a table | Drop a `.csv`, `.tsv` or `.json` file on the canvas |
| Edit / commit / discard | `✏` / `Ctrl+Enter` / `Esc` ([[CommitGate]]) |
| Commit and run | `Ctrl+Shift+Enter` while editing a Code block |
| Run | **▶ Run** in the Code block footer |
| Move / resize | Drag the title bar / the bottom-right grip |
| Pan | Drag the blue `(0, 0)` origin, middle-drag, `Space` + drag, or scroll |
| Fit | **Fit all**; **Actual size** to return |
| Delete / undo | `×`, confirm; then **Undo delete** or `Cmd+Z` / `Ctrl+Z` |

On macOS, commit and run use `Ctrl`, not `Cmd`; undo uses `Cmd`.

## Off-screen blocks

Faint arrows at the canvas edge point toward off-screen blocks. Blocks may sit
anywhere, including across `(0, 0)`.

## Planned

Cursor-centred wheel zoom, snap-to-grid, marquee + `Shift+Click` selection,
8-handle resize, hiding with a drawer of hidden blocks, and compact cards
below a zoom threshold (partly built — **Fit all** shows compact cards).

## Related

- [[LinearView]] — the same document, laid out in dependency order
- [[YamlManifest]] — where positions and sizes persist
- [[HaveWantContract]] — the want tables on the canvas