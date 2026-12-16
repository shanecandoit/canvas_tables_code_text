# Canvas Blocks — How the Project Works

A local-first desktop app for building small data pipelines on a canvas.
Blocks hold notes, tables or Starlark code; arrows feed tables into code and
code into new tables. Every commit is an immutable, content-hashed revision,
so a result can be checked byte-for-byte against an expected ("want") table.

![Example canvas](../screenshots/guide-canvas-view.png)
*The example canvas: input tables, Code blocks, derived tables and a want table showing `✓ VERIFIED`.*

## The big picture in one paragraph

One native binary ([eframe](https://github.com/emilk/egui)/egui 0.29) hosts an embedded Lua 5.4 VM
(`mlua`). **Lua owns the document** — blocks, drafts, camera, connections, run
status and every label. **Rust owns the machine work** — hashing, storage,
table typing, Starlark execution and drawing. Views render a read-only snapshot
and emit typed `Msg` values; Lua applies them (an Elm-style cycle). See
[[RustLuaHost]] for the full map.

```mermaid
flowchart TD
    V["egui views<br/>(view.rs · canvas.rs · flow.rs)"] -- "typed Msg values" --> L
    L["Lua 5.4 document<br/>(lua/*.lua)"] -- "store:commit · run requests" --> R
    R["Rust core + workers<br/>(hashing · CAS · Starlark)"] -- "render snapshot · run results" --> V
```

## Core concepts

- [[CanonicalJson]] — RFC 8785 canonical JSON; identical content always hashes identical (SHA-256).
- [[ContentAddressedStorage]] — immutable revisions under `.objects/sha256/…`, never modified.
- [[YamlManifest]] — the human-readable `.canvas.yaml`: layout, roles, wiring, head hashes.
- [[MluaStateEngine]] — the embedded Lua engine that owns the document and all app logic.
- [[StarlarkRuntime]] — sandboxed, hermetic, deterministic code execution on worker threads.
- [[CommitGate]] — the edit → commit → discard lifecycle; drafts never feed other blocks.
- [[TableTyping]] — one set of rules that types typed, imported and computed tables alike.

## Views and features

- [[SpatialCanvas]] — the freeform canvas: pan, zoom, blocks, arrows.
- [[LinearView]] — the Flow view: the same document in dependency order.
- [[HaveWantContract]] — specification by example: `have` tables, `want` tables, `✓ VERIFIED`.
- [[Watchdog]] — frame watchdog and performance instrumentation.

## Where things live

| Area | Code |
| --- | --- |
| App shell, `Msg` enum | [src/app.rs](../src/app.rs) |
| Views | [src/view.rs](../src/view.rs), [src/canvas.rs](../src/canvas.rs), [src/flow.rs](../src/flow.rs) |
| Lua document + reducer | [src/lua.rs](../src/lua.rs), [lua/](../lua) |
| Storage & hashing | [src/store.rs](../src/store.rs), [src/cas.rs](../src/cas.rs), [src/canonical.rs](../src/canonical.rs) |
| Manifest | [src/manifest.rs](../src/manifest.rs) |
| Starlark sandbox | [src/runtime.rs](../src/runtime.rs), [src/starlark_rules.rs](../src/starlark_rules.rs) |
| Tables & import | [src/content.rs](../src/content.rs), [src/import.rs](../src/import.rs), [src/table_diff.rs](../src/table_diff.rs) |
| Graph & wiring | [src/graph.rs](../src/graph.rs) |

Deeper reading: [spec.md](../spec.md) (design and data formats), [tasks.md](../tasks.md)
(what is done and what is next), [user-guide.html](../user-guide.html) (for people using the app).