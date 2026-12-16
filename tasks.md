
Task list for the desktop app: a native Rust host (`eframe` and `egui`) with an embedded `mlua` state engine, hermetic `starlark-rust` execution, RFC 8785 canonical JSON hashing, immutable `.objects/sha256/` storage and a human-readable `.canvas.yaml` workspace file.

Ground rules: app logic goes in Lua wherever it can (what a control does, what a label says); Rust hashes, stores, types tables, runs Starlark and draws. Each section starts with a one-line summary of finished work (details are in git history); the numbered items are what is left.

* Desktop Shell and [[EguiRenderer]]
Done: `eframe` window with native HiDPI scale combined with the Lua zoom; bundled proportional and monospace fonts, with a test that every symbol drawn has a glyph.
1. [ ] Implement the immediate-mode frame loop that forwards mouse, keyboard, and drag-and-drop events to the Lua application layer.
2. [ ] Build custom `egui::Painter` routines for drawing block frames, selection borders, port sockets, and smooth cubic Bezier arrows. (Bezier arrows with binding labels are done: blue for inputs, green for results.)
3. [ ] Add semantic level-of-detail rendering when `zoom < 0.45` so distant blocks render compact cards showing only title, type badge, role, and hash prefix.
4. [ ] Implement viewport frustum culling so off-screen blocks and arrows skip widget layout and tessellation during frame rendering.


* UI Responsiveness and [[Watchdog]]
Done: slow work (runs, input reads, hashing, object writes) is off the UI thread; a frame watchdog warns past 50 ms with per-phase timings and exits with a report in `logs/watchdog.log` past 2 s (thresholds set by environment variables).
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


* Human-Readable [[YamlManifest]] Serializer
Done: `.canvas.yaml` schema (viewport, blocks with role and layout, arrows with bindings), saved atomically on a debounced background writer after objects are flushed, and restored on reopening; layout coordinates saved as whole numbers.
1. [ ] Add schema validation and helpful line-number diagnostics when loading `.canvas.yaml` files edited manually by users in external text editors. (Done: version, IDs, hashes, geometry, arrow references and object kind checks; YAML syntax errors include locations. Open: locations for semantic errors.)
2. [ ] Support workspace export helpers that write snapshot CSV or JSON files into an optional `exports/` folder for external tools.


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
1. [ ] Render input and output anchor ports on block edges and support interactive click-and-drag arrow creation between ports. (For now, a Code block's **Inputs** menu connects tables.)
2. [ ] Auto-generate sanitized Starlark parameter identifiers for new `table -> code` arrows from the source table title and allow inline renaming of `binding` labels. (Done in Lua: `Orders` becomes `inputs.orders`, unique per Code block with `_2`, untitled tables are `table_<id>`. Open: editing titles in the UI and renaming bindings.)
3. [ ] Highlight upstream and downstream dependency chains when hovering or selecting a block or arrow. (Done: hovering a connection highlights both endpoints and shows its binding.)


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


* Verification and [[HaveWantContract]] Diff Engine
Specification by example: a domain expert states what they have and what they want as tables, and a developer writes code until every want matches exactly. The loop is: **author** examples → **scaffold** code → **run** → **see the gap** → **fix** → **verified** → **hand off**, and it should feel like a test runner where the tests are tables.
Done: `have` and `want` roles; hash comparison in `refresh_view` after every change; `✓ VERIFIED` badges on both sides with hover detail, "no match yet" on unmatched want tables; structured table diff engine in Rust (`table_diff.rs`: missing or extra columns, type and order mismatches, row counts, cell differences).
Where the loop breaks today: roles can only be set by the example canvas or by editing `.canvas.yaml`; a mismatch says "no match yet" but not why, because the diff engine is not called from the UI; and a want table is only checked against a derived table that happens to hash the same.

Pairing and the gap (core):
1. [ ] Pair a `derived` table with a `want` table explicitly: drag or pick "Compare with…" on either one, stored as an arrow with kind `expects` in `.canvas.yaml`. Pairing is the contract; matching by equal hash stays as the fallback for unpaired tables.
2. [ ] When a pair differs, run `diff_tables` in Rust (on a worker for large tables) and pass a summary to Lua. Show it on both blocks and in the Code block's run status: `✗ 2 of 3 rows differ · missing column total`, instead of "no match yet".
3. [ ] Render inline red and green cell diff highlights inside mismatched tables, with `expected` and `actual` on hover, and mark missing or extra rows and columns.
4. [ ] Add a side-by-side diff view (expected | actual) for a pair, with "next difference" navigation, that scrolls both tables together.
5. [ ] Explain type mismatches in words: "`qty` is text in want, number in result: `007` stays text, write `int(...)`", since typed hashing makes `4` and `"4"` different.

Authoring examples (domain expert):
6. [ ] Add a role picker in the block header (`have`, `want`, `input`, `note`) with a one-line explanation of each; `derived` is set only by runs.
7. [ ] Add a "New example" action that places an empty have table, an empty want table and a note side by side, already paired to a new Code block, so a domain expert starts from the shape of the contract.
8. [ ] Seed a want table from its have table ("copy columns from…") so the expert only edits the rows that change and adds the new columns.
9. [ ] Attach notes to a specific want row or cell ("rounded half up", "returns are negative"), shown as a marker on the cell and listed under the pair in Flow.
10. [ ] Warn when a want table cannot possibly be produced from its have tables, for example a want value that appears in no input and no column could compute it. Keep it a hint, not an error.

Implementing (developer):
11. [ ] Scaffold code from a pair: generate a `transform` that returns a table with the want's column names in order and a `for` loop over the first input, with `TODO` where values go. Runs, returns the right shape, and fails only on values.
12. [ ] Support several example cases per transform: one Code block wired to several have/want sets (`case: "empty orders"`, `case: "refunds"`), each run separately, with a summary `2 of 3 cases verified` on the Code block. Edge cases become cases, not extra rows in one big table.
13. [ ] Show a contracts panel listing every pair and case with its status, ordered by dependency, and click to jump to it. Add `Run all and verify`.
14. [ ] "Accept result as want" on a mismatched pair (snapshot testing): shows the diff first, asks to confirm, and commits a new want revision with `parent_sha256` linked so the change is visible in history. Never automatic.
15. [ ] Let a want table declare how it is compared, stored with the want and applied to both sides before hashing: ignore row order (sort by all columns), ignore column order, and round floats to N places. The default stays exact; any relaxation is shown on the badge (`✓ VERIFIED · any row order`).

Hand-off and trust:
16. [ ] Mark a verification as stale when the want, a have, or the code changes after it passed, and show what changed ("want edited by expert after verification").
17. [ ] Add a headless `verify` command (`canvas verify <folder>`) that runs every Code block and exits non-zero if any pair or case fails, printing the diff summaries, so a canvas can be checked in CI or in a Git hook.
18. [ ] Add held-out cases: the expert can mark a case "hidden"; its tables are not shown in the developer's view, but `verify` and the contracts panel report whether it passes. This catches code fitted to the visible rows.
19. [ ] Export a pair or case as a report (markdown or HTML: have, want, code, status, diff) that the expert can read without the app.


* [[UiFriendliness]] and Onboarding
What makes the app easy to pick up and comfortable for long sessions. As elsewhere, Lua decides what a control does and what a label says; Rust draws.
Done: toolbar drawn above blocks; UI scale controls (`− 100% +`, `Ctrl+Plus` / `Ctrl+Minus` / `Ctrl+0`, owned by Lua); sample canvas with a failing exercise; confirmed New canvas and Load example; empty-canvas hint; header button tooltips, delete confirmation and Undo delete; Fit all and Actual size; bottom-left status area.

Polish already planned:
1. [ ] Remember the UI scale and window size between sessions (the camera is already saved in the `.canvas.yaml` viewport).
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
17. [ ] Keep one keymap table in Lua that drives key handling, the shortcuts overlay, tooltips and the command palette, so a shortcut cannot work in one place and be documented differently in another. Shortcuts must not fire while a text field has focus.
18. [ ] Move colors, spacing, corner radii and font sizes into one theme module instead of literals spread through `canvas.rs`, `flow.rs` and `view.rs`. Add a test that every text and badge color meets WCAG AA contrast against its background.
19. [ ] Protect unfinished work: warn before closing the window, starting a new canvas or loading the example while drafts are uncommitted, and save drafts to a sidecar file so they can be recovered after a crash. Drafts are never committed by recovery.
20. [ ] Show the canvas title, workspace folder and a saving / saved marker in the window title, and report a failed save in the status area until it succeeds.
21. [ ] Keep a notices log (bottom-left status opens it) so errors and warnings that have faded can still be read and copied.
22. [ ] Explain errors in plain words with a suggested fix where one is known: an unknown column names the closest match ("did you mean `unit_price`?"), and a recursion or `while` rejection points to the snippet that does the same with a `for` loop.
23. [ ] Add a "Run all out of date" toolbar action that runs stale Code blocks in dependency order, and show a count of stale blocks on it.
24. [ ] Add `Ctrl+D` to duplicate a block (new UUID, same head hash, offset by one grid step) and `Ctrl+C` / `Ctrl+V` for blocks within a canvas.

Accessibility and quality gates:
25. [ ] Make blocks reachable by keyboard: `Tab` moves focus between blocks in dependency order with a visible focus ring, `Enter` edits, `Delete` deletes after confirmation. Turn on egui's AccessKit support so screen readers get block titles, roles and status.
26. [ ] Add screenshot tests (with `egui_kittest` or the `--demo` mode) of the sample canvas, an editing Code block, a failed run and the Flow view at 67%, 100% and 200% scale, so layout regressions such as overlapping labels or clipped footers are caught in CI.
27. [ ] Add a test that every clickable control is at least 24×24 points at 100% scale and has a tooltip or a visible label.



Together, these fifteen components organize the entire build from low-level [[EguiRenderer]] framing, [[Watchdog]] responsiveness checks and [[MluaStateEngine]] interaction handling up through [[CanonicalJson]] hashing, [[ContentAddressedStorage]], and [[YamlManifest]] persistence. Once the [[CommitGate]], [[SpatialCanvas]], [[StarlarkRuntime]] worker and [[CodeBlock]] experience are wired together, adding the [[LinearView]] solver and [[HaveWantContract]] diff engine completes a deterministic workflow where domain authors supply examples and developers verify transforms against exact SHA-256 matches, and [[UiFriendliness]] work keeps that workflow easy to learn and comfortable to use.
