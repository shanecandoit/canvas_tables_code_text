
**Prompt Restatement and Assumptions**

You want a comprehensive technical specification for a local-first desktop application combining a freeform 2D spatial canvas (like Excalidraw), rich text notes (like OneNote), and executable data pipelines (like Jupyter). Each block holds text, Starlark code, or tabular data, has `(x, y)` coordinates, a bounding box, visibility state, `Read` or `Edit` modes with explicit user commits, and immutable persistence backed by UUIDs, SHA-256 content hashes, and parent links. The stack uses Rust, `egui` with crisp typography, `starlark-rust`, and `mlua` for application logic, saving immutable objects alongside a human-readable YAML canvas file, supporting both a spatial canvas and a vertical linear view, and enabling a workflow where domain users supply `"have"` and `"want"` tables for developers to connect with code.

Key design assumptions:

* The application compiles to a single native desktop binary (`eframe` / `egui`) with an embedded Lua 5.4 or Luau VM (`mlua`) managing UI state and interaction logic.
* Every committed block is immutable and serialized using RFC 8785 `[[CanonicalJson]]` so identical data always produces an identical SHA-256 hash.
* Each block carries both a persistent `uuid` (identifying the logical node on the canvas across edits) and a revision-specific `sha256` hash pointing to its `parent_sha256`.
* Starlark execution runs hermetically on a background Rust worker thread pool so canvas panning and zooming remain locked at native refresh rates.

---

## 1. System Architecture and `[[RustLuaHost]]` Split

To keep rendering fast and application behavior easy to iterate on, the architecture splits responsibilities cleanly between Rust and Lua. Rust owns pixels, cryptography, file I/O, CSV/JSON parsing, and Starlark evaluation. Lua (`mlua`) owns the interactive state machine, tool modes, viewport math, hit testing, layout algorithms, and command dispatch.

```
+-------------------------------------------------------------------+
|                        Desktop Window (eframe)                    |
|  +-------------------------------------------------------------+  |
|  |                 egui Immediate-Mode Renderer                |  |
|  |   (High-DPI Font Atlas, Custom Canvas Painter, Widgets)     |  |
|  +------------------------------^------------------------------+  |
|                                 | Draw Lists & Input Events       |
|  +------------------------------v------------------------------+  |
|  |                  mlua Application State VM                  |  |
|  |  - Viewport & Camera (pan, zoom, cull)                      |  |
|  |  - Selection, Dragging, Box Resize, Arrow Wiring            |  |
|  |  - Read / Edit Mode Buffers & Commit Gate                   |  |
|  |  - Linear View Topological Layout Solver                    |  |
|  +------------------------------^------------------------------+  |
|                                 | Typed Host API (userdata/FFI)   |
|  +------------------------------v------------------------------+  |
|  |                   Rust Core & Worker Pool                   |  |
|  |  - Content-Addressed Store (SHA-256 + RFC 8785 JSON)        |  |
|  |  - YAML Canvas Manifest Loader / Serializer                 |  |
|  |  - CSV / JSON Table Normalizer & Diff Engine                |  |
|  |  - starlark-rust Deterministic Execution Engine             |  |
|  +-------------------------------------------------------------+  |
+-------------------------------------------------------------------+

```

### Typography and Rendering Pipeline (`egui`)

* Load high-legibility proportional fonts (such as Inter or IBM Plex Sans) for UI chrome and text blocks, paired with a monospace font (such as JetBrains Mono) for Starlark code and tabular cells.
* Configure `egui::FontDefinitions` at startup with subpixel-aligned rasterization and dynamic `pixels_per_point` scaling so text stays sharp across standard and HiDPI monitors.
* When zoomed out below a configurable threshold (for example, `zoom < 0.45`), switch block interiors to semantic level-of-detail cards showing only the block title, type badge, role (`HAVE`, `WANT`, `CODE`), and hash prefix to preserve frame times on large canvases.

---

## 2. Data Model, Immutability, and `[[ContentAddressedStorage]]`

Every block on the canvas represents a visual frame pointing to an immutable content object. Separating spatial placement from content identity allows users to move, resize, or hide blocks without altering their cryptographic hashes.

### Dual Identity Model

* `uuid`: A UUIDv7 assigned when a block is first placed on the canvas. Arrows and spatial layout entries reference this `uuid` so wiring remains intact when a user edits and commits a new version of a block.
* `sha256`: A hex-encoded SHA-256 digest computed over the RFC 8785 `[[CanonicalJson]]` representation of the block's immutable payload (excluding `x`, `y`, `width`, `height`, and `hidden`).
* `parent_sha256`: The `sha256` digest of the immediately preceding committed revision of that block (`null` for initial creation), forming an auditable Merkle lineage chain per block.

### Block Types and Canonical Payloads

| Block Type | Accepted Input Formats | Canonical Internal Representation |
| --- | --- | --- |
| `text` | UTF-8 Markdown / plain text | `{ "kind": "text", "parent_sha256": ..., "body": "..." }` |
| `code` | Starlark (`.star`) source text | `{ "kind": "code", "parent_sha256": ..., "entry": "transform", "source": "..." }` |
| `table` | CSV file, JSON array of objects, or JSON column map | `{ "kind": "table", "parent_sha256": ..., "columns": [...], "rows": [...] }` |

### Table Normalization and `[[CanonicalJson]]`

When a user imports or pastes CSV or JSON data, Rust normalizes it before hashing:

1. Extract ordered column names and infer or validate primitive cell types (`null`, `bool`, `int64`, `float64` normalized without `-0.0` or `NaN`, and UTF-8 `string`).
2. Store rows as an array of arrays aligned to `columns` so key ordering never varies across rows.
3. Serialize the object using RFC 8785 canonical rules (lexicographically sorted object keys, no insignificant whitespace, standard UTF-8 escaping) and compute `sha256`. Two tables imported from different CSV/JSON formatting styles that contain identical schema and values yield the exact same `sha256`.

### Immutable Object File Schema

Each committed revision is written once to `.objects/sha256/<first-2-chars>/<full-sha256>.json` and opened read-only:

```json
{
  "schema_version": 1,
  "uuid": "019b24e8-7c10-7a2b-8f31-4e920a11c004",
  "sha256": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
  "parent_sha256": null,
  "kind": "table",
  "created_at": "2026-12-15T20:15:00Z",
  "payload": {
    "columns": [
      { "name": "sku", "type": "string" },
      { "name": "qty", "type": "int" },
      { "name": "unit_price", "type": "float" }
    ],
    "rows": [
      ["A-100", 4, 12.5],
      ["B-205", 2, 30.0]
    ]
  }
}

```

---

## 3. Hybrid Persistence: CAS Objects and `[[YamlManifest]]`

To make projects approachable for less technical teammates while preserving strict reproducibility, each workspace stores immutable block payloads in the object store and saves the canvas layout, wiring, and roles in a human-readable `.canvas.yaml` file.

### Workspace Directory Layout

```text
project-folder/
  order-reconciliation.canvas.yaml     # Human-editable layout, arrows, and head hashes
  .objects/
    sha256/
      9f/
        9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08.json
  exports/                             # Optional CSV/JSON snapshots for external tools

```

### Annotated `.canvas.yaml` Specification

```yaml
version: 1
title: Order Reconciliation Pipeline
viewport:
  pan_x: 0.0
  pan_y: 0.0
  zoom: 1.0

blocks:
  - uuid: 019b24e8-7c10-7a2b-8f31-4e920a11c004
    kind: table
    role: have                         # have | want | derived | input | note
    title: Raw Orders (Have)
    head_sha256: 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08
    x: 120
    y: 140
    width: 340
    height: 220
    hidden: false

  - uuid: 019b24e8-8102-7d44-9c12-77a1b002e910
    kind: code
    role: transform
    title: Calculate Line Totals
    head_sha256: 4b227777d4dd1fc61c6f884f48641d02b4d121d3fd328cb08b5531fcacdabf8a
    x: 560
    y: 160
    width: 400
    height: 240
    hidden: false

  - uuid: 019b24e8-89a0-7119-b301-19f44d82a311
    kind: table
    role: derived
    title: Computed Totals
    head_sha256: 7902699be42c8a8e46fbbb4501726517e86b22c56a189f7625a6da49081b2451
    x: 1060
    y: 100
    width: 340
    height: 200
    hidden: false

  - uuid: 019b24e8-90c4-7551-a882-60e12c94b722
    kind: table
    role: want
    title: Expected Totals (Want)
    head_sha256: 7902699be42c8a8e46fbbb4501726517e86b22c56a189f7625a6da49081b2451
    x: 1060
    y: 340
    width: 340
    height: 200
    hidden: false

arrows:
  - id: arrow-1
    from_uuid: 019b24e8-7c10-7a2b-8f31-4e920a11c004
    to_uuid: 019b24e8-8102-7d44-9c12-77a1b002e910
    binding: orders                    # Variable/key name passed into Starlark code

  - id: arrow-2
    from_uuid: 019b24e8-8102-7d44-9c12-77a1b002e910
    to_uuid: 019b24e8-89a0-7119-b301-19f44d82a311
    binding: result                    # Output key produced by Starlark code

```

If a non-technical user opens the `.canvas.yaml` file in a text editor, they can inspect block titles, rearrange `(x, y)` coordinates, toggle `hidden: true`, or point a block to a freshly imported CSV without touching cryptographic internals.

---

## 4. Editing Lifecycle and the `[[CommitGate]]`

Blocks enforce a strict two-state interaction lifecycle managed in Lua so accidental keystrokes never corrupt downstream calculations or silently rewrite history.

### State Machine (`Read` vs. `Edit`)

1. **Read Mode (Default)**
* Displays the committed immutable object referenced by `head_sha256`.
* Displays a subtle header badge showing the short hash (for example, `#9f86d08`), block role, and a history dropdown listing prior `parent_sha256` revisions.
* Supports dragging, resizing, hiding, connecting arrows, and copying cells or text.


2. **Edit Mode**
* Triggered by double-clicking a block interior or pressing `Enter` while a block is selected.
* Lua clones the current committed payload into an isolated `draft_buffer` and highlights the block border with an active editing accent.
* Downstream execution does **not** trigger while a block remains in `Edit` mode.


3. **Commit vs. Discard**
* **Commit (`Ctrl+Enter` or `Commit` button)**: Lua sends `draft_buffer` and `current_head_sha256` to Rust. Rust canonicalizes the payload, sets `parent_sha256 = current_head_sha256`, computes the new `sha256`, persists the new immutable JSON file, updates `head_sha256` in memory and in `.canvas.yaml`, exits `Edit` mode, and marks connected downstream code blocks as stale.
* **Discard (`Esc` or `Discard` button)**: Drops `draft_buffer` and returns cleanly to `Read` mode with zero disk writes.
* **Time-Travel / Fork**: Selecting an older `parent_sha256` from a block's history menu updates `head_sha256` to that historical hash. Editing and committing from an older revision naturally creates a new branch whose `parent_sha256` points to that historical snapshot.



---

## 5. Dataflow Graph and `[[StarlarkRuntime]]` Execution

Directed arrows turn the canvas into a deterministic dataflow graph where Starlark code transforms input tables into output tables.

### Connection Rules

* **Table -> Code**: Valid data input. Each incoming arrow carries a `binding` identifier (defaulting to a slugified version of the source table's title, such as `raw_orders`).
* **Code -> Table**: Valid data output. A Code block can feed one or more downstream `derived` Table blocks via named output bindings (`default` or named keys in a returned dictionary).
* **Text -> Any Block**: Non-executing annotation edge used for documentation, requirements, or developer notes.
* **Cycle Prevention**: Before Lua finalizes a new arrow connection, it runs a fast depth-first reachability check over the `uuid` graph and rejects edges that would introduce a cycle.

### Hermetic Starlark Contract (`starlark-rust`)

* Starlark executes with all filesystem, network, clock, and randomness globals disabled.
* Input tables are injected into a read-only `inputs` struct (or passed directly as arguments to `def transform(inputs):`), where each table exposes `.columns`, `.rows`, `.row_count()`, and functional helpers like `.filter(fn)`, `.map(fn)`, `.group_by(col)`, and `.join(other, on)`.
* A Code block returns either a single table value (when wired to one output table) or a dictionary mapping output binding names to table values (when wired to multiple output tables).

```python
# Example Starlark block: Calculate Line Totals
def transform(inputs):
    rows = []
    for r in inputs.orders.rows:
        total = round(r["qty"] * r["unit_price"], 2)
        rows.append([r["sku"], r["qty"], r["unit_price"], total])
    return table(
        columns=["sku", "qty", "unit_price", "line_total"],
        rows=rows,
    )

```

### Deterministic Memoization and Output Commits

* Each Starlark execution computes a cache key: `exec_sha256 = sha256(code_sha256 + sorted((binding, input_table_sha256)))`.
* When a Code block runs and produces an output table, Rust hashes the resulting canonical table. If that hash already exists in `.objects/sha256/`, it reuses the existing object without duplicating storage. Otherwise, it writes a new immutable table object whose `parent_sha256` points to the target output block's previous `head_sha256`, and updates the output block's `head_sha256`.

---

## 6. Dual Projections: `[[SpatialCanvas]]` and `[[LinearView]]`

Both views operate over the exact same in-memory Lua document model and `.canvas.yaml` file. Switching tabs never alters coordinates, hashes, or arrows.

```
   SPATIAL CANVAS VIEW                          LINEAR VIEW
+-----------------------+              +-----------------------------+
| [Have Table] ---+     |              | [Table: Raw Orders (Have)]  |
|                 v     |              +--------------+--------------+
| [Text Note]  [Code]   |                             | (faint line)
|                 |     |              +--------------v--------------+
| [Want Table] <--+     |              | [Code: Calculate Totals]    |
+-----------------------+              +--------------+--------------+
                                                      | (faint line)
                                       +--------------v--------------+
                                       | [Table: Computed Totals]    |
                                       +-----------------------------+

```

### Spatial Canvas View

* Infinite 2D plane with smooth mouse-wheel zoom around cursor, middle-click or spacebar panning, optional dot-grid snapping, and 8-handle bounding-box resizing.
* **Hiding Blocks**: Clicking a block's hide toggle sets `hidden: true` in the YAML manifest. Hidden blocks disappear from the main canvas (remaining accessible in a compact "Hidden Blocks" drawer in the sidebar), and arrows attached to hidden blocks render as subtle stub indicators on the visible neighbor so data lineage stays transparent.

### Linear View

* Provides a focused, top-to-bottom notebook flow for reading pipelines sequentially without manual spatial arrangement.
* **Topological Layering**: Lua computes longest-path topological depth (`rank`) for every visible block:
1. Top tier (`rank 0`): Source input tables (`have` and standalone input tables).
2. Middle tiers (`rank 1..N-1`): Starlark code blocks ordered by dependency depth (with adjacent explanatory `text` blocks grouped alongside the blocks they annotate).
3. Bottom tier (`rank N`): Output `derived` tables and target `want` comparison tables.


* Blocks are centered in a responsive single-column stream with full-width readable tables and code editors, linked by faint, low-contrast vertical Bezier lines (`1.5px` stroke at `20%` opacity) connecting output ports on upper cards to input ports on lower cards.

---

## 7. Specification by Example: The `[[HaveWantContract]]`

The `[[HaveWantContract]]` turns the canvas into a collaborative handoff format between non-technical domain experts and developers.

1. **Domain User Authoring**
* A domain user creates a canvas, imports one or more CSV/JSON files marked with `role: have` (current data), and imports or edits one or more tables marked with `role: want` (desired output).
* They place `text` blocks next to the tables explaining edge cases, business rules, or rounding expectations in plain language.
* They commit all blocks and share the folder (or Git commit) with a developer.


2. **Developer Implementation**
* The developer opens the `.canvas.yaml`, adds a `code` block, wires arrows from the `have` tables into the `code` block, and wires the `code` block's output to a `derived` table (or directly pairs a `derived` output block with a `want` block).
* In `[[LinearView]]`, the developer sees `have` tables on top, their Starlark code in the middle, and both `derived` and `want` tables aligned at the bottom.


3. **Cryptographic Verification and Diffing**
* Whenever the Starlark code commits and runs, Rust compares `derived.head_sha256` against `want.head_sha256`:
* **Exact Match (`derived.sha256 == want.sha256`)**: The output block displays a green `VERIFIED` badge. Because both tables share identical canonical JSON, byte-for-byte equivalence is guaranteed.
* **Mismatch (`derived.sha256 != want.sha256`)**: The UI displays a side-by-side or inline cell diff highlighting missing/extra columns, row count differences, and mismatched cell values (`expected` vs. `actual`).





---

## 8. Phased Implementation Roadmap

1. **Phase 1: Core Shell and Immutable Storage**
* Set up the Rust workspace (`eframe`/`egui`, `mlua`, `sha2`, `serde_yaml`, `csv`, `serde_json`).
* Implement RFC 8785 `[[CanonicalJson]]` serialization, SHA-256 object store read/write, and `.canvas.yaml` persistence.
* Build the Lua document store and basic `[[SpatialCanvas]]` with pan/zoom, block creation, bounding-box resizing, hiding, and `Read`/`Edit` mode with the `[[CommitGate]]`.


2. **Phase 2: Arrow Wiring and `[[StarlarkRuntime]]**`
* Implement port-to-port Bezier arrow rendering and cycle detection in Lua.
* Embed `starlark-rust` on a background thread pool with table value bindings (`inputs.<binding>`) and memoized output commits.


3. **Phase 3: `[[LinearView]]` and `[[HaveWantContract]]**`
* Add the topological rank solver and vertical linear renderer with faint connector lines.
* Add `have` / `want` role badges, SHA-256 equivalence checks, and cell-level diff highlighting.


4. **Phase 4: History Time-Travel and Polish**
* Add per-block Merkle history inspection (`parent_sha256` chain traversal and branching).
* Add CSV/JSON drag-and-drop import, level-of-detail zoom rendering, and keyboard-first navigation shortcuts.



By anchoring immutable block revisions in `[[ContentAddressedStorage]]` via `[[CanonicalJson]]` while keeping spatial layout, `[[LinearView]]` projections, and `[[HaveWantContract]]` roles inside a readable `[[YamlManifest]]`, this design pairs deterministic `[[StarlarkRuntime]]` execution with a fast `[[RustLuaHost]]` interface that serves both non-technical domain authors and systems-minded developers.
