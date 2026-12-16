# [[Home|← Home]] · Content-Addressed Storage

The `.objects/` store: an append-only, content-addressed object database on
disk. See [[CanonicalJson]] for why hashes are stable.

## Layout

```text
my-canvas/
  .canvas.yaml              # the manifest ([[YamlManifest]])
  .objects/sha256/ab/…json # immutable revisions, one file per hash, read-only
  logs/watchdog.log         # slow-frame warnings ([[Watchdog]])
  screenshots/              # File → Screenshot
```

- Path: `.objects/sha256/<first-2-hex>/<rest>.json`, sharded two-deep.
- Written atomically (temp file + rename) and made read-only.
- Identical content is written once — the store is a set, not a log.
- A background writer thread drains commits; it finishes before exit.
- Recent objects are cached in memory (256 entries).

## Guarantees

- **Never modified.** Deleting a block leaves its objects in place; a `gc`
  command to prune unreachable objects is planned ([tasks.md](../tasks.md)).
- **Deduplicated by construction.** Two blocks with equal content share one
  object; [[HaveWantContract]] verification is literally a hash comparison.
- **Lineage via `parent_sha256`.** Each commit links to the previous
  revision ([[CommitGate]]); chain traversal queries are planned.

## The commit path

1. Lua sends a draft through `store:commit` ([[MluaStateEngine]]).
2. Rust canonicalizes and hashes **on the caller's thread** ([[TableTyping]],
   [[CanonicalJson]]).
3. The writer thread persists the object; `.canvas.yaml` is updated only after
   the objects it names exist ([[YamlManifest]]).

## Related

- [[CanonicalJson]] — hashing and identity
- [[YamlManifest]] — the human-readable pointer file
- [[CommitGate]] — the edit lifecycle that produces objects