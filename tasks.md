
Restating the request with assumptions: You want the desktop application specification converted into a comprehensive list of system components, where each component contains a nested list of numbered checkbox tasks. This breakdown assumes a native Rust host (`eframe` and `egui`) paired with an embedded `mlua` application state engine, hermetic `starlark-rust` execution, RFC 8785 canonical JSON hashing, immutable `.objects/sha256/` storage, and a human-readable `.canvas.yaml` workspace file.

* Desktop Shell and [[EguiRenderer]]
1. [ ] Initialize the native desktop window with `eframe` and configure dynamic `pixels_per_point` scaling for HiDPI displays.
2. [x] Load proportional fonts (such as Inter or IBM Plex Sans) for UI controls and text blocks alongside a monospace font (such as JetBrains Mono) for Starlark code and tables into `egui::FontDefinitions`.
3. [ ] Implement the immediate-mode frame loop that forwards mouse, keyboard, and drag-and-drop events to the Lua application layer.
4. [ ] Build custom `egui::Painter` routines for drawing block frames, selection borders, port sockets, and smooth cubic Bezier arrows.
5. [ ] Add semantic level-of-detail rendering when `zoom < 0.45` so distant blocks render compact cards showing only title, type badge, role, and hash prefix.
6. [ ] Implement viewport frustum culling so off-screen blocks and arrows skip widget layout and tessellation during frame rendering.


* Embedded [[MluaStateEngine]] and Host Bridge
1. [x] Initialize a sandboxed Lua 5.4 or Luau VM via `mlua` at application startup with safe standard libraries enabled.
2. [ ] Expose typed Rust userdata handles and FFI functions to Lua for reading objects, committing revisions, parsing tables, and dispatching Starlark jobs.
3. [ ] Maintain the authoritative in-memory document state in Lua, including viewport camera coordinates, active selection sets, tool modes, and modal dialogs.
4. [x] Build a clean command queue between Lua and Rust so UI mutations batch cleanly within a single frame tick.
5. [ ] Implement an undo and redo command stack in Lua for spatial operations (moving, resizing, hiding, and wiring blocks) without mutating immutable content hashes.
6. [x] Add error boundary handling around `mlua` calls to surface runtime script errors in a non-crashing status bar toast.
7. [x] Make Lua the sole mutable owner of blocks, drafts, and camera state; pass typed messages in batches and render read-only Rust snapshots.
8. [ ] Move selection, tool modes, and modal state into Lua; keep Rust's document data as a generated read-only render snapshot.
9. [x] Add focused reducer tests for block creation, movement, edit/commit/discard, and camera updates.


* RFC 8785 [[CanonicalJson]] and Identity Generator
1. [ ] Implement UUIDv7 generation in Rust to assign time-ordered persistent `uuid` identifiers when new blocks are created on a canvas.
2. [x] Build a strict RFC 8785 canonical JSON serializer that sorts all object keys lexicographically and strips insignificant whitespace.
3. [x] Normalize floating-point numbers during canonicalization so `-0.0` converts to `0` and `NaN` or `Infinity` values fail validation cleanly.
4. [x] Implement SHA-256 digest computation over canonical JSON byte streams to produce deterministic `sha256` content identifiers.
5. [x] Define canonical payload schemas for `text`, `code`, and `table` blocks that exclude mutable spatial metadata (`x`, `y`, `width`, `height`, `hidden`).
6. [ ] Write unit tests verifying that identically structured tables imported from differently formatted CSV or JSON inputs produce identical SHA-256 hashes.


* Immutable [[ContentAddressedStorage]] Backend
1. [x] Create the sharded directory layout under `.objects/sha256/<first-2-chars>/<full-sha256>.json` inside each project workspace.
2. [x] Implement atomic write-once persistence using temporary files and rename operations, setting committed object files to read-only permissions.
3. [x] Include `schema_version`, `uuid`, `sha256`, `parent_sha256`, `kind`, `created_at`, and `payload` fields in every stored JSON object.
4. [ ] Build an in-memory LRU object cache in Rust keyed by `sha256` to avoid repeated disk reads during canvas rendering and execution.
5. [ ] Implement `parent_sha256` chain traversal queries so the UI can reconstruct the complete revision lineage of any block.
6. [x] Add object deduplication checks prior to disk writes so identical commits or identical Starlark outputs reuse existing hash files.


* Human-Readable [[YamlManifest]] Serializer
1. [x] Define the `.canvas.yaml` schema storing `version`, `title`, `viewport` state, `blocks` entries, and `arrows` connections.
2. [x] Store `uuid`, `kind`, `role` (`have`, `want`, `derived`, `input`, `note`), `title`, `head_sha256`, `x`, `y`, `width`, `height`, and `hidden` per block entry.
3. [x] Store `id`, `from_uuid`, `to_uuid`, and `binding` variable names per arrow entry.
4. [ ] Implement debounced atomic saving of `.canvas.yaml` whenever a user moves, resizes, hides, wires, or commits a block.
5. [ ] Add schema validation and helpful line-number diagnostics when loading `.canvas.yaml` files edited manually by users in external text editors.
6. [ ] Support workspace export helpers that write snapshot CSV or JSON files into an optional `exports/` folder for external tools.


* Tabular Ingestion and Normalization Pipeline
1. [ ] Implement CSV ingestion with automatic delimiter detection, header extraction, and UTF-8 validation.
2. [ ] Implement JSON table ingestion supporting both arrays of row objects and column-oriented maps of arrays.
3. [ ] Build a type inference pass that normalizes cell values into `null`, `bool`, `int64`, `float64`, or `string` column definitions.
4. [ ] Convert ingested tabular data into a canonical column-ordered array of row arrays (`columns` plus `rows`) prior to hashing.
5. [ ] Add drag-and-drop file handling on the canvas so dropping a `.csv` or `.json` file creates a committed table block at the drop coordinates.
6. [ ] Build a lightweight grid editor for table blocks allowing users to edit cell values, add or rename columns, and insert or delete rows in `Edit` mode.


* Block State Machine and [[CommitGate]]
1. [ ] Implement the two-state block lifecycle (`Read` mode by default and `Edit` mode on double-click or `Enter`).
2. [ ] Render a header bar on every block in `Read` mode showing its title, role badge, short hash prefix, hide toggle, and revision history menu.
3. [ ] Clone the active committed payload into an isolated Lua `draft_buffer` when a block enters `Edit` mode so uncommitted keystrokes never affect downstream blocks.
4. [ ] Highlight blocks in `Edit` mode with a distinct border accent and display explicit `Commit` (`Ctrl+Enter`) and `Discard` (`Esc`) action buttons.
5. [ ] Wire the commit action to send `draft_buffer` and `current_head_sha256` to Rust, persist the new immutable object with `parent_sha256` linked, update `head_sha256`, and exit `Edit` mode.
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
1. [ ] Render input and output anchor ports on block edges and support interactive click-and-drag arrow creation between ports.
2. [x] Enforce connection typing rules allowing `table -> code` data inputs, `code -> table` data outputs, and `text -> any` annotation links.
3. [ ] Run a depth-first reachability check in Lua before finalizing any arrow so cyclic dependencies are blocked with a visual warning.
4. [ ] Auto-generate sanitized Starlark parameter identifiers for new `table -> code` arrows from the source table title and allow inline renaming of `binding` labels.
5. [x] Support multi-output routing from a single `code` block to multiple `derived` table blocks using named output keys.
6. [ ] Highlight upstream and downstream dependency chains when hovering or selecting a block or arrow.


* Hermetic [[StarlarkRuntime]] Execution Worker
1. [x] Embed `starlark-rust` with filesystem, network, clock, and randomness globals stripped to guarantee pure deterministic evaluation.
2. [x] Spawn a background Rust worker thread pool communicating via channels so Starlark evaluation never blocks UI rendering frames.
3. [x] Expose connected upstream tables as a read-only `inputs` struct inside `def transform(inputs):` with `.columns`, `.rows`, and `.row_count()` accessors.
4. [ ] Implement built-in functional table helpers in Rust (`filter`, `map`, `select`, `group_by`, `sort_by`, and `join`) callable from Starlark scripts.
5. [x] Compute an execution cache key (`sha256(code_sha256 + sorted_input_bindings)`) to skip re-running unchanged transforms.
6. [ ] Commit produced output tables to `.objects/sha256/` with `parent_sha256` pointing to the target output block's previous hash, and display structured tracebacks on evaluation errors.
7. [ ] Add a Code block `Run` action that submits the current source to the Starlark worker and shows execution status and results.


* Topological [[LinearView]] Layout Solver
1. [ ] Add a top toolbar toggle switching smoothly between [[SpatialCanvas]] and [[LinearView]] over the exact same in-memory document state.
2. [ ] Implement a longest-path topological rank solver in Lua that assigns `rank 0` to source input tables, intermediate ranks to dependent `code` blocks, and final ranks to output and `want` tables.
3. [ ] Group `text` annotation blocks directly adjacent to the blocks they document inside the vertical flow.
4. [ ] Render a responsive centered single-column layout where input tables appear at the top, Starlark code blocks sit in the middle, and output tables appear below.
5. [ ] Draw faint low-contrast vertical Bezier lines (`1.5px` stroke at `20%` opacity) connecting output ports on upper cards to input ports on lower cards.
6. [ ] Keep inline editing, `CommitGate` controls, and live execution active inside [[LinearView]] without altering saved spatial `(x, y)` coordinates.


* Verification and [[HaveWantContract]] Diff Engine
1. [x] Support explicit `have` and `want` role tags on table blocks so domain users can specify current inputs alongside expected outputs.
2. [ ] Automatically pair `derived` output tables with adjacent or linked `want` target tables for continuous verification.
3. [ ] Perform an instant O(1) cryptographic comparison between `derived.head_sha256` and `want.head_sha256` after every Starlark execution.
4. [ ] Display a green `VERIFIED` badge on output blocks whenever `derived.sha256` matches `want.sha256` byte-for-byte.
5. [x] Build a structured table diff engine in Rust that reports missing or extra columns, row count mismatches, and cell-level `expected` versus `actual` differences when hashes diverge.
6. [ ] Render inline red and green cell diff highlights inside mismatched tables so developers can iterate on Starlark code until every `want` contract passes.



Together, these twelve components organize the entire build from low-level [[EguiRenderer]] framing and [[MluaStateEngine]] interaction handling up through [[CanonicalJson]] hashing, [[ContentAddressedStorage]], and [[YamlManifest]] persistence. Once the [[CommitGate]], [[SpatialCanvas]], and [[StarlarkRuntime]] worker are wired together, adding the [[LinearView]] solver and [[HaveWantContract]] diff engine completes a deterministic workflow where domain authors supply examples and developers verify transforms against exact SHA-256 matches.
