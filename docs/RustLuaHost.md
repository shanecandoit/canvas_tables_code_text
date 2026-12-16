# [[Home|← Home]] · Rust/Lua Host Split

The defining architectural rule of the project:

> **App logic goes in Lua** — what a control does, what a label says, which
> status to show. **Rust hashes, stores, types tables, runs Starlark and draws.**

Rust owns pixels, cryptography, file I/O, CSV/JSON parsing, table typing and
Starlark evaluation. Lua owns the document and every decision about it.

## The message cycle (Elm-style)

1. **Views emit** typed `Msg` values ([src/app.rs](../src/app.rs)).
2. **`eframe::App::update`** batches each frame's messages and sends them to Lua in one batch.
3. **Lua** ([lua/app.lua](../lua/app.lua)) updates the document, commits drafts through
   `store:commit` and queues runs.
4. **Rust workers** evaluate Starlark and send results back as messages.
5. The **render snapshot** is rebuilt only after messages are applied or a run
   finishes; idle frames reuse it. Table edits are sent as cell/row/column
   changes, not whole drafts.

```
+-------------------------------------------------------------+
|  egui views (view.rs, canvas.rs, flow.rs)                  |
|    draw a read-only snapshot, emit typed Msg values          |
+---------------------^------------------------------+------+
          Msg batch    |            snapshot (on change)  |
+---------------------+------------------------------v------+
|  Lua 5.4 document (mlua)                                  |
|    blocks, drafts, camera, connections, run queue,           |
|    labels/badges (refresh_view), flow ranks, snippets        |
+---------------------^------------------------------+------+
          host API     |            run requests/results   |
+---------------------+------------------------------v------+
|  Rust core and workers                                       |
|    canonical JSON + SHA-256, CAS object store,                 |
|    CSV/JSON import, table typing, Starlark pool, watchdog      |
+-----------------------------------------------------------------+
```

## Source map

### Rust

| File | Responsibility |
| --- | --- |
| [src/app.rs](../src/app.rs) | App shell, the `Msg` enum, render snapshot, `eframe::App::update` |
| [src/view.rs](../src/view.rs) | Toolbar, File menu, UI scale controls, status area |
| [src/canvas.rs](../src/canvas.rs) | Canvas view, camera transforms, grid, gestures; owns no state |
| [src/flow.rs](../src/flow.rs) | Flow view: cards in Lua's dependency order |
| [src/lua.rs](../src/lua.rs) | Lua VM bridge; embeds the `lua/` scripts in the binary |
| [src/workspace.rs](../src/workspace.rs) | Ties the Lua document to the object store and Starlark workers |
| [src/store.rs](../src/store.rs) | Commits: hashes on the caller's thread, writes on a background thread |
| [src/cas.rs](../src/cas.rs) | Content-addressed storage (`.objects/sha256/`) |
| [src/canonical.rs](../src/canonical.rs) | RFC 8785 canonical JSON and SHA-256 → [[CanonicalJson]] |
| [src/content.rs](../src/content.rs) | Editable content → canonical payloads; table typing → [[TableTyping]] |
| [src/import.rs](../src/import.rs) | CSV, TSV and JSON table import |
| [src/runtime.rs](../src/runtime.rs) | Sandboxed Starlark workers, execution cache → [[StarlarkRuntime]] |
| [src/starlark_rules.rs](../src/starlark_rules.rs) | Static rejection: recursion, `while`, `load()` |
| [src/graph.rs](../src/graph.rs) | Typed connections, cycle checks, binding names, ranks |
| [src/manifest.rs](../src/manifest.rs) | `.canvas.yaml` schema, validation, atomic save → [[YamlManifest]] |
| [src/table_diff.rs](../src/table_diff.rs) | Have/Want hash check and structured diff → [[HaveWantContract]] |
| [src/watchdog.rs](../src/watchdog.rs) | Frame watchdog → [[Watchdog]] |
| [src/fonts.rs](../src/fonts.rs) | Bundled fonts (`fonts/`) |

### Lua ([lua/](../lua))

| File | Responsibility |
| --- | --- |
| [lua/app.lua](../lua/app.lua) | Message routing and view labels (`refresh_view`) |
| [lua/blocks.lua](../lua/blocks.lua) | Block management |
| [lua/dataflow.lua](../lua/dataflow.lua) | Connections, runs and status |
| [lua/example.lua](../lua/example.lua) | The example canvas |
| [lua/snippets.lua](../lua/snippets.lua) | Code starter snippets |
| [lua/examples.lua](../lua/examples.lua) | Example-frame membership (Have/Want) |

## Related

- [[MluaStateEngine]] — the Lua side in detail
- [[StarlarkRuntime]] — the Rust workers and sandbox
- [[Watchdog]] — keeping frames fast
- [spec.md §1](../spec.md) — the same split, with planned migrations