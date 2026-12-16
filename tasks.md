
Task list for the desktop app: a native Rust host (`eframe` and `egui`) with an embedded `mlua` state engine, hermetic `starlark-rust` execution, RFC 8785 canonical JSON hashing, immutable `.objects/sha256/` storage and a human-readable `.canvas.yaml` workspace file.

Ground rules: write app logic in Lua wherever possible: interaction state, behavior, labels, visibility and prioritization decisions belong in Lua. Rust provides rendering and geometry primitives, hashing, storage, table typing and Starlark execution; pass decisions through the existing message and snapshot boundary. Apply this to the HaveWant, FlowNotebook and arrow work below. Each section starts with a one-line summary of finished work (details are in git history); the numbered items are what is left.

Next up — prioritize HaveWant and a FlowNotebook that looks and works like a useful analyst notebook. Build and validate these slices in order; keep Canvas and Flow on the same document:
1. Make one Have → Want loop understandable end to end: FlowNotebook 1–4 and 35 (inputs, code, outputs and notes in meaningful sections) and HaveWantContract 8–10 (inline highlights, full side-by-side tables, actionable type explanations). The bridge goal now opens a difference-by-difference comparison and rejects stale or failed results (FlowNotebook 18).
2. Make dependencies readable and quiet: Directed Graph and Arrow Wiring Engine 4–8 for Canvas, and FlowNotebook 7 and 39 for Flow. Keep connections discoverable by pointer and keyboard, and check crowded, branching and zoomed layouts before calling this done.
3. Make multiple cases real: HaveWantContract 4–6 and 17–18 (explicit Example bindings, one run per case, per-case results and stale status), then FlowNotebook 12 and 26 (case grouping and switcher). Do not imply multiple cases are verified before each has run.
4. Polish the notebook workflow: FlowNotebook 19, 22, 24–25, 27 and 36–38 (progress, approachable step editing and keys, simple labels, outline/rail, wide tables and stable scrolling). Complete validation 13–14 and the task 28 usability walkthrough across these slices, not only at the end.
Quick wins after the analyst workflow (small, high value): UiFriendliness 43 (`Ctrl+S` notice), 39 (slim toolbar), 37 (readable tables), 31 (view-only sort and filter), 33 (reload from file), 36 (what changed after a re-run), 23 (Run all out of date).
Done along the way: FlowNotebook 15 (card layout fix), an e2e test fixing the exercise in Flow across view switches and a reopen (validation 13, partial), UI scale/window persistence (UiFriendliness 1), HaveWantContract 3 (role picker in the block header, roles and explanations in Lua), YamlManifest 3 + HaveWantContract 1 (the `examples` schema entry, validation and an Example frame with two lanes), HaveWantContract 7 (`host.diff_tables` in Rust, Lua formats `✗ 2 of 3 rows differ · missing column total` on the want badge with the compared table in the hover hint), FlowNotebook 29–34 (Flow layout cleanup: centred column, chips + hover-only lines, quiet headers, left-aligned notes with paragraph-aware **more**, one table style with 5-row preview, clickable status gutter), and visual-noise cleanup (simple labels in Lua with technical details in `detail` and View → Show technical details; hover-only grips, faded header buttons and role coloured edge on Canvas; binding labels and off-screen `#id` text only on hover; neutral Flow hover lines; Align/Fit all/Actual size and Make example moved into menus). Analyst workflow slice now done: HaveWantContract 1–2 finish (dragging an Example frame moves its members; "Make example from selection" asks for the role of each table still on the default role, with the question state in Lua), FlowNotebook 16–18 + 21 (New bridge in File and on the empty canvas; pinned Have/Want, paired Want shown as "Compared with: …", goal bar, + Add step / Remove / reorder, bridge saved in `.canvas.yaml`), FlowNotebook 20 + 22 (suggestions from the diff applied with one click; form steps writing Starlark from `lua/snippets.lua`), FlowNotebook 28 (bridge on the example canvas — Orders → Expected line totals with one empty step — and an e2e test applying the suggestions in order to ✓), HaveWantContract 18 (`canvas verify <folder>` runs every Code block and reports each bridge goal, exiting non-zero on a failure), FlowNotebook 23 (auto-run of later steps after a step is committed, with a toggle in the bridge header), and fixes found on the way (float cells are passed to Starlark with their decimal point, so a float column stays a float column when read back).

* Desktop Shell and [[EguiRenderer]]
Done: `eframe` window with native HiDPI scale combined with the Lua zoom; bundled proportional and monospace fonts, with a test that every symbol drawn has a glyph.
1. [ ] Implement the immediate-mode frame loop that forwards mouse, keyboard, and drag-and-drop events to the Lua application layer.
2. [ ] Build custom `egui::Painter` routines for drawing block frames, selection borders, port sockets, and smooth cubic Bezier arrows. (Bezier arrows with binding labels are done: blue for inputs, green for results.)
3. [ ] Add semantic level-of-detail rendering when `zoom < 0.45` so distant blocks render compact cards showing only title, type badge, role, and hash prefix.
4. [ ] Implement viewport frustum culling so off-screen blocks and arrows skip widget layout and tessellation during frame rendering.


* UI Responsiveness and [[Watchdog]]
Done: Starlark runs, their input reads, and object writes are off the UI thread; a frame watchdog warns past 50 ms with per-phase timings and exits with a report in `logs/watchdog.log` past 2 s (thresholds set by environment variables). Table typing and content hashing during commit still run on the UI thread.
1. [ ] Send incremental snapshot changes instead of the whole document. (Done: idle frames reuse the last snapshot; batches and finished runs invalidate it.)
2. [ ] Add a debug overlay (toggle with `F12`) showing frame time, per-phase timings, snapshot size and runs in flight.
3. [ ] Add a scripted `--demo` mode that drives the app through a fixed set of messages, saves a screenshot and exits. It fails if any frame exceeds the budget, so it can catch visual and speed regressions in CI.
4. [ ] Establish repeatable frame budgets for large tables (10,000 rows) across target machines; move table typing to a worker thread if it exceeds the budget. (Done: opt-in stress test measures commits, edits, snapshots and virtualized rendering; `CANVAS_STRESS_BUDGET_MS` can enforce a limit. It is not yet a multi-machine CI guarantee.)


* Embedded [[MluaStateEngine]] and Host Bridge
Done: sandboxed Lua VM; Lua is the sole mutable owner of blocks, drafts, camera and dataflow (arrows, cycle check, run queue, status), and computes every label in `refresh_view`; batched typed messages in, read-only snapshots out; script errors shown as toasts; empty Lua tables read as lists; `Start::Example` / `Start::Blank`, with tests starting blank; reducer tests.
1. [ ] Expose typed Rust userdata handles and FFI functions to Lua for reading objects. (Done: `store:commit`, `host.new_uuid`, `host.binding_name`, the run queue, and `require` for embedded Lua files.)
2. [ ] Maintain the authoritative in-memory document state in Lua, including viewport camera coordinates, active selection sets, tool modes, and modal dialogs.
3. [ ] Implement an undo and redo command stack in Lua for spatial operations (moving, resizing, hiding, and wiring blocks) without mutating immutable content hashes. (Done: up to 50 block deletions and their connections can be undone in the current session; other operations and redo remain.)
4. [ ] Move selection, tool modes, and modal state into Lua; keep Rust's document data as a generated read-only render snapshot.
5. [ ] Move the rules still decided in Rust into Lua: keyboard mapping and the minimum block size (Lua clamps to 100, `canvas.rs` to 84). (Done: table row, column, cell and header edits are messages handled by Lua; Lua chooses Run availability, Run/Input hints and the empty-table hint. Numeric-column metadata uses the shared Rust table parser once per snapshot.)


* RFC 8785 [[CanonicalJson]] and Identity Generator
Done: UUIDv7 block IDs; RFC 8785 serializer with float normalization (`-0.0` → `0`, `NaN` and `Infinity` rejected); SHA-256 content IDs; payload schemas for `text`, `code` and `table` that exclude layout; tests that differently formatted CSV and JSON give identical hashes. No open tasks.


* Immutable [[ContentAddressedStorage]] Backend
Done: sharded `.objects/sha256/` layout; atomic, read-only, deduplicated writes on a background writer thread that finishes before exit; full object envelope (`schema_version`, `uuid`, `sha256`, `parent_sha256`, `kind`, `created_at`, `payload`); 256-object cache; float cells round-trip despite serde_json's `arbitrary_precision`.
1. [ ] Implement `parent_sha256` chain traversal queries so the UI can reconstruct the complete revision lineage of any block.
2. [ ] Switch the object cache to true LRU if evictions show up in profiles.
3. [ ] Add a `gc` command that lists objects no block's history reaches (deleted blocks leave their objects behind) and removes them only after confirmation. Keep everything reachable through `parent_sha256`.


* Human-Readable [[YamlManifest]] Serializer
Done: `.canvas.yaml` schema (viewport, blocks with role and layout, arrows with bindings), saved atomically on a debounced background writer after objects are flushed, and restored on reopening; layout coordinates saved as whole numbers.
1. [ ] Add schema validation and helpful line-number diagnostics when loading `.canvas.yaml` files edited manually by users in external text editors. (Done: version, IDs, hashes, geometry, arrow references and object kind checks; YAML syntax errors include locations. Open: locations for semantic errors.)
2. [ ] Support workspace export helpers that write snapshot CSV or JSON files into an optional `exports/` folder for external tools.
3. [x] Add the `examples` list (title, layout, member UUIDs, comparison options) to the schema and validation, as sketched in `spec.md` §7. Needed by [[HaveWantContract]] task 1. Done: `examples` entries with id, title, layout, member UUIDs and `compare: exact`; validation rejects unknown or repeated members and duplicate ids; Lua exports/imports membership and an older file without `examples` still loads.
4. [ ] Detect `.canvas.yaml` changed on disk while the app is open (by Git or an editor) and offer to reload instead of overwriting it on the next save.


* Tabular Ingestion and Normalization Pipeline
Done: CSV (delimiter detection, headers, UTF-8 checks) and JSON (row objects or column maps) import; one type inference for typed, imported and Starlark tables (`007` stays text, re-committing gives the same hash); canonical `columns` plus `rows`; drag-and-drop of `.csv`, `.tsv` and `.json` onto the canvas, parsed in the background.
1. [ ] Build a lightweight grid editor for table blocks allowing users to edit cell values, add or rename columns, and insert or delete rows in `Edit` mode.


* Block State Machine and [[CommitGate]]
Done: drafts are isolated copies until commit; commit links `parent_sha256`, keeps the draft and explains why on failure, and writes nothing when unchanged; toolbar buttons create `text`, `code` and `table` blocks.
1. [ ] Implement the two-state block lifecycle (`Read` mode by default and `Edit` mode on double-click or `Enter`). (The pencil button works; double-click and `Enter` are still open.)
2. [ ] Render a header bar on every block in `Read` mode showing its title, role badge, short hash prefix, hide toggle, and revision history menu. (Done: kind, id, role and 8-character hash. Open: hide toggle and history menu.)
3. [ ] Highlight blocks in `Edit` mode with a distinct border accent and display explicit `Commit` (`Ctrl+Enter`) and `Discard` (`Esc`) action buttons. (The blue accent and the `✓` commit button are done; a visible Discard button is still open.)
4. [ ] Implement revision checkout from the block history menu so users can inspect older `parent_sha256` snapshots or branch a new edit from any historical state.


* Interactive [[SpatialCanvas]] Controller
Done: drag the origin to pan, edge arrows for off-screen blocks; Align stacks blocks by creation order.
1. [ ] Implement smooth mouse-wheel zooming centered on the cursor position alongside middle-mouse and spacebar-drag canvas panning.
2. [ ] Add optional dot-grid background rendering and configurable snap-to-grid alignment during block movement and resizing.
3. [ ] Build multi-block selection via click-and-drag marquee boxes and `Shift+Click` toggling for group dragging.
4. [ ] Implement 8-handle bounding-box resizing with minimum width and height constraints tailored to `text`, `code`, and `table` blocks.
5. [ ] Implement block hiding (`hidden: true`) with a collapsible sidebar drawer listing hidden blocks for one-click restoration.
6. [ ] Render subtle stub indicators on visible blocks when an incoming or outgoing arrow connects to a hidden neighbor.


* Directed Graph and Arrow Wiring Engine
Done: typing rules (`table -> code`, `code -> table`, `text -> any`); cycle check in Lua before an arrow is added; one Code block can feed several derived tables by output key.
Keep connection selection, visibility, emphasis and accessible labels in Lua wherever possible; Rust may calculate and draw routes and hit-test geometry, reporting interaction through messages.
1. [ ] Render input and output anchor ports on block edges and support interactive click-and-drag arrow creation between ports. (For now, a Code block's **Inputs** menu connects tables.)
2. [ ] Auto-generate sanitized Starlark parameter identifiers for new `table -> code` arrows from the source table title and allow inline renaming of `binding` labels. (Done in Lua: `Orders` becomes `inputs.orders`, unique per Code block with `_2`, untitled tables are `table_<id>`. Open: editing titles in the UI and renaming bindings.)
3. [ ] Highlight upstream and downstream dependency chains when hovering or selecting a block or arrow. (Done: hovering a connection highlights both endpoints and shows its binding.)
4. [ ] Make Canvas routing avoid unrelated block interiors and reduce crossings: choose appropriate block sides, distribute attachment points for fan-in and fan-out, and route around obstacles with clearance. Use stable lanes based on connection identity rather than array position; keep paths stable when an unrelated arrow is added or removed. Prefer short, legible routes; when space is insufficient, keep endpoints discoverable and avoid pretending every crossing can be eliminated.
5. [ ] Reduce Canvas noise while preserving the graph: draw inactive connections subtly, emphasize the hovered, focused or selected connection and its endpoints, and offer an explicit way to show all connections at full emphasis. Make direction clear at the destination with a legible arrowhead; do not rely on color alone. Ensure overlapping paths can still be individually targeted, including by keyboard or a connection list.
6. [ ] Place binding labels only for the active connection, on a clear segment or in a nearby callout that does not cover a block or another label. Show source, destination and binding in accessible text, with a click or keyboard action to inspect or jump to either endpoint. Retain off-screen destination cues.
7. [ ] Define zoom and dense-graph behavior: keep lines, arrowheads, hit targets and focus indicators readable at supported zoom levels; when routes or labels cannot fit, use a compact count or connection list instead of stacking indistinguishable lines. Preserve access to each connection and its direction.
8. [ ] Verify routing and interaction with branching, shared inputs, multiple outputs, overlapping and closely spaced blocks, long edges, off-screen endpoints and more connections than available lanes. Add geometry tests for obstacle avoidance, stable routes and distinct endpoints, plus screenshot and pointer/keyboard checks at narrow and wide windows and 67%, 100% and 200% UI scale. Check that graph data and saved positions never change as a result of drawing.


* Hermetic [[StarlarkRuntime]] Execution Worker
Done: hermetic `starlark-rust` (no filesystem, network, clock or randomness) on worker threads; `inputs` struct with `.columns`, `.rows`, `.row_count()`; inputs and code read by hash on the worker, so only committed objects reach Starlark; execution cache key; outputs committed with parent links; errors at the user's own line numbers; recursion, `load()` and `while` rejected before running, stack capped at 64; every returned table named (`result` or dict keys); run time measured.
1. [ ] Implement built-in functional table helpers in Rust (`filter`, `map`, `select`, `group_by`, `sort_by`, and `join`) callable from Starlark scripts. Make them methods on input tables (`inputs.orders.filter(fn)`) so they don't clash with the built-in `map` and `filter` for lists, and implement them without recursion.


* [[CodeBlock]] Editing and Running Experience
What users expect, taken from code editors and notebooks: code is top-left aligned in monospace, never centered, with lines kept intact; errors point at a line they can find; running is one obvious action, and its status is always visible.
Done: monospace, top-left, unwrapped code; footer with **▶ Run**, **Inputs** menu and status; scrollable error panel starting with `transform.star:LINE:COL`; derived tables created and updated by runs; "out of date" marking; `Ctrl+Shift+Enter` commits and runs; run summary (`✓ done · 6 rows × 4 cols · 3 ms`); starter snippets in `lua/snippets.lua`.
1. [ ] Show line numbers in a gutter in both Read and Edit mode.
2. [ ] Click an error's location to open the editor with the failing line highlighted and the cursor on it.
3. [ ] Highlight Starlark syntax (keywords, strings, numbers, comments, `inputs.*` names) with an egui `LayoutJob`, cached by source hash.
4. [ ] Editor keys: `Tab` and `Shift+Tab` indent and dedent by 4 spaces (never a tab character), `Enter` keeps the indent and adds one after `:`, and `Ctrl+/` comments lines in and out.
5. [ ] Show column types in the input strip above the code, such as `inputs.orders · 6 rows · sku:string qty:int`. (Done: names and row counts. Open: types, which need `store:commit` and run results to pass them to Lua.)
6. [ ] Suggest `inputs.<binding>` names and column names from connected tables while typing.
7. [ ] Allow cancelling a run: the worker checks a cancel flag between statements. The tick limit still bounds every run.
8. [ ] Preview a draft: run uncommitted code into a temporary preview under the editor. It is never written to `.objects/` and never feeds other blocks, so the commit gate holds.
9. [ ] Grow a Code block to fit its lines, up to a maximum height, and keep the footer and error panel inside the block when it is resized.
10. [ ] Show binding labels on short arrows. (Done: vertically stacked blocks use top/bottom anchors with labels in the gap. Open: labels that do not fit between overlapping horizontal blocks.)


* Topological [[LinearView]] Layout Solver
Done: longest-path rank solver in Lua; centered, scrollable Flow view with compact cards, vertical connections and a side gutter for long ones; editing, commit and runs work in Flow without moving saved coordinates.
1. [ ] Animate the Canvas / Flow toggle. (The toggle works over the same document; the switch is instant.)
2. [ ] Group `text` annotation blocks directly adjacent to the blocks they document inside the vertical flow.


* [[FlowNotebook]] and Progressive Disclosure
Make Flow feel like a notebook: read a short explanation, inspect inputs, run code, and see its results nearby. Keep Canvas and Flow as views of the same Lua-owned document; the dependency graph, committed revisions and explicit `inputs` remain authoritative. Display order must not introduce a shared mutable notebook kernel or silently change what code reads. Build the first four tasks as a usable slice before adding more controls.
Build order: follow the prioritized analyst workflow at the top of this file. The first bridge slice is in place; finish the readable single-case loop and calm, usable Flow before adding multi-case support and further polish. Measure it by one question: can someone who has never seen Starlark take the example bridge from ✗ to ✓ in ten minutes?

Core reading and running:
1. [ ] Project the existing blocks into notebook sections in dependency order: input tables and notes, a Code cell, then its derived outputs. Keep independent branches recognizable. A shared input or output still has one underlying block; references elsewhere jump to it rather than creating another editable copy. Define a stable fallback for unconnected blocks.
2. [ ] Give each Code cell a clear title, one prominent **Run** action, and a concise status (not run, running, done, stale or failed). Put less frequent actions such as snippets, delete and history in an accessible menu; always leave Edit/Commit/Discard discoverable when relevant.
3. [ ] Show each output immediately after its producing Code cell, with its binding name, row/column count and run status. Keep multiple named outputs distinct. A failed or stale run must remain visible and must not present older results as current; allow the user to expand the error and jump to its source line (see CodeBlock task 2).
4. [ ] Show connected inputs as short, labelled chips with a way to inspect or jump to the source. Explain an empty input list without implying that inputs are required. Keep bindings explicit and show where a shared input comes from.

Keep the page calm:
5. [ ] Show a bounded table preview and row/column counts by default, with **Show all** or an equivalent way to inspect the full table. Virtualize long tables; collapsing or expanding a preview must not change its data or hide a failing status.
6. [ ] Let users collapse and expand notes, code, inputs and outputs independently. Start with sensible defaults: show the next action and a small result preview, and expand errors automatically. Preserve the user's choices while switching views; store any persistent view preferences separately from content revisions.
7. [~] Keep Flow quiet and make dependencies easy to follow: show input/output chips by default and reveal only the active cell’s connections on hover or keyboard focus. Route long paths through available margin without crossing cards or placing labels over content; distinguish multiple connections and expose each binding, direction and destination through keyboard-accessible chips or a connection list. (Done: chips and hover-only lines. Open: keyboard focus, reliable routing and label placement in crowded or narrow layouts, and accessible navigation.)
8. [ ] Add a compact outline of sections and a jump-to-block action for long flows. Keep search and filters optional, show when a filter is active, and make it clear when a failing or stale item is outside the current filter.

Editing and safety:
9. [ ] Keep editing, drafts and commits on the same blocks used by Canvas. Switching views or collapsing a cell must preserve its draft and focus context; **Discard** restores committed content. Running a draft requires the existing explicit commit-and-run action, and switching views must not move the saved canvas positions.
10. [ ] Provide a way to add a note, table or Code cell at the current location in Flow without implying a dependency that has not been connected. Make connection and role choices explicit; deletion uses the existing confirmation and undo behavior.
11. [ ] Make notebook actions keyboard- and screen-reader-accessible, with visible focus, meaningful cell names and status announcements. Reuse the shared keymap (UiFriendliness task 17); editing a text field must not trigger page-level shortcuts.
12. [ ] Once Example frames exist (Have/Want tasks 1–6), group each case's have, want, actual and verification status in Flow using the stored membership and pairing. Surface mismatches and a path to the diff without inferring a pairing from layout or equal hashes.

Have → Want bridge (the analyst workflow, see `spec.md` §7 "Bridge"):
The goal: an analyst sees their starting data at the top and the result they expect at the bottom, and adds small steps in between until the bottom says ✓. Each step shows its result right under it, and the page always says how far the last result is from the Want and what to try next.
15. [x] Fix the Flow card layout first: in the `--demo` screenshot, card contents are squeezed into a narrow strip at the right edge, and egui reports "First use of ScrollArea ID" / "widget ID" clashes. Give every card's scroll areas and widgets IDs salted with the block ID, and lay content out at the card's full width. Done: Flow cards now use `allocate_ui_with_layout` with fixed width, `push_id` with block ID for all inner widgets, and ScrollArea salts include block ID via `render_block_content` and `render_code_footer`.
16. [x] Add **New bridge** (File menu and empty-canvas hint): pick or drop a Have table and a Want table (or type them), and get a Flow page with the Have pinned at the top, the Want pinned at the bottom, and one empty step between them. Store it as an Example plus an ordered list of steps (`spec.md` §7). Done: File → New bridge and the empty-canvas button create an Example (or use one given by id from Lua) plus a bridge with one empty Code step; the Flow page pins Have in the top panel, Want + goal in the bottom panel, steps in the middle; bridges are saved in `.canvas.yaml` by UUID and restored.
17. [x] Pair the last step's output with the Want automatically and visibly ("Compared with: Expected totals"), and keep the pairing when steps are added, removed or reordered. Stored explicitly, never inferred from hashes. Done: `bridge.want` is stored by block id and exported/restored by UUID; the Flow header shows "Compared with: <want title>"; adding, removing, reordering and re-running steps keep it; if the want table is deleted the first want of the Example takes its place and the status line says so.
18. [~] Add a goal bar pinned to the bottom of the page: `✗ 2 of 4 columns · 5 of 6 rows · 83% of cells match`, turning into `✓ Matches Expected totals`. Click it to open the diff (Have/Want tasks 7–9). Done: the bottom panel of the bridge page shows the goal bar from Lua (`✗ 2 of 4 columns match · 5 of 6 rows match · 83% of cells match` / `✓ Matches <want>` / `Not run yet`). The goal and **Show differences** open the paired difference navigator; full side-by-side tables remain in HaveWant 9. Failed, running, stale and no-longer-returned results do not show as current.
19. [~] Show per-step progress: a small chip on each step's output saying how many Want columns it already has with matching values (`2 of 4 want columns`), so the analyst can see which step moved them closer and which made things worse. Done: Lua computes `step_chips` from the diff (`3 of 4 want columns match · 75% of cells`, `✓ matches the want`) and Flow shows a chip under each step. Open: chips on the Canvas and in the outline.
20. [x] Suggest the next step from the diff, in plain words with one click to insert it: a Want column is missing → "Add column `line_total`"; extra rows → "Keep only matching rows"; fewer rows and a column of totals → "Group and sum"; extra columns → "Choose columns"; same rows in another order → "Sort". Suggestions are hints; nothing is inserted without a click. Done: Lua builds the suggestions from `host.diff_tables` (plus "Start from the <Have> columns" when the first step is still empty, which fills that step in); the goal panel shows them as buttons and clicking one inserts the step with generated Starlark; the column name from the want is passed to the add-column form, and id-like number columns are skipped when guessing the expression.
21. [x] Add **+ Add step** between steps and above the Want. Inserting between A and B creates explicit connections (A's output → new step → B), says so in the status line, and can be undone. The new step reads the previous result as a named input chip ("reads: Paid orders"). Done: `+ Add step` rows sit above the first step and after every step; Lua wires A's output → new step → B and says what was added and what it reads; Remove takes a step out (its block stays on the Canvas); ↑/↓ reorder; the chain is re-wired after every change.
22. [~] Offer form steps for the common operations (keep rows where…, add column = expression, choose and rename columns, group and sum, join with another table, sort). Each form writes plain Starlark from `lua/snippets.lua`, and **Show code** reveals and lets you edit it. Once edited by hand, the step stays a code step (with a note saying so). Done: `snippets.form(kind, context, fields)` writes the six forms; the `+ Add step` menu opens a small form dialog (column, operator, value; expression; column checkboxes; sort direction) and inserts the step in edit mode so the code is visible and editable. Open: renaming columns in the choose form and an explicit "edited by hand" note.
23. [x] Run the following steps automatically after a step is committed in a bridge (on by default there, with a visible toggle); runs are cached and only use committed code, so this is cheap and safe. Outside bridges, keep explicit Run and "out of date". Done: committing a step queues the steps after it (committed code only, cache hits cost nothing); the "Auto-run steps" checkbox in the bridge header toggles it and the choice is saved with the bridge.
24. [ ] Jupyter-style keys in Flow: `Shift+Enter` commits, runs and moves to the next step; `Alt+Enter` does the same and inserts a step below; `Esc` leaves editing; `↑`/`↓` move between steps when nothing is being edited. All from the shared keymap (UiFriendliness task 17).
25. [ ] Add a simple mode (default for bridges, switchable under View → Show technical details): hide hashes, block numbers and role words; say "Starting data", "Step 2", "Expected result" instead of have, Code #5, want. Technical details stay one hover away.
26. [ ] When a bridge has several Examples, show a case switcher above the Have ("Case: Refunds ▾ · 2 of 3 pass") so the same steps can be checked against each case without leaving the page.
27. [ ] Make the steps read like a recipe: each step's title is editable and defaults to what its form does ("Keep rows where status = paid"); the outline (task 8) lists them, so the page doubles as documentation of the transformation.

Flow layout cleanup (see `spec.md` §6 "Flow layout"; problems seen in the `--demo` Flow screenshot):
29. [x] Centre the reading column with a maximum width (about 960 points at 100%, scaled with the UI) and never clip it at the left edge. Done: `MAX_COLUMN = 960`, the status gutter and card sit in the middle with equal side margins at any window width.
30. [x] Remove the permanent connection gutter. Show dependencies as chips ("reads: Orders", "→ Line totals") and draw lines only for the hovered or selected cell, in the gap beside it. Done: chips under the title, lines only for the cell under the pointer, neutral colour, only that cell outlined; selected (keyboard) state waits for keyboard focus.
31. [x] Quiet headers: left-aligned title, no `Table #4`, role as a coloured left edge (words in technical mode only), one primary action (**Run** for code, **Edit** for notes and tables) and the rest in a `⋯` menu. Done (rendered as `…`, which the bundled fonts have a glyph for): title only, role edge, Run or Edit as the one action, other actions in the menu; no tooltip that repeats the header. Open: show the menu only on hover or focus (today it is always there for discoverability) and the focus ring (keyboard task 25).
32. [ ] Left-align notes (they are centred in Flow but left-aligned on Canvas), show them in full or collapsed with **more** instead of cutting a line in half, and render simple Markdown (UiFriendliness 41). (Done: left-aligned; collapsed at the last blank line inside six lines, so a list or paragraph is not cut in half; **more** / **less**. Open: Markdown rendering.)
33. [x] Use one table style in Flow and Canvas: numbers right, text left, headers aligned with their columns, a 5-row preview and **Show all**. Done: one grid style without row striping, fixed column width in both views, Flow shows 5 rows with **Show all N rows** / **Show first 5 of N rows**.
34. [x] Add a status gutter in the left margin with each cell's state (`✓`, `✗`, running, out of date), clickable to jump to the error, so failures can be found by scanning the left edge. Done: `✓`/`✗`/`…`/`·` from the run state or badge, hover explains, click scrolls the cell to the middle.
35. [ ] Group the page into sections: intro notes first; a **Data** section for shared inputs; each Code cell with its outputs as one section; an input used by one cell placed directly above it; other notes above the cell they describe. Separate sections with spacing and a thin rule instead of heavy boxes.
36. [ ] Add a right rail on wide windows (collapsible, a button on narrow ones): the outline (task 8) with status icons, and the selected cell's details (reads, feeds, run status and time, Have/Want result). In a bridge the goal bar lives here as well as at the bottom.
37. [ ] Let wide tables break out of the column to the full window width, with horizontal scrolling inside the table only.
38. [ ] Keep the page steady: running, collapsing, editing or a result arriving never scrolls the selected cell away; new content grows below it.
39. [ ] Add a Flow screenshot check to the `--demo` run at 100% and 200% UI scale and in a narrow window, with the acceptance list from `spec.md`: nothing clipped, no lines unless hovered, at most two visible controls per cell, failures visible in the left margin, no empty half-screen.

Validation:
13. [ ] Add tests for branching, shared inputs, multiple outputs, unconnected blocks and Examples, including edits and runs across Canvas/Flow switches. Check that no block is duplicated, no saved position or dependency changes, and drafts and stale/error states remain correct. (Done: e2e test `the_exercise_is_fixed_in_flow_and_survives_reopening` — fail, fix, commit and run in Flow, switch back, reopen from disk; flow order has no duplicates, positions unchanged, draft cleared. Open: branching, shared inputs, multiple outputs, Examples.)
14. [ ] Test long notebooks and 10,000-row tables for bounded rendering and responsiveness, using the existing stress-test budget. Add screenshot and keyboard tests at narrow and wide window sizes and at 67%, 100% and 200% UI scale; include a first-use walkthrough and an error state to check that the essential next action is obvious.
28. [~] Add a bridge to the example canvas (orders → expected line totals, starting with one empty step) and a test that applies the suggested steps from task 20 in order and ends with ✓. Use it in the `--demo` scenario and for a hallway usability test with someone who does not code: note where they hesitate. Done: `lua/example.lua` defines the bridge with an Example frame around Orders and Expected line totals, one empty step, and the Want paired explicitly; the e2e test `the_example_bridge_reaches_match_through_suggested_steps` applies `copy_columns` → `add_column_line_total` → `choose_columns` to ✓ and checks reopening. Open: the hallway usability test (the `--demo` scenario now shows the bridge page when it switches to Flow; no bridge-specific demo step yet).


* Verification and [[HaveWantContract]] Diff Engine
Specification by example: state what you have and what you want as tables, then write code until every want matches exactly. It should feel like a test runner where the tests are tables. Build it for one person playing both parts (expert and developer) first; sharing comes later.
Done: `have` and `want` roles; hash comparison in `refresh_view` after every change; `✓ VERIFIED` badges on both sides with hover detail, "no match yet" on unmatched want tables; structured table diff engine in Rust (`table_diff.rs`: missing or extra columns, type and order mismatches, row counts, cell differences).
For analysts, the same loop is shown as a **bridge** in Flow (FlowNotebook tasks 15–27): Have on top, Want at the bottom, steps in between.
Where the loop breaks today: role pickers and diff summaries exist, and a bridge explicitly pairs its final output with a Want. The goal opens a difference-by-difference comparison, but not full synchronized tables; outside that bridge pairing the want badge picks a closest current derived table, and Code blocks cannot yet run once per wired Example. The UI must make those distinctions clear.

Design: roles stay on blocks; an **Example** groups them.
- A role says what one table means (`have`, `want`), so it stays a per-block property, set with a picker. Roles are not regions: a table's meaning must not change because it was nudged a few pixels.
- An **Example** is a frame on the canvas holding one scenario: its have tables, its want tables and its notes, in two lanes (Have | Want). Dropping or creating a table in a lane sets its role. A Code block sits outside and is wired to one or more Examples; each Example is one test case for it.
- Membership is stored, not computed from geometry: `.canvas.yaml` lists each Example's member UUIDs. Dragging a block into or out of a frame changes membership with a visible cue; moving the frame moves its members. A lasso selection can be turned into an Example, but the lasso only creates it.
- Wiring a Code block to an Example binds the Example's have tables by title (`inputs.orders`), so the same code runs on every Example. The run's result for that Example is shown in the frame next to the want (the "actual" slot) and compared with it. That gives pairing, multiple cases and the place to show a diff, in one concept.
- Examples hold data, not code, so they stay plain blocks plus a frame: nothing new is hashed, and a frame can be deleted without losing its tables.

Example frames (core):
1. [~] Add an Example frame (`kind: example` entry in `.canvas.yaml` with `title`, member UUIDs and layout), drawn behind its members with a title bar and Have | Want lanes. Moving the frame moves its members; deleting it asks whether to keep the tables. (Done: the frame is drawn behind its members with a title bar and Have | Want lanes; deleting the frame keeps the tables; membership comes from the stored list; dragging the frame's title bar moves the frame and every member with it. Open: the delete confirmation dialog has no keep-tables choice yet.)
2. [x] Add a "New example" action that creates a frame with one empty have table, one empty want table and a note, and "Make example from selection", which asks for the role of any table without one. (Done: File → New example; clicking a block header selects it and Shift/Cmd+Click toggles it (selection state in Lua); File → Make example from selection wraps the selected blocks and asks for each table still on the default `input` role — the question lives in Lua and `SetRole` clears it; with nothing selected, Make example still wraps every loose table.)
3. [x] Add a role picker in the block header (`have`, `want`, `input`, `note`) with a one-line explanation of each; `derived` is set only by runs. Moving a table between lanes changes its role, and undo puts it back. (Done: Lua offers the four roles with hints, validates `set_role`; Rust draws the picker on the canvas and in Flow. Lane moves and undo come with Example frames.)
4. [ ] Wire a Code block to Examples (Inputs menu lists Examples as well as tables). Check that every wired Example provides the same input names and say which one is missing a table, such as "Example *refunds* has no `products`".
5. [ ] Run a Code block once per wired Example in the worker pool, with an execution cache key per Example. Show each result in its frame's actual slot; it is a `derived` block that belongs to the frame.
6. [ ] Show a summary on the Code block, such as `2 of 3 examples verified`, and per-Example status on each frame title (`✓`, `✗ 2 rows differ`, `out of date`).

Seeing the gap:
7. [x] When an actual result and its want differ, run `diff_tables` in Rust (on a worker for large tables) and pass a summary to Lua: `✗ 2 of 3 rows differ · missing column total`, instead of "no match yet". (Done: `host.diff_tables` types both tables and returns the structured diff; Lua picks the closest derived table and words `✗ 1 of 6 rows differ`, `✗ missing column note`, type mismatches, column order and cell counts, with the compared table in the hover hint. The diff runs on the UI thread for now.)
8. [ ] Render inline red and green cell diff highlights in the actual table, with `expected` and `actual` on hover, and mark missing or extra rows and columns.
9. [~] Add a side-by-side diff view (expected | actual) for an Example, with "next difference" navigation, that scrolls both tables together. Done: the bridge goal opens a navigator showing paired expected/actual values, schema, row counts and types one difference at a time, with previous/next controls. Open: complete tables side by side with synchronized scrolling, missing/extra row details and access for other Examples.
10. [~] Explain type mismatches in words: "`qty` is text in want, number in result: `007` stays text, write `int(...)`", since typed hashing makes `4` and `"4"` different. Done: the bridge comparison names each column’s expected and actual type and explains that visually similar values may have different types. Open: contextual examples and appropriate conversion guidance.

Writing examples and code:
11. [ ] Start a want table from the have table's columns ("copy columns from…") so only the changed rows and new columns need editing.
12. [ ] Duplicate an Example to make an edge case quickly (same tables, new identities, title `copy of …`).
13. [ ] Generate starter code from an Example: a `transform` that returns the want's column names in order and loops over the first input with `TODO` where values go. It runs and returns the right shape, failing only on values.
14. [ ] Add an Examples panel listing every Example and its status, grouped by Code block, with click-to-jump and `Run all and verify`.
15. [ ] "Accept actual as want" on a failing Example: shows the diff, asks to confirm, and commits a new want revision linked by `parent_sha256`. Never automatic.
16. [ ] Let a want table declare how it is compared, applied to both sides before hashing: ignore row order, ignore column order, round floats to N places. The default stays exact; any relaxation shows on the badge (`✓ VERIFIED · any row order`).
17. [ ] Mark a pass as stale when a want, a have or the code changes after it passed, and say which one changed.
18. [~] Add a headless `verify` command (`canvas verify <folder>`) that runs every Code block on every Example and exits non-zero on any failure, printing diff summaries, for CI or a Git hook. Done: `canvas_tables_code_text verify <folder>` opens the folder headlessly, runs every Code block to refresh derived tables, prints `✓ <bridge>: ✓ Matches <want>` or `✗ <bridge>: <diff summary>` for each bridge (or each want table when there are no bridges), and exits 0 / 1 / 2. Open: one run per Example (HaveWantContract 5) once a Code block can be wired to several Examples.

Later, once sharing between people exists:
- Hidden examples a domain expert keeps back so code is not fitted to the visible rows.
- Notes pinned to a want cell ("rounded half up"), and showing who changed a want after it passed.
- An exported report (have, want, code, status, diff) for people without the app.


* [[UiFriendliness]] and Onboarding
What makes the app easy to pick up and comfortable for long sessions. As elsewhere, Lua decides what a control does and what a label says; Rust draws.
Done: toolbar drawn above blocks; UI scale controls (`− 100% +`, `Ctrl+Plus` / `Ctrl+Minus` / `Ctrl+0`, owned by Lua); the UI scale and window size are remembered in the `.canvas.yaml` (Lua decides the presets and bounds); sample canvas with a failing exercise; confirmed New canvas and Load example; empty-canvas hint; header button tooltips, delete confirmation and Undo delete; Fit all and Actual size; bottom-left status area.

Polish already planned:
1. [x] Remember the UI scale and window size between sessions (the camera is already saved in the `.canvas.yaml` viewport).
2. [ ] Add a shortcuts overlay (`F1` or a `?` button) listing every shortcut, so they can be found without the README. Generate it from the keymap (task 17).
3. [ ] Edit a block's title in place (double-click the header). Ask before renaming the `inputs.<name>` it feeds, since code refers to it.
4. [ ] Make the off-screen edge arrows clickable to jump to their block, and merge edge arrows that overlap.
5. [ ] Size derived tables to their rows when a run creates or changes them, up to a limit, so short results don't leave empty space and long ones show that they scroll.
6. [ ] Give every status a symbol as well as a color (`out of date` and `failed` have none, unlike `✓ done`), and check text and badge colors for contrast against the dark background.
7. [ ] Fade notices after a few seconds instead of clearing them on the next click; keep errors until dismissed.
8. [ ] Copy a table as tab-separated text to paste into a spreadsheet, and paste tab-separated or CSV text from the clipboard as a new table.
9. [ ] Show column types under table headers (`int`, `float`, `text`), so users can see why `007` stays text and `4` became a number.
10. [ ] Make the resize grip and header buttons larger targets and show the resize cursor on hover; at small UI scales they are hard to hit.
11. [ ] Offer a light theme that follows the system setting. Depends on task 18.

First run and discoverability (product):
12. [ ] Turn the sample canvas into a short guided checklist in a side panel ("Run a Code block", "Fix the exercise", "Connect a table", "Make a want table pass"), ticked off by Lua as the user does each step and dismissible for good.
13. [ ] Add a command palette (`Ctrl+K`) that searches every action and every block by title, shows each action's shortcut, and jumps to or runs what is picked. One place to find anything is the cheapest way to make features discoverable.
14. [ ] Add right-click menus: on the canvas (new text, code or table block here, paste table, Fit all) and on a block (edit, run, duplicate, hide, delete, copy hash, show history).
15. [ ] Give every empty or blocked state a next step: a Code block with no inputs says "Connect a table with Inputs", an unmatched want table offers "Show diff", a disabled Run button says why it is disabled and what to do.
16. [ ] Add Help → User guide (opens `user-guide.html`) and Help → Shortcuts, and link each starter snippet and Starlark rule error to the matching guide section.

Consistency and safety (engineering):
17. [ ] Keep one keymap table in Lua that drives key handling, the shortcuts overlay, tooltips and the command palette, so a shortcut cannot work in one place and be documented differently in another. Shortcuts must not fire while a text field has focus. Use the platform's command key consistently: today commit and run use `Ctrl` on macOS while undo uses `Cmd`.
18. [ ] Move colors, spacing, corner radii and font sizes into one theme module instead of literals spread through `canvas.rs`, `flow.rs` and `view.rs`. Add a test that every text and badge color meets WCAG AA contrast against its background.
19. [ ] Protect unfinished work: warn before closing the window, starting a new canvas or loading the example while drafts are uncommitted, and save drafts to a sidecar file so they can be recovered after a crash. Drafts are never committed by recovery.
20. [ ] Show the canvas title, workspace folder and a saving / saved marker in the window title, and report a failed save in the status area until it succeeds.
21. [ ] Keep a notices log (bottom-left status opens it) so errors and warnings that have faded can still be read and copied.
22. [ ] Explain errors in plain words with a suggested fix where one is known: an unknown column names the closest match ("did you mean `unit_price`?"), and a recursion or `while` rejection points to the snippet that does the same with a `for` loop.
23. [ ] Add a "Run all out of date" toolbar action that runs stale Code blocks in dependency order, and show a count of stale blocks on it.
24. [ ] Add `Ctrl+D` to duplicate a block (new UUID, same head hash, offset by one grid step) and `Ctrl+C` / `Ctrl+V` for blocks within a canvas.

Workspaces and documentation:
28. [ ] Open any folder as a workspace: a folder argument (`canvas_tables_code_text <folder>`), File → Open folder…, and a recent-folders list. Today the app always uses the directory it was launched from.
29. [ ] Show a short welcome on first launch in an empty folder: open the example, start blank, or open another folder.
30. [ ] Keep `README.md`, `spec.md` and `user-guide.html` in step with features: the README shortcut table should come from the keymap (task 17), and `user-guide.html` needs a Have/Want chapter once Example frames land.

Working with tables (useful features for analysts):
31. [ ] Sort and filter a table's view by clicking a column header (▲/▼) or typing in a filter row. It only changes what is shown, never the content or its hash, and a visible "sorted by qty ▼ · 3 of 6 rows shown · Clear" line says so.
32. [ ] Show a column profile on hover or in a side panel: type, count, empty cells, distinct values, min / max / mean for numbers and the five most common values for text. Computed in Rust on demand, cached by table hash.
33. [ ] Remember where an imported table came from (path and modified time, stored in `.canvas.yaml`, not in content). Offer **Reload from file**, which commits a new revision (marking downstream runs out of date), and show "source file changed" when it has. This is the monthly-export workflow.
34. [ ] Preview before importing: show the first rows, detected delimiter, header row and column types, with options to change them, before the table is committed. Large files show progress and can be cancelled.
35. [ ] Save a table as CSV or JSON from its `⋯` menu (File → Export…), and **Export all results** to `exports/` (YamlManifest task 2).
36. [ ] After a re-run, show what changed in a derived table compared with its previous revision ("+2 rows, 3 cells changed · Show"), reusing `table_diff.rs`. Results changing silently is what erodes trust.
37. [ ] Make tables easier to read: sticky header row, optional row numbers, auto-fitted column widths with drag to resize, full cell text on hover, empty cells shown as a faint `—`, and display-only number formatting (thousands separators, fixed decimals) per column.
38. [ ] Show a newly created empty table as a small paste target ("Paste from a spreadsheet, drop a file, or start typing"), and accept a pasted block of cells straight into the grid while editing.

Simpler screen:
39. [ ] Slim the toolbar to four groups: **File**, **Add ▾** (Note, Table, Code step, Bridge, each with a one-line description), **Canvas | Flow**, and **Run all** with an out-of-date count; move Align and Fit all to a **View** menu and to the right-click menu. (Done: Align blocks, Fit all and Actual size in the View menu; Make example in File; Undo delete only when there is something to undo. Open: Add ▾, Run all and the right-click menu.)
40. [ ] Calm block headers: title in full contrast, kind and hash muted, buttons faded until hover or focus (still keyboard-reachable). Show the role as a coloured left edge plus a word only in technical mode. (Done: Lua writes a simple label and keeps the technical one in `detail` for hover; View → Show technical details restores numbers, roles and hashes; the grip and the two header buttons fade until hover (editing keeps them visible) and the role picker moves into technical mode; role colour edge on Canvas blocks; binding labels only on the hovered arrow; the `(0, 0)` text is gone; off-screen indicators are arrowheads without block numbers. Open: keyboard focus keeps the buttons reachable.)
41. [ ] Render notes as simple Markdown (headings, lists, bold, inline code, links) in Read mode; keep plain text in Edit mode.
42. [ ] Add a status bar along the bottom: save state, runs in progress, out-of-date count with **Run all**, selected block, and the UI scale control. Notices (tasks 7 and 21) live at its left end.
43. [ ] Treat `Ctrl+S` / `Cmd+S` as "saved automatically" (a short notice) instead of doing nothing, since people press it out of habit.
44. [ ] Add starting templates to New canvas: blank, the example, "Clean up a CSV", "Join two tables", "Monthly summary" and "Have → Want bridge". Each template opens with a note saying what to do first. Templates live in `lua/` next to `example.lua`.
45. [ ] Add a minimap in the canvas corner (toggle in View) showing all blocks and the current view; click or drag to move the view.

Accessibility and quality gates:
25. [ ] Make blocks reachable by keyboard: `Tab` moves focus between blocks in dependency order with a visible focus ring, `Enter` edits, `Delete` deletes after confirmation. Turn on egui's AccessKit support so screen readers get block titles, roles and status.
26. [ ] Add screenshot tests (with `egui_kittest` or the `--demo` mode) of the sample canvas, an editing Code block, a failed run and the Flow view at 67%, 100% and 200% scale, so layout regressions such as overlapping labels or clipped footers are caught in CI.
27. [ ] Add a test that every clickable control is at least 24×24 points at 100% scale and has a tooltip or a visible label.



Together, these fifteen components organize the entire build from low-level [[EguiRenderer]] framing, [[Watchdog]] responsiveness checks and [[MluaStateEngine]] interaction handling up through [[CanonicalJson]] hashing, [[ContentAddressedStorage]], and [[YamlManifest]] persistence. Once the [[CommitGate]], [[SpatialCanvas]], [[StarlarkRuntime]] worker and [[CodeBlock]] experience are wired together, adding the [[LinearView]] solver and [[HaveWantContract]] diff engine completes a deterministic workflow where domain authors supply examples and developers verify transforms against exact SHA-256 matches, and [[UiFriendliness]] work keeps that workflow easy to learn and comfortable to use.
