# [[Home|← Home]] · Have/Want Contract

Specification by example: tables that say what you **have** and what you
**want**, and code that must turn one into the other exactly. It should feel
like a test runner whose tests are tables. Roles live in
[[YamlManifest]]; verification is hash equality ([[CanonicalJson]]).

## Roles

| Role | Meaning |
| --- | --- |
| `have` | starting data you begin from |
| `want` | the result you expect |
| `derived` | produced by a run ([[StarlarkRuntime]]) |
| `input` | default role for new tables |
| `note` | text annotation |

## Verification (built)

After every change, Lua's `refresh_view` compares hashes
([[MluaStateEngine]]). A derived table whose `head_sha256` equals a want
table's shows `✓ VERIFIED` on **both**; hovering the badge shows which table
matched. An unmatched want table shows "no match yet".

Equal hashes mean the same columns in the same order, the same types and the
same rows in the same order — `4` and `"4"` differ ([[TableTyping]]).

Roles are set with the header's role picker, or by editing `role:` in
`.canvas.yaml`. The example canvas ships with a want table that the line
totals match exactly, plus an exercise that fails until you fix a column name.

## Example frames and bridges (built: first slice)

- An **Example frame** groups one scenario — its have tables, want tables and
  notes — in two lanes (Have | Want). Membership is stored in the
  `examples` list of [[YamlManifest]], not computed from geometry.
- A Code block wired to Examples runs **once per Example**, binding each
  Example's have tables by title — several cases per transform
  (`2 of 3 examples verified`).
- A **bridge** is the notebook form of the loop (see [[LinearView]]):
  starting data pinned at the top, expected result at the bottom, small
  steps in between, a goal bar summarizing the diff, suggested next steps
  and form steps that write plain Starlark. Bridges live in `lua/bridge.lua`
  and are stored in `.canvas.yaml`; the example canvas ships one, and
  `canvas verify <folder>` checks them headlessly.
- Dragging an Example frame's title bar moves its members with it;
  "Make example from selection" asks for each table's role (`have` or `want`).
- Comparison options will let a want table declare relaxations (ignore row
  order, round floats) — always shown on the badge.

The structured diff engine already exists
([src/table_diff.rs](../src/table_diff.rs)); Lua formats a summary like
`✗ 2 of 3 rows differ · missing column total` on the want badge.

## Related

- [[TableTyping]] — why `4` ≠ `"4"`
- [[CanonicalJson]] — why verification is just hash equality
- [[YamlManifest]] — where roles and the `examples` list live
- HaveWantContract items in [tasks.md](../tasks.md)