# [[Home|← Home]] · [[MluaStateEngine]]

An embedded Lua 5.4 state engine (`mlua`, vendored) that **owns the document**.
Lua is the sole mutable owner of blocks, drafts, camera, connections, the cycle
check, the run queue and run status — and it computes every label, badge and
hint in `refresh_view`. The scripts are embedded in the binary at build time,
so there is no scripting surface to deploy or break.

## How Rust and Lua talk

- Rust calls into Lua with **batched typed messages** each frame (`Msg` in [src/app.rs](../src/app.rs)).
- Lua calls back through a small host API: `store:commit`, `host.new_uuid`,
  `host.binding_name`, the run queue, and `require` for the embedded files.
- Lua hands back a **read-only render snapshot**; views never mutate the
  document directly. Idle frames reuse the last snapshot.

## The scripts

| File | Role |
| --- | --- |
| [lua/app.lua](../lua/app.lua) | Routes messages; computes view labels in `refresh_view` |
| [lua/blocks.lua](../lua/blocks.lua) | Block lifecycle: create, edit, commit, delete, undo |
| [lua/dataflow.lua](../lua/dataflow.lua) | Connections, cycle checks, run queue, run status |
| [lua/example.lua](../lua/example.lua) | The example canvas shipped with the app |
| [lua/examples.lua](../lua/examples.lua) | Example frames (Have/Want membership) |
| [lua/snippets.lua](../lua/snippets.lua) | Starter snippets offered under **Snippets** |

## What Lua decides

- What a control does, what a label says, which status to show.
- Run availability, Run/Input hints, empty-table hints.
- The camera: pan, zoom, `ui_scale`, the remembered window size.
- Flow ranks (longest-path ordering) — see [[LinearView]].
- Have/Want verification by comparing `head_sha256` hashes — see [[HaveWantContract]].

## What stays in Rust for now (planned to move)

Keyboard mapping (which key does what) and the minimum block size. Selection,
tool modes and modal state are also candidates. See the `MluaStateEngine`
section of [tasks.md](../tasks.md).

## Related

- [[RustLuaHost]] — the whole split
- [[CommitGate]] — the draft/commit lifecycle Lua manages
- [[Watchdog]]