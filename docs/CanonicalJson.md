# [[Home|← Home]] · Canonical JSON & Content Addressing

Two ideas that make the whole storage model work:

1. Every committed payload is serialized with **RFC 8785 canonical JSON**
   ([src/canonical.rs](../src/canonical.rs)), so identical content always
   produces an identical SHA-256 hash, whatever the source formatting.
2. Hashes address immutable objects on disk
   ([src/cas.rs](../src/cas.rs), [src/store.rs](../src/store.rs)).

## Canonical JSON rules

- Deterministic key order and formatting (RFC 8785 / JCS).
- Floats are normalized (`-0.0` → `0`); `NaN` and `Infinity` are rejected.
- Consequence: a CSV, a JSON file and a Starlark result containing the same
  table all hash **identically** — there are tests for this. See [[TableTyping]].

## Identity

Each block carries:

- `uuid` — a UUIDv7 assigned at creation. Arrows and layout refer to it, so
  wiring survives edits.
- `id` — a small integer shown in the UI (`Code #4`); lives in
  [[YamlManifest]], not in content.
- `sha256` — the content hash of the canonical payload.
- `parent_sha256` — the previous revision's hash, forming a lineage chain per
  block ([[CommitGate]]).

Layout (position, size, visibility) is **not** part of content: moving or
resizing a block never changes its hash.

## Payload shapes

| Kind | Canonical payload |
| --- | --- |
| `text` | `{ "body": "..." }` |
| `code` | `{ "entry": "transform", "source": "..." }` |
| `table` | `{ "columns": [{ "name", "type" }], "rows": [[...]] }` |

## Object files

Each revision is written once to `.objects/sha256/<first-2>/<rest>.json` via a
temporary file + rename, then made read-only. Writes happen on a background
writer thread; identical content is written once; a 256-entry in-memory cache
holds recent objects. Deleting a block leaves its objects in place (a `gc`
command is planned).

```json
{
  "schema_version": 1,
  "uuid": "019b24e8-7c10-7a2b-8f31-4e920a11c004",
  "sha256": "9f86d081…",
  "parent_sha256": null,
  "kind": "table",
  "created_at": "2026-12-15T20:15:00Z",
  "payload": { "columns": […], "rows": […] }
}
```

## Related

- [[TableTyping]] — the rules that make tables canonical
- [[YamlManifest]] — what points at these hashes
- [[HaveWantContract]] — verification is just hash equality