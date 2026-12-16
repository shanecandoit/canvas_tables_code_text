# Canvas Blocks: Technical Specification

A local-first desktop application that combines a freeform 2D canvas, plain-text notes and executable data pipelines. Each block holds text, Starlark code or a table; has `(x, y)` coordinates, a size and a visibility flag; and moves between `Read` and `Edit` modes with explicit commits. Committed content is immutable and identified by a SHA-256 hash with a link to its parent revision. Layout, roles and wiring live in a human-readable YAML file. The same document can be shown as a spatial canvas or as a vertical, dependency-ordered flow, and supports specification by example: `have` tables, `want` tables and code that turns one into the other.

Status notes in this document: **(built)** means implemented, **(planned)** means tracked in [tasks.md](tasks.md). Where the design changed during implementation, this document describes the current design.

Key design decisions:

* One native binary (`eframe` / `egui` 0.29) with an embedded Lua 5.4 VM (`mlua`, vendored) that owns the document and application logic.
* Every committed payload is serialized with RFC 8785 `[[CanonicalJson]]`, so identical content always produces an identical SHA-256 hash, whatever the source formatting.
* Each block has a persistent `uuid` (the logical block, stable across edits) and a revision `sha256` that links to its `parent_sha256`.
* Starlark runs hermetically on background worker threads, so the UI thread never waits on evaluation or disk.
* A workspace is a folder: `.canvas.yaml` plus `.objects/`. The app opens the folder it was launched from.

---

## 1. System Architecture and the `[[RustLuaHost]]` Split

Rust owns pixels, cryptography, file I/O, CSV/JSON parsing, table typing and Starlark evaluation. Lua owns the document and every decision about it: blocks, drafts, camera, connections, the cycle check, the run queue, run status, and the text of every label, badge and hint. **Rule:** app logic goes in Lua wherever it can; Rust draws what Lua decided.

```
+-------------------------------------------------------------------+
|                        Desktop Window (eframe)                    |
|  +-------------------------------------------------------------+  |
|  |                egui views (view.rs, canvas.rs, flow.rs)     |  |
|  |   draw a read-only render snapshot, emit typed Msg values   |  |
|  +------------------------------^------------------------------+  |
|            Msg batch per frame  |  snapshot (rebuilt on change)   |
|  +------------------------------v------------------------------+  |
|  |                   Lua 5.4 document (mlua)                   |  |
|  |  - Blocks, drafts, camera, UI scale                         |  |
|  |  - Connections, cycle check, run queue, run status          |  |
|  |  - refresh_view: labels, badges, menus, hints, Have/Want    |  |
|  |  - Flow ranks, example canvas, starter snippets             |  |
|  +------------------------------^------------------------------+  |
|            host API (store:commit, host.*) | run requests/results |
|  +------------------------------v------------------------------+  |
|  |                   Rust core and workers                     |  |
|  |  - Canonical JSON + SHA-256, content-addressed store        |  |
|  |  - Background object writer, debounced manifest writer      |  |
|  |  - CSV / JSON import, table typing, table diff              |  |
|  |  - starlark-rust worker pool with execution cache           |  |
|  |  - Frame watchdog                                           |  |
|  +-------------------------------------------------------------+  |
+-------------------------------------------------------------------+
```

### Message cycle (built)

The app follows an Elm-style loop. Views emit typed `Msg` values; `App::update` sends each frame's messages to Lua in one batch; Lua updates the document, commits drafts through `store:commit` and queues runs; Rust drains the run queue, evaluates on workers and sends results back as messages. The render snapshot is rebuilt only after messages are applied or a run finishes; idle frames reuse it. Table edits are sent as cell, row and column messages rather than whole drafts.

### Still decided in Rust (planned to move)

Keyboard mapping (which key does what) and the minimum block size. Selection, tool modes and modal state should also move into Lua.

### Typography and rendering

* Bundled proportional fonts for UI and notes and a monospace font for code and table cells, loaded into `egui::FontDefinitions` (built). A test checks that every symbol the UI draws has a glyph.
* The UI scale (67% to 200%) is owned by Lua and combined with the native display scale; egui's own keyboard zoom is off (built). Lua also keeps `ui_scale` and the window size in the manifest, so both survive a restart; a remembered scale snaps to the nearest preset and a remembered window size clamps to the minimum (built).
* The toolbar and scale controls are drawn on a layer above the blocks (built).
* Below a zoom threshold (for example `zoom < 0.45`), blocks render as compact cards with title, type, role and hash prefix (partly built: **Fit all** shows compact cards).

### Responsiveness (built)

A watchdog thread checks a heartbeat stamped at the start and end of each frame. Frames over 50 ms are logged with per-phase timings to stderr and `logs/watchdog.log`; a frame stuck for 2 s writes a report and exits with an error. Thresholds: `CANVAS_WATCHDOG_WARN_MS`, `CANVAS_WATCHDOG_STUCK_MS`.

---

## 2. Data Model, Immutability, and `[[ContentAddressedStorage]]`

A block is a visual frame that points at an immutable content object. Layout (position, size, visibility) is not part of the content, so moving or resizing a block never changes its hash.

### Dual identity

* `uuid`: a UUIDv7 assigned when a block is created. Arrows and layout refer to it, so wiring survives edits.
* `id`: a small integer shown in the UI (`Code #4`) and used in messages. Stored in `.canvas.yaml`; not part of content.
* `sha256`: SHA-256 of the canonical JSON of the payload.
* `parent_sha256`: the previous revision's hash (`null` for the first), forming a lineage chain per block.

### Block kinds and payloads (built)

| Kind | Sources | Canonical payload |
| --- | --- | --- |
| `text` | Typed text | `{ "body": "..." }` |
| `code` | Typed Starlark | `{ "entry": "transform", "source": "..." }` |
| `table` | Typed cells, CSV/TSV, JSON rows or column map, Starlark results | `{ "columns": [{ "name", "type" }], "rows": [[...]] }` |

### Table typing (built)

One set of rules, in `content.rs`, is used for typed tables, imported files and Starlark results, so equal tables hash equal wherever they came from:

1. Each column gets one type from its non-empty cells: `bool`, `int`, `float` or `string`; empty cells are `null`.
2. Text that only looks numeric because of formatting stays text (`007` stays `"007"`). Showing a typed table and committing it again gives the same hash.
3. Floats are normalized (`-0.0` → `0`); `NaN` and `Infinity` are rejected.
4. Rows are stored as arrays aligned to `columns`; column names must be unique.

### Object files (built)

Each revision is written once to `.objects/sha256/<first-2>/<rest>.json` through a temporary file and rename, then made read-only. Writes happen on a background writer thread; identical content is written once. Recently added objects are cached in memory (256 entries).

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

## 3. Hybrid Persistence: CAS Objects and the `[[YamlManifest]]`

### Workspace layout

```text
project-folder/
  .canvas.yaml          # layout, roles, wiring, head hashes (human-readable)
  .objects/
    sha256/
      9f/
        9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08.json
  logs/watchdog.log
  screenshots/          # File → Screenshot
  exports/              # (planned) CSV/JSON snapshots for external tools
```

### `.canvas.yaml` (built)

```yaml
version: 1
title: Order Reconciliation
viewport:
  pan_x: 0                          # saved as whole numbers
  pan_y: 0
  zoom: 1.0
ui_scale: 1.25                      # remembered like the camera (absent means 100%)
window:                             # window size last session; absent means the default
  width: 1400
  height: 900
blocks:
- id: 1
  uuid: 019b24e8-7c10-7a2b-8f31-4e920a11c004
  kind: table
  role: have                        # have | want | derived | input | note | transform
  title: Orders
  head_sha256: 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08
  x: 120
  y: 140
  width: 340
  height: 220
  hidden: false
- id: 2
  uuid: 019b24e8-8102-7d44-9c12-77a1b002e910
  kind: code
  role: transform
  title: Line totals
  head_sha256: 4b227777d4dd1fc61c6f884f48641d02b4d121d3fd328cb08b5531fcacdabf8a
  x: 560
  y: 160
  width: 400
  height: 240
  hidden: false
arrows:
- id: arrow-1
  from_uuid: 019b24e8-7c10-7a2b-8f31-4e920a11c004
  to_uuid: 019b24e8-8102-7d44-9c12-77a1b002e910
  binding: orders                   # inputs.orders in the Code block
```

Default roles: `text` → `note`, `code` → `transform`, `table` → `input`. Runs create `derived` tables.

* **Saving:** a debounced background writer saves atomically after each change, and only after the objects it points to are written, so the manifest never names a missing object.
* **Loading:** checks version, unique IDs and UUIDs, hash format, finite geometry, positive sizes, arrow endpoints, and that each head object exists and has the block's kind. YAML syntax errors include line and column (built); semantic errors should name the line too (planned).
* A user can edit titles, positions, roles or `hidden` in a text editor while the app is closed without touching hashes.

---

## 4. Editing Lifecycle and the `[[CommitGate]]`

Blocks have two states, managed in Lua, so keystrokes never reach downstream calculations or rewrite history.

1. **Read mode (default).** Shows the committed object at `head_sha256`. The header shows kind, id, role and an 8-character hash (`Code #4 · transform · 6c97f01f`) (built), plus a hide toggle and history menu (planned).
2. **Edit mode.** Entered with the `✏` button (built), or double-click / `Enter` (planned). Lua copies the payload into a draft; the block gets a blue accent. Runs always use the committed source, never a draft.
3. **Commit** (`Ctrl+Enter` or `✓`). Lua sends the draft and current head to Rust, which canonicalizes, hashes, links `parent_sha256` and queues the write; Lua updates `head_sha256`, leaves Edit mode and marks dependent runs out of date. Unchanged content writes nothing; a failed commit keeps the draft and says why (built).
4. **Discard** (`Esc`). Drops the draft with no writes (built; a visible Discard button is planned).
5. **History and branching** (planned). Choosing an older revision from the history menu sets `head_sha256` to it; committing from there starts a branch whose parent is that revision.

---

## 5. Dataflow Graph and `[[StarlarkRuntime]]` Execution

### Connections (built)

* **Table → Code:** an input. Its `binding` comes from the source table's title (`Orders` → `orders`), made unique per Code block with `_2`; untitled tables are `table_<id>`. Connected today through the Code block's **Inputs** menu; drag-to-connect ports are planned.
* **Code → Table:** an output, created by runs. A Code block can feed several `derived` tables, one per output key.
* **Text → any:** annotation only.
* **No cycles:** Lua checks reachability before adding an arrow; tables computed from a Code block are greyed out in its Inputs menu.

### Starlark contract (built)

```python
def transform(inputs):
    rows = []
    for r in inputs.orders.rows:            # each row is a dict
        rows.append([r["sku"], r["qty"], r["qty"] * r["unit_price"]])
    return table(columns=["sku", "qty", "line_total"], rows=rows)
```

* `inputs.<binding>` exposes `.columns` (names in order), `.rows` (list of dicts) and `.row_count()`.
* `table(columns, rows)` builds a result; rows may be lists or dicts.
* Return a table (output `result`) or a dict of tables (one output per key). Each output is typed with the same rules as user tables.
* The user's source is evaluated first and `transform` is called from Rust, so error lines match the Code block (`transform.star:LINE:COL`).
* **Sandbox:** no filesystem, network, clock or randomness. Recursion (direct, mutual, lambdas, nested functions), `while` and `load()` are rejected before running (`starlark_rules.rs`). Limits per run: 500,000 ticks, 64 MB heap, 64 call frames.
* **Planned helpers:** table methods `filter`, `map`, `select`, `group_by`, `sort_by` and `join` (`inputs.orders.filter(fn)`), implemented without recursion and named so they do not clash with Starlark's list builtins.

### Execution and caching (built)

* Inputs and code are read by hash on the worker thread, so only committed objects reach Starlark.
* Cache key: `sha256(code_sha256 + sorted((binding, input_sha256)))`. A repeated run is served from the cache (`✓ cached`).
* Each output is committed with `parent_sha256` set to its block's previous head. A key with no output block yet gets a new identity from the worker, and Lua places a derived block for it, so the first result is the block's first revision. Outputs a run no longer returns keep their rows, and the status warns about them.
* Run status (written by Lua): not run yet, running…, `✓ done · 6 rows × 4 cols · 3 ms`, `✓ cached`, failed, out of date. A run becomes out of date when its code or an input is committed again, an input is added or removed, or an upstream result changes.

---

## 6. Two Views: `[[SpatialCanvas]]` and `[[LinearView]]`

Both views read the same Lua document. Switching never changes coordinates, hashes or arrows.

```
   SPATIAL CANVAS                              FLOW (LINEAR VIEW)
+-----------------------+              +-----------------------------+
| [Have Table] ---+     |              | [Table: Orders (have)]      |
|                 v     |              +--------------+--------------+
| [Text Note]  [Code]   |                             |
|                 |     |              +--------------v--------------+
| [Want Table]  [Derived]              | [Code: Line totals]         |
+-----------------------+              +--------------+--------------+
                                                      |
                                       +--------------v--------------+
                                       | [Table: Line totals]  ✓     |
                                       +-----------------------------+
```

### Spatial canvas

* Unbounded plane; blocks may cross `(0, 0)` (built).
* Pan by dragging the origin handle, middle-drag, `Space` + drag or scrolling; **Fit all** and **Actual size**; faint edge arrows toward off-screen blocks; **Align** stacks blocks by creation order (built).
* Planned: cursor-centred wheel zoom, snap to grid, marquee and `Shift+Click` selection, 8-handle resize, hiding with a drawer of hidden blocks and stub indicators for arrows to hidden blocks.

### Flow view (built)

* Lua computes longest-path ranks: sources first, Code blocks by dependency depth, then derived and want tables.
* Centred, scrollable column of compact titled cards with status; connections in the gaps, longer ones routed through a side gutter; hover a connection to highlight its endpoints and binding.
* Editing, commits and runs work in Flow.
* Planned: notes placed next to the blocks they describe; an animated switch.
* Known bug: card contents are squeezed to the right edge and egui reports widget ID clashes between cards (seen in the `--demo` Flow screenshot).

### Flow as a notebook (planned)

Flow should read like a simple Jupyter notebook that an analyst can use without being overwhelmed. Unlike Jupyter, there is no shared kernel: each cell reads only its explicit, committed inputs, so running cells out of order can never give a different answer.

* **Cells, top to bottom:** notes, tables and Code blocks in dependency order. Each Code cell's outputs appear directly under it, as Jupyter shows output under a cell, with a bounded preview (about 10 rows), row and column counts, and **Show all**.
* **One obvious action per cell:** **Run** (or the run status) is the only prominent control; snippets, delete and history live in a `⋯` menu.
* **Inputs as chips, not lines:** "reads: Orders · Products" above the code, clickable to jump. Connection lines appear only on hover or focus.
* **Calm layout:** a single column up to about 960 points wide, left-aligned titles, consistent spacing, collapsible code and outputs, errors expanded automatically.
* **Keys like Jupyter:** `Shift+Enter` commits, runs and moves to the next cell; `Alt+Enter` also inserts a cell below; `↑`/`↓` move between cells when nothing is being edited.
* **Simple mode:** hashes, block numbers and role words are hidden behind View → Show technical details; labels use plain words ("Step 2", "Starting data", "Expected result").

```
+--------------------------------------------------+
| STARTING DATA   Orders · 6 rows                  |   pinned Have
|  order_id  customer  sku    qty  unit_price      |
+--------------------------------------------------+
| STEP 1  Keep paid orders          ▶ Run  ✓ 4 ms  |
|  reads: Orders                                   |
|  [ keep rows where status = "paid" ]  Show code  |
|  → Paid orders · 5 rows · 2 of 4 want columns    |
+--------------------------------------------------+
| STEP 2  Add line_total            ▶ Run  ✓ 3 ms  |
|  reads: Paid orders                              |
|  [ line_total = qty * unit_price ]    Show code  |
|  → Line totals · 5 rows · 4 of 4 want columns    |
+--------------------------------------------------+
|                 + Add step                       |
+--------------------------------------------------+
| EXPECTED RESULT  Expected totals · 5 rows        |   pinned Want
+--------------------------------------------------+
| ✗ 4 of 4 columns · 4 of 5 rows · 95% of cells    |   goal bar
|   Next: rows differ in line_total → Show diff    |
+--------------------------------------------------+
```

---

## 7. Specification by Example: the `[[HaveWantContract]]`

The contract turns a canvas into executable examples: tables that say what you have and what you want, and code that must turn one into the other exactly. It should feel like a test runner whose tests are tables. **Build it for one person playing both parts first**; sharing between a domain expert and a developer comes later.

### Roles and exact matching (built)

* `have` marks starting data; `want` marks the expected result; `derived` tables are produced by runs.
* After every change, Lua's `refresh_view` compares hashes. A derived table whose `head_sha256` equals a want table's shows `✓ VERIFIED`, and so does the want table; hovering shows which table matches. An unmatched want table shows "no match yet".
* Equal hashes mean the same columns in the same order, the same types and the same rows in the same order. `4` and `"4"` differ.
* `table_diff.rs` already computes structured differences (missing or extra columns, type and order mismatches, row counts, cell `expected` vs `actual`), but the UI does not call it yet.

### Design: roles on blocks, Examples as groups (planned)

* **Roles stay per block.** A role says what one table means, so it is set with a picker in the header, never inferred from where the block sits. A table's meaning must not change because it was nudged.
* **An Example frame groups one scenario:** its have tables, its want tables and its notes, in two lanes (Have | Want). Creating or dropping a table in a lane sets its role.
* **Membership is stored, not computed from geometry.** `.canvas.yaml` gets an `examples` list with each Example's title, layout and member UUIDs. Dragging a block into or out of a frame changes membership with a visible cue; moving the frame moves its members. A lasso selection can be turned into an Example, but only creates it.
* **Examples are test cases.** A Code block wired to Examples runs once per Example, binding each Example's have tables by title, so the same code runs on every case. Each Example shows its run's result in an "actual" slot next to its want table, compared with it. This gives explicit pairing, several cases per transform (`2 of 3 examples verified`) and a natural place for the diff.
* **Nothing new is hashed.** Examples are layout and membership; deleting one can keep its tables.

```yaml
examples:                           # planned
- id: example-1
  title: Refunds are negative
  x: 100
  y: 900
  width: 800
  height: 300
  members: [019b…c004, 019b…b722]  # have and want tables, notes
  compare: exact                    # planned options: any row order, any column order, round floats
```

### The loop (planned)

1. **Author:** create an Example, fill the have and want tables (start the want from the have's columns), add notes on rules and edge cases.
2. **Scaffold:** generate a `transform` that returns the want's columns with `TODO` values.
3. **Run:** one run per wired Example, in the worker pool, cached per Example.
4. **See the gap:** a summary (`✗ 2 of 3 rows differ · missing column total`), red and green cell highlights, a side-by-side view, and type mismatches explained in words.
5. **Fix and repeat** until every Example shows `✓`.
6. **Keep it honest:** a pass becomes stale when a want, a have or the code changes; "Accept actual as want" commits a new want revision only after showing the diff and confirming; a headless `canvas verify <folder>` runs everything and exits non-zero on failure for CI.

### Bridge: from Have to Want, one step at a time (planned)

A **bridge** is the notebook form of the Have/Want loop for analysts: the starting data is pinned at the top, the expected result at the bottom, and the analyst fills in small steps between them until the bottom turns green. It is the same document as everywhere else, with no special block kinds.

* **Model:** an Example (its have and want tables) plus an ordered list of steps, which are ordinary Code blocks connected in a chain by ordinary arrows. The last step's output is paired with the Want explicitly, and the pairing is updated, with a status line, when steps are added, removed or reordered.

```yaml
bridges:                            # planned
- id: bridge-1
  title: Order line totals
  example: example-1                # have and want tables
  steps: [019b…e910, 019b…a311]     # Code blocks, in order
  auto_run: true
```

* **Adding a step** between A and B creates explicit arrows A → new → B. A step reads the previous result as a named input ("reads: Paid orders"), so nothing is implicit and the Canvas view shows the same chain.
* **Seeing progress:** a goal bar under the Want summarizes the diff between the last output and the Want (columns, rows, % of cells) and opens the full diff. Each step's output shows how many want columns it already has with matching values, so the analyst sees which step helped.
* **Suggested next step:** rules over the diff propose one-click steps in plain words: missing column → add column; extra rows → keep matching rows; fewer rows with totals → group and sum; extra columns → choose columns; same rows in another order → sort. Suggestions never insert anything without a click.
* **Form steps:** common operations (filter, add column, choose and rename, group and sum, join, sort) are small forms that write plain Starlark from the snippet library. **Show code** reveals and edits it; a hand-edited step stays a code step. Analysts can finish without writing code; developers see exactly what runs.
* **Automatic runs:** in a bridge, committing a step reruns the steps after it (cached, committed code only). A visible toggle turns this off.
* **Several cases:** a case switcher runs the same steps against each Example of the bridge (`2 of 3 pass`).

**What a PM would hold the line on:**

* *User and job:* an analyst who knows what the result should look like but not how to code it. Job: "turn this export into that report, and know it is right".
* *First slice:* New bridge, pinned Have/Want, + Add step with code steps, inline outputs, goal bar, explicit pairing. Then suggestions and form steps, which are what make it feel easy.
* *Success measure:* someone who has never seen Starlark takes the example bridge from ✗ to ✓ in ten minutes; secondary, the share of bridges that reach ✓.
* *Not now:* branching inside a bridge, charts, sharing and multiplayer, fuzzy or "close enough" matching beyond the declared comparison options.
* *Risks:* exact matching frustrates people over float rounding and row order, so comparison options (below) should come early; form steps can grow without end, so keep six and route the rest to code.

**What UX would insist on:**

* Progressive disclosure: one primary action per step, technical details one hover away, errors expanded only when they happen.
* The goal is always visible: the Want and the goal bar never scroll out of reach on a long page.
* Plain words over jargon, and every red state offers a next action.
* Nothing moves under the user: inserting or reordering steps animates, says what changed and can be undone.
* Keyboard first, Jupyter muscle memory, and readable at 67% to 200% UI scale.

### Comparison options (planned)

Exact match is the default. A want table may declare relaxations that are applied to both sides before hashing (ignore row order, ignore column order, round floats to N places); any relaxation is shown on the badge (`✓ VERIFIED · any row order`), so a pass never hides what it ignored.

### Later, with sharing

Hidden examples a domain expert keeps back; notes pinned to cells; who changed a want after it passed; exported reports for people without the app.

---

## 8. Roadmap

1. **Core shell and immutable storage.** Done: canonical JSON, CAS, manifest, Lua document, canvas, commit gate. Open: wheel zoom, resize handles, hiding.
2. **Dataflow and Starlark.** Done: Inputs menu wiring, cycle checks, sandboxed workers, cache, multi-output, run status. Open: drag-to-connect ports, table helpers, cancel, draft preview.
3. **Flow view and Have/Want.** Done: Flow view, roles, exact-hash `VERIFIED`, diff engine. Next: fix the Flow card layout, role picker, Example frames, per-Example runs, diff in the UI.
4. **Analyst notebook.** Flow as a notebook (inline outputs, chips, simple mode, Jupyter keys), then bridges: pinned Have and Want, + Add step, goal bar, suggested next steps and form steps.
5. **History and polish.** Done: file drop import, UI scale, example canvas. Open: history menu and branching, level-of-detail cards, shortcuts overlay and command palette, editor features (line numbers, highlighting, indentation keys).

Immutable revisions in `[[ContentAddressedStorage]]` via `[[CanonicalJson]]`, layout and roles in a readable `[[YamlManifest]]`, deterministic `[[StarlarkRuntime]]` runs and a Lua-owned document behind a thin `[[RustLuaHost]]` give one workflow from "here is what I have and want" to code that is verified against it exactly.
