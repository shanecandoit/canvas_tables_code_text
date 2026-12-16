# [[Home|← Home]] · Commit Gate

Blocks move between **Read** and **Edit** modes with explicit commits, so
keystrokes never reach downstream calculations or rewrite history. The
lifecycle is managed in Lua ([[MluaStateEngine]], [lua/blocks.lua](../lua/blocks.lua)).

## The lifecycle

1. **Read mode (default).** Shows the committed object at `head_sha256`.
   The header shows kind, id, role and an 8-character hash
   (`Code #4 · transform · 6c97f01f`).
2. **Edit mode.** Entered with the `✏` button (double-click / `Enter` are
   planned). Lua copies the payload into a **draft**; the block gets a blue
   accent. **Runs always use the committed source, never a draft.**
3. **Commit** (`Ctrl+Enter` or `✓`). Lua sends the draft and current head to
   Rust; Rust canonicalizes, hashes, links `parent_sha256` and queues the
   write ([[CanonicalJson]], [[ContentAddressedStorage]]). Lua updates
   `head_sha256`, leaves Edit mode and **marks dependent runs out of date**.
   Committing unchanged content writes nothing; a failed commit (such as a
   duplicate column name) keeps the draft and says why.
4. **Discard** (`Esc`). Drops the draft with no writes.
5. **History and branching** (planned): checking out an older revision and
   committing from it starts a branch.

## Consequences

- Only **committed** code and tables are run ([[StarlarkRuntime]]).
- The status line marks results **out of date** when code or an input
  changes; run again to refresh.
- The manifest ([[YamlManifest]]) is rewritten only after the new objects
  exist on disk.

## Undo

Deleted blocks and their connections can be restored with **Undo delete** or
`Cmd+Z` / `Ctrl+Z` — current session only, and only while no block is being
edited. A full undo/redo command stack is planned ([tasks.md](../tasks.md)).

## Related

- [[ContentAddressedStorage]] — what a commit writes
- [[CommitGate]] lifecycle → see the diagram in [[RustLuaHost]]
- [[HaveWantContract]] — commits are what get verified