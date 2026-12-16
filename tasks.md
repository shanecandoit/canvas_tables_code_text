
Restating the request with assumptions: You want the desktop application specification converted into a comprehensive list of system components, where each component contains a nested list of numbered checkbox tasks. This breakdown assumes a native Rust host (`eframe` and `egui`) paired with an embedded `mlua` application state engine, hermetic `starlark-rust` execution, RFC 8785 canonical JSON hashing, immutable `.objects/sha256/` storage, and a human-readable `.canvas.yaml` workspace file.

* Desktop Shell and [[EguiRenderer]]
1. [x] Initialize the native desktop window with `eframe` and use egui-winit's dynamic native display scale, combined with the Lua UI zoom factor, for HiDPI displays.
2. [x] Load proportional fonts (such as Inter or IBM Plex Sans) for UI controls and text blocks alongside a monospace font (such as JetBrains Mono) for Starlark code and tables into `egui::FontDefinitions`.
3. [ ] Implement the immediate-mode frame loop that forwards mouse, keyboard, and drag-and-drop events to the Lua application layer.
4. [ ] Build custom `egui::Painter` routines for drawing block frames, selection borders, port sockets, and smooth cubic Bezier arrows. (Bezier arrows with binding labels are done: blue for inputs, green for results.)
5. [ ] Add semantic level-of-detail rendering when `zoom < 0.45` so distant blocks render compact cards showing only title, type badge, role, and hash prefix.
6. [ ] Implement viewport frustum culling so off-screen blocks and arrows skip widget layout and tessellation during frame rendering.
7. [x] Check that every symbol drawn in the UI has a glyph in the bundled fonts (a test scans `canvas.rs`, `view.rs` and `app.lua`); the edit button's `✎` had been drawing as an empty box and is now `✏`.


* UI Responsiveness and [[Watchdog]]
1. [x] Keep slow work off the UI thread: Starlark runs and their preparation (reading inputs from storage, hashing) happen on worker threads, object files are written by a background writer thread, and the UI thread only hashes the small payload being committed and applies finished results.
2. [x] Add a frame watchdog: `App::update` stamps an atomic heartbeat when a frame starts and ends, and a watchdog thread checks it every 100 ms. Only time inside a frame counts, because egui sleeps between frames when nothing changes.
3. [x] When a frame takes longer than 50 ms, log a warning with the time spent in each phase (view, Lua apply, run polling, snapshot) to stderr and `logs/watchdog.log`.
4. [x] When a frame is stuck for more than 2 s, write a report to `logs/watchdog.log` and exit with a non-zero code and a clear error. The report lists the last messages applied, block and arrow counts, an estimated snapshot size, and the runs in flight. Thresholds can be changed with environment variables.
5. [ ] Stop converting the whole Lua document to Rust on every frame: rebuild the snapshot only after a message is applied or a run finishes, and later send changes instead of the whole document.
6. [ ] Add a debug overlay (toggle with `F12`) showing frame time, per-phase timings, snapshot size and runs in flight.
7. [ ] Add a scripted `--demo` mode that drives the app through a fixed set of messages, saves a screenshot and exits. It fails if any frame exceeds the budget, so it can catch visual and speed regressions in CI. A temporary version of this was used to check the Run feature.
8. [ ] Add budget tests with large tables (10,000 rows): committing, typing and rendering must stay within the frame budget; move table typing to a worker thread if they do not.


* Embedded [[MluaStateEngine]] and Host Bridge
1. [x] Initialize a sandboxed Lua 5.4 or Luau VM via `mlua` at application startup with safe standard libraries enabled.
2. [ ] Expose typed Rust userdata handles and FFI functions to Lua for reading objects, committing revisions, parsing tables, and dispatching Starlark jobs. (Done: `store:commit`, which also types tables, `host.new_uuid`, `host.binding_name`, the run queue Rust drains with `take_run_requests`, and `require` for the embedded `lua/example.lua` and `lua/snippets.lua`, with errors that name the file and line. Open: reading objects from Lua.)
3. [ ] Maintain the authoritative in-memory document state in Lua, including viewport camera coordinates, active selection sets, tool modes, and modal dialogs.
4. [x] Build a clean command queue between Lua and Rust so UI mutations batch cleanly within a single frame tick.
5. [ ] Implement an undo and redo command stack in Lua for spatial operations (moving, resizing, hiding, and wiring blocks) without mutating immutable content hashes. (Done: up to 50 block deletions and their connections can be undone in the current session; other operations and redo remain.)
6. [x] Add error boundary handling around `mlua` calls to surface runtime script errors in a non-crashing status bar toast.
7. [x] Make Lua the sole mutable owner of blocks, drafts, and camera state; pass typed messages in batches and render read-only Rust snapshots.
8. [ ] Move selection, tool modes, and modal state into Lua; keep Rust's document data as a generated read-only render snapshot.
9. [x] Add focused reducer tests for block creation, movement, edit/commit/discard, and camera updates.
10. [x] Keep dataflow state in Lua: arrows, the cycle check, the run queue, run status, creating output blocks, and marking results out of date. Rust handles hashing, storage, table typing and Starlark.
11. [x] Read empty Lua tables as lists when converting to Rust, so empty tables and a canvas with every block deleted still load.
12. [x] Work out what the view shows in Lua (`refresh_view`, run after every batch of messages): header labels, badges, Inputs menu choices, the input lines above code, and run status text, tone and hover hints. Rust only draws them. The rule from here on: app logic goes in Lua wherever it can.
13. [ ] Move the rules still decided in Rust into Lua: `+ row` and `+ column` edit the table draft inside `canvas.rs` (make them messages); right-aligning number columns re-parses cells in `numeric_column`; the empty derived-table hint; when the Run button is enabled and its tooltips; which keys do what (send key names and let Lua map them to actions); and the minimum block size (Lua clamps to 100, `canvas.rs` to 84).
14. [x] Start a document from the example canvas or blank (`Start::Example`, `Start::Blank`). Tests start blank and build what they need, so changing the example never breaks them; separate tests check that the example runs.


* RFC 8785 [[CanonicalJson]] and Identity Generator
1. [x] Implement UUIDv7 generation in Rust to assign time-ordered persistent `uuid` identifiers when new blocks are created on a canvas.
2. [x] Build a strict RFC 8785 canonical JSON serializer that sorts all object keys lexicographically and strips insignificant whitespace.
3. [x] Normalize floating-point numbers during canonicalization so `-0.0` converts to `0` and `NaN` or `Infinity` values fail validation cleanly.
4. [x] Implement SHA-256 digest computation over canonical JSON byte streams to produce deterministic `sha256` content identifiers.
5. [x] Define canonical payload schemas for `text`, `code`, and `table` blocks that exclude mutable spatial metadata (`x`, `y`, `width`, `height`, `hidden`).
6. [x] Write unit tests verifying that identically structured tables imported from differently formatted CSV or JSON inputs produce identical SHA-256 hashes.


* Immutable [[ContentAddressedStorage]] Backend
1. [x] Create the sharded directory layout under `.objects/sha256/<first-2-chars>/<full-sha256>.json` inside each project workspace.
2. [x] Implement atomic write-once persistence using temporary files and rename operations, setting committed object files to read-only permissions.
3. [x] Include `schema_version`, `uuid`, `sha256`, `parent_sha256`, `kind`, `created_at`, and `payload` fields in every stored JSON object.
4. [x] Build an in-memory LRU object cache in Rust keyed by `sha256` to avoid repeated disk reads during canvas rendering and execution. (It keeps the 256 most recently added objects, oldest out first, in `store.rs`. Switch to true LRU if evictions show up.)
5. [ ] Implement `parent_sha256` chain traversal queries so the UI can reconstruct the complete revision lineage of any block.
6. [x] Add object deduplication checks prior to disk writes so identical commits or identical Starlark outputs reuse existing hash files.
7. [x] Write committed objects on a background writer thread (`ObjectStore`), report write errors in the status bar, and finish queued writes before exit. Concurrent writers use unique temp files, so saving the same object twice is safe.
8. [x] Fix float table cells failing to load from `.objects/`: `starlark` turns on serde_json's `arbitrary_precision`, which broke untagged reading of floats. `TableCell` now reads through `serde_json::Value`, and a round-trip test covers every cell type.


* Human-Readable [[YamlManifest]] Serializer
1. [x] Define the `.canvas.yaml` schema storing `version`, `title`, `viewport` state, `blocks` entries, and `arrows` connections.
2. [x] Store `uuid`, `kind`, `role` (`have`, `want`, `derived`, `input`, `note`), `title`, `head_sha256`, `x`, `y`, `width`, `height`, and `hidden` per block entry.
3. [x] Store `id`, `from_uuid`, `to_uuid`, and `binding` variable names per arrow entry.
4. [x] Save `.canvas.yaml` atomically on a debounced background writer when the document changes. Flush committed objects before publishing the manifest; load and restore it on reopening, including IDs, layout, camera, and wiring.
5. [ ] Add schema validation and helpful line-number diagnostics when loading `.canvas.yaml` files edited manually by users in external text editors. (Done: version, IDs, hashes, geometry, arrow references and object kind checks; YAML syntax errors include locations. Open: locations for semantic errors.)
6. [ ] Support workspace export helpers that write snapshot CSV or JSON files into an optional `exports/` folder for external tools.


* Tabular Ingestion and Normalization Pipeline
1. [x] Implement CSV ingestion with automatic delimiter detection, header extraction, and UTF-8 validation.
2. [x] Implement JSON table ingestion supporting both arrays of row objects and column-oriented maps of arrays.
3. [x] Build a type inference pass that normalizes cell values into `null`, `bool`, `int64`, `float64`, or `string` column definitions. (`content.rs`: tables typed in by users and Starlark results share one set of rules; codes like `007` stay text; showing a typed table and committing it again gives the same hash.)
4. [x] Convert ingested tabular data into a canonical column-ordered array of row arrays (`columns` plus `rows`) prior to hashing. (Used for tables typed in by users and for Starlark results; CSV and JSON import should reuse it.)
5. [x] Add drag-and-drop file handling on the canvas so dropping a `.csv`, `.tsv`, or `.json` file creates a committed table block at the drop coordinates. Files are read and parsed in the background; if the platform does not report a pointer position, the table is placed at the canvas center.
6. [ ] Build a lightweight grid editor for table blocks allowing users to edit cell values, add or rename columns, and insert or delete rows in `Edit` mode.


* Block State Machine and [[CommitGate]]
1. [ ] Implement the two-state block lifecycle (`Read` mode by default and `Edit` mode on double-click or `Enter`). (The pencil button works; double-click and `Enter` are still open.)
2. [ ] Render a header bar on every block in `Read` mode showing its title, role badge, short hash prefix, hide toggle, and revision history menu. (Done: kind, id, role and 8-character hash, such as `Code #4 · transform · 6c97f01f`. Open: hide toggle and history menu.)
3. [x] Clone the active committed payload into an isolated Lua `draft_buffer` when a block enters `Edit` mode so uncommitted keystrokes never affect downstream blocks.
4. [ ] Highlight blocks in `Edit` mode with a distinct border accent and display explicit `Commit` (`Ctrl+Enter`) and `Discard` (`Esc`) action buttons. (The blue accent and the `✓` commit button are done; a visible Discard button is still open.)
5. [x] Wire the commit action to send `draft_buffer` and `current_head_sha256` to Rust, persist the new immutable object with `parent_sha256` linked, update `head_sha256`, and exit `Edit` mode. (Placing a block commits its first revision. A failed commit, such as a duplicate column name, keeps the draft and explains why. Committing unchanged content writes nothing.)
6. [ ] Implement revision checkout from the block history menu so users can inspect older `parent_sha256` snapshots or branch a new edit from any historical state.
7. [x] Add toolbar actions for creating typed `text`, `code`, and `table` blocks; seed Code blocks with a Starlark transform and support monospace editing.


* Interactive [[SpatialCanvas]] Controller
1. [ ] Implement smooth mouse-wheel zooming centered on the cursor position alongside middle-mouse and spacebar-drag canvas panning.
2. [ ] Add optional dot-grid background rendering and configurable snap-to-grid alignment during block movement and resizing.
3. [ ] Build multi-block selection via click-and-drag marquee boxes and `Shift+Click` toggling for group dragging.
4. [ ] Implement 8-handle bounding-box resizing with minimum width and height constraints tailored to `text`, `code`, and `table` blocks.
5. [ ] Implement block hiding (`hidden: true`) with a collapsible sidebar drawer listing hidden blocks for one-click restoration.
6. [ ] Render subtle stub indicators on visible blocks when an incoming or outgoing arrow connects to a hidden neighbor.
7. [x] Let users drag the coordinate origin to pan the canvas, move blocks across the origin, and track off-screen blocks with faint edge arrows.
8. [x] Add an Align action that stacks blocks top-to-bottom by creation order with one dot-grid step between blocks.


* Directed Graph and Arrow Wiring Engine
1. [ ] Render input and output anchor ports on block edges and support interactive click-and-drag arrow creation between ports. (For now, a Code block's **Inputs** menu connects tables.)
2. [x] Enforce connection typing rules allowing `table -> code` data inputs, `code -> table` data outputs, and `text -> any` annotation links.
3. [x] Run a depth-first reachability check in Lua before finalizing any arrow so cyclic dependencies are blocked with a visual warning.
4. [ ] Auto-generate sanitized Starlark parameter identifiers for new `table -> code` arrows from the source table title and allow inline renaming of `binding` labels. (Done in Lua: blocks have titles, a table titled `Orders` is `inputs.orders`, names are made unique per Code block with `_2`, and untitled tables are `table_<id>`. Open: editing titles in the UI and renaming bindings.)
5. [x] Support multi-output routing from a single `code` block to multiple `derived` table blocks using named output keys.
6. [ ] Highlight upstream and downstream dependency chains when hovering or selecting a block or arrow. (Done: hover a connection to highlight both endpoints and show its binding. Open: whole dependency chains.)


* Hermetic [[StarlarkRuntime]] Execution Worker
1. [x] Embed `starlark-rust` with filesystem, network, clock, and randomness globals stripped to guarantee pure deterministic evaluation.
2. [x] Spawn a background Rust worker thread pool communicating via channels so Starlark evaluation never blocks UI rendering frames.
3. [x] Expose connected upstream tables as a read-only `inputs` struct inside `def transform(inputs):` with `.columns`, `.rows`, and `.row_count()` accessors.
4. [ ] Implement built-in functional table helpers in Rust (`filter`, `map`, `select`, `group_by`, `sort_by`, and `join`) callable from Starlark scripts. Make them methods on input tables (`inputs.orders.filter(fn)`) so they don't clash with the built-in `map` and `filter` for lists, and implement them without recursion.
5. [x] Compute an execution cache key (`sha256(code_sha256 + sorted_input_bindings)`) to skip re-running unchanged transforms.
6. [x] Commit produced output tables to `.objects/sha256/` with `parent_sha256` pointing to the target output block's previous hash, and display structured tracebacks on evaluation errors. (Errors report the line numbers shown in the Code block: the user's source is evaluated first and `transform` is called from Rust, so no generated lines shift them.)
7. [x] Add a Code block `Run` action that submits the current source to the Starlark worker and shows execution status and results. (It runs the committed source, never a draft.)
8. [x] Reject recursion before running (`starlark_rules.rs`): direct and mutual recursion, recursive lambdas and nested functions, each reported at its `def` line. A function that assigns a local variable with its own name is still allowed. `load()` and `while` are rejected, and the call stack is capped at 64 frames as a backstop.
9. [x] Read a run's inputs and code by hash on the worker thread, so only committed objects can reach Starlark and the UI thread never waits on disk.
10. [x] Name every returned table: a plain table is output `result`, and a dict gives one output per key. A key with no output block yet gets a fresh identity from the worker, and Lua places a derived block for it, so the first result is the block's root revision (no blank revision before it). Outputs a run no longer returns keep their rows, and the run status warns about them.
11. [x] Measure each run's evaluation time on the worker and report it with the result.


* [[CodeBlock]] Editing and Running Experience
What users expect, taken from code editors and notebooks: code is top-left aligned in monospace, never centered, with lines kept intact; errors point at a line they can find; running is one obvious action, and its status is always visible.
1. [x] Show code in Read mode top-left aligned, in monospace, without wrapping and with sideways scrolling. Text notes are top-left and wrap. Tables right-align number columns and left-align text, like a spreadsheet. (Read mode had centered text and code.)
2. [x] Add a footer row under the code with a **▶ Run** button (disabled while editing, with a hint to commit first), an **Inputs** menu that ticks tables on and off as `inputs.<name>`, and a status of "not run yet", "running…", "done", "cached", "failed" or "out of date". (Lua writes the status text and the menu; tables computed from the block are greyed out in the menu, since connecting them would make a loop.)
3. [x] Show run errors in a scrollable panel under the code, wrapped, in monospace, starting with `transform.star:LINE:COL`.
4. [x] Create a `derived` output table to the right when the first result arrives, joined by a green arrow labelled with its output name; more outputs stack below it. A `result` output takes the Code block's title. Later runs update it, and its hash links to the previous revision.
5. [x] Mark a run "out of date" when its code or one of its input tables is committed again, when an input is added or removed, or when an upstream result changes.
6. [ ] Show line numbers in a gutter in both Read and Edit mode.
7. [ ] Click an error's location to open the editor with the failing line highlighted and the cursor on it.
8. [ ] Highlight Starlark syntax (keywords, strings, numbers, comments, `inputs.*` names) with an egui `LayoutJob`, cached by source hash.
9. [ ] Editor keys: `Tab` and `Shift+Tab` indent and dedent by 4 spaces (never a tab character), `Enter` keeps the indent and adds one after `:`, and `Ctrl+/` comments lines in and out.
10. [x] Add `Ctrl+Shift+Enter` to commit and run in one step. (If the commit fails, the block is still editing, so Lua refuses the run.)
11. [ ] Show an input strip above the code: one chip per input, such as `inputs.table_3 · 2 rows · sku:string qty:int price:float`, so users can see column names and types without leaving the code. (Done: one line per input, such as `inputs.orders · 6 rows · order_id, customer, sku, qty, unit_price`, cut to fit with the full text on hover. Open: column types, which need `store:commit` and run results to pass them to Lua.)
12. [ ] Suggest `inputs.<binding>` names and column names from connected tables while typing.
13. [x] After a run, show its duration, output row and column counts, and whether the result came from the cache, such as `✓ done · 6 rows × 4 cols · 3 ms` or `✓ cached · large 3 rows · small 3 rows`.
14. [ ] Allow cancelling a run: the worker checks a cancel flag between statements. The tick limit still bounds every run.
15. [ ] Preview a draft: run uncommitted code into a temporary preview under the editor. It is never written to `.objects/` and never feeds other blocks, so the commit gate holds.
16. [x] When `transform` returns a dict of tables, create one derived block per key, titled with the key.
17. [x] Add a starter snippets menu (keep matching rows, add a computed column, group and sum, join two tables, split into two tables) that writes plain `for` loops, so the no-recursion rule is easy to follow. Starters live in `lua/snippets.lua`, use the connected tables' names and pick number or text columns from their cells; with nothing connected they use example names and a comment says what to change. A test runs every starter on two pairs of tables.
18. [ ] Grow a Code block to fit its lines, up to a maximum height, and keep the footer and error panel inside the block when it is resized.
19. [ ] Show binding labels on short arrows. (Done: vertically stacked blocks use top/bottom anchors with labels in the gap; hovering any connection shows its binding. Open: labels that do not fit between overlapping horizontal blocks.)


* Topological [[LinearView]] Layout Solver
1. [ ] Add a top toolbar toggle switching smoothly between [[SpatialCanvas]] and [[LinearView]] over the exact same in-memory document state. (Canvas / Flow toggle works without moving saved blocks; transition is instant.)
2. [x] Implement a longest-path topological rank solver in Lua that orders source tables, dependent code, and terminal output / `want` tables.
3. [ ] Group `text` annotation blocks directly adjacent to the blocks they document inside the vertical flow.
4. [x] Render a responsive centered, scrollable Flow view ordered by dependencies, with compact titled cards and status.
5. [x] Draw vertical connections in the gaps and route longer connections through a side gutter. Hover a connection to highlight its endpoints and show its binding.
6. [x] Keep inline editing, `CommitGate` controls, and live execution active inside [[LinearView]] without altering saved spatial `(x, y)` coordinates.


* Verification and [[HaveWantContract]] Diff Engine
1. [x] Support explicit `have` and `want` role tags on table blocks so domain users can specify current inputs alongside expected outputs.
2. [ ] Automatically pair `derived` output tables with adjacent or linked `want` target tables for continuous verification. (Matching by equal hash works without pairing; pairing is still needed to show a diff when they differ.)
3. [x] Perform an instant O(1) cryptographic comparison between `derived.head_sha256` and `want.head_sha256` after every Starlark execution. (Lua compares hashes in `refresh_view` after every change, not only after runs.)
4. [x] Display a green `VERIFIED` badge on output blocks whenever `derived.sha256` matches `want.sha256` byte-for-byte. The matched want table shows it too; an unmatched want table shows "no match yet". Hover a badge to see which table it matches.
5. [x] Build a structured table diff engine in Rust that reports missing or extra columns, row count mismatches, and cell-level `expected` versus `actual` differences when hashes diverge.
6. [ ] Render inline red and green cell diff highlights inside mismatched tables so developers can iterate on Starlark code until every `want` contract passes.


* [[UiFriendliness]] and Onboarding
What makes the app easy to pick up and comfortable for long sessions. As elsewhere, Lua decides what a control does and what a label says; Rust draws.
1. [x] Draw the toolbar on a layer above the blocks, so blocks moved or panned upward slide under it instead of covering it and taking its clicks. (Blocks were Foreground windows over the Background toolbar panel. Now the toolbar and scale controls are Foreground areas and blocks are on the Middle layer.)
2. [x] Add UI scale controls (`− 100% +`) at the bottom right, with `Ctrl+Plus`, `Ctrl+Minus` and `Ctrl+0`. Lua owns the scale and its steps (67% to 200%); egui's own keyboard zoom is off so the two cannot disagree.
3. [x] Open on a sample canvas (`lua/example.lua`): Orders and Products tables; Code blocks for line totals, revenue by category (a join) and a split into two tables, which run as the window opens; a want table the line totals match (`✓ VERIFIED`); an exercise that fails until a column name is fixed; and notes on the Starlark rules and what to try. Tests check that every sample runs and that the exercise fails at the line its comment names.
4. [ ] Remember the UI scale, window size and camera between sessions (with the `.canvas.yaml` viewport, [[YamlManifest]] task 4).
5. [x] Add confirmed "New canvas" and "Load example" actions in File, and a hint with the `+` buttons on an empty canvas. Old in-flight results are ignored after replacement.
6. [ ] Add a shortcuts overlay (`F1` or a `?` button) listing `Ctrl+Enter`, `Ctrl+Shift+Enter`, `Esc`, `Ctrl+Plus` / `Ctrl+Minus` / `Ctrl+0`, `Space`+drag and scrolling, so they can be found without the README.
7. [ ] Edit a block's title in place (double-click the header). Ask before renaming the `inputs.<name>` it feeds, since code refers to it.
8. [x] Add tooltips to the header buttons (`×` delete, `✏` edit, `✓` commit), ask before deleting, and offer Undo delete (or Cmd/Ctrl+Z) during the current session.
9. [ ] Add a "Fit all" button that pans to show every block, and make the off-screen edge arrows clickable to jump to their block. Merge edge arrows that overlap. (Done: Fit all zooms and pans, with compact cards and an Actual size control. Open: clickable and merged edge arrows.)
10. [ ] Size derived tables to their rows when a run creates or changes them, up to a limit, so short results don't leave empty space and long ones show that they scroll.
11. [ ] Give every status a symbol as well as a color (`out of date` and `failed` have none, unlike `✓ done`), and check text and badge colors for contrast against the dark background.
12. [ ] Move notices and errors out of the crowded right end of the toolbar into a status bar at the bottom left, and fade notices after a few seconds instead of clearing them on the next click. (Done: bottom-left status; timed fading is still open.)
13. [ ] Copy a table as tab-separated text to paste into a spreadsheet, and paste tab-separated or CSV text from the clipboard as a new table.
14. [ ] Show column types under table headers (`int`, `float`, `text`), so users can see why `007` stays text and `4` became a number.
15. [ ] Make the resize grip and header buttons larger targets and show the resize cursor on hover; at small UI scales they are hard to hit.
16. [ ] Offer a light theme that follows the system setting.



Together, these fifteen components organize the entire build from low-level [[EguiRenderer]] framing, [[Watchdog]] responsiveness checks and [[MluaStateEngine]] interaction handling up through [[CanonicalJson]] hashing, [[ContentAddressedStorage]], and [[YamlManifest]] persistence. Once the [[CommitGate]], [[SpatialCanvas]], [[StarlarkRuntime]] worker and [[CodeBlock]] experience are wired together, adding the [[LinearView]] solver and [[HaveWantContract]] diff engine completes a deterministic workflow where domain authors supply examples and developers verify transforms against exact SHA-256 matches, and [[UiFriendliness]] work keeps that workflow easy to learn and comfortable to use.
