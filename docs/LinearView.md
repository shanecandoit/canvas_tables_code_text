# [[Home|← Home]] · Linear View (Flow)

The same document as the [[SpatialCanvas]], shown as a vertical,
dependency-ordered column. Implemented in
[src/flow.rs](../src/flow.rs); editing, commits and **▶ Run** all work here,
and switching views never changes coordinates, hashes or arrows.

![Flow view](../screenshots/guide-flow-view.png)
*Flow view: source tables first, Code blocks by dependency depth, derived and
want tables below.*

## Ordering

Lua computes **longest-path ranks**: source tables first, Code blocks by
dependency depth, then derived and want tables. Connections are drawn in the
gaps between cards; longer ones route through a side gutter. Hovering a
connection highlights its endpoints and shows its binding.

## The notebook plan

Flow is meant to read like a simple Jupyter notebook an analyst can use — but
without a shared kernel: each cell reads only its **explicit, committed
inputs**, so running cells out of order can never give a different answer.
Planned details (inline outputs under cells, "reads:" chips instead of lines,
`Shift+Enter` / `Alt+Enter` keys, a calm ≤960 pt column, a status gutter,
simple mode) are specced in [spec.md §6](../spec.md) and tracked in
[tasks.md](../tasks.md) under FlowNotebook.

> Current state: the Flow card layout is fixed (centred column, chips and
> hover-only lines). A bridge ([[HaveWantContract]]) renders as a Flow page
> with Have pinned at the top, steps in the middle, and Want + the goal bar
> pinned at the bottom.

## Related

- [[SpatialCanvas]] — the freeform twin view
- [[StarlarkRuntime]] — what **▶ Run** triggers
- [[LinearView]] bridge plan → [spec.md §7](../spec.md)