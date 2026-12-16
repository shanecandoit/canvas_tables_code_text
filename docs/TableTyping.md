# [[Home|← Home]] · Table Typing

One set of rules — in [src/content.rs](../src/content.rs) — types every table
the app touches: hand-typed tables, imported CSV/TSV/JSON files and Starlark
results. That is what makes equal tables hash equal wherever they came from
([[CanonicalJson]]), and what makes [[HaveWantContract]] verification meaningful.

## The rules

1. Each column gets **one type from its non-empty cells**: `bool`, `int`,
   `float` or `string`; empty cells are `null`.
2. Text that only looks numeric because of formatting stays text — `007`
   stays `"007"`.
3. Floats are normalized (`-0.0` → `0`); `NaN` and `Infinity` are rejected.
4. Rows are stored as arrays aligned to `columns`; column names must be
   unique. Re-showing and re-committing a typed table gives the same hash.

Because of rule 2, `4` and `"4"` differ — and in [[HaveWantContract]] a want
table with `"4"` will **not** verify against a derived table with `4`. That is
intended: the check is byte-for-byte.

## Where typing applies

| Source | Path |
| --- | --- |
| Typed cells | grid editor → [[CommitGate]] → [src/content.rs](../src/content.rs) |
| CSV / TSV drop | delimiter detection, headers, UTF-8 checks → [src/import.rs](../src/import.rs) |
| JSON drop | row objects or column maps → [src/import.rs](../src/import.rs) |
| Starlark results | worker output → [[StarlarkRuntime]] |

## Related

- [[CanonicalJson]] — typing feeds the hashes
- [[HaveWantContract]] — exact matching relies on it
- [[SpatialCanvas]] — table editing controls