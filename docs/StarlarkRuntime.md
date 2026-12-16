# [[Home|← Home]] · [[StarlarkRuntime]]

Code blocks hold Starlark (`starlark-rust`). Runs are **hermetic and
deterministic**: no files, network, clock or randomness. The same code with the
same inputs is served from a cache (`✓ cached`).

## The contract

```python
def transform(inputs):
    rows = []
    for row in inputs.orders.rows:          # each row is a dict
        rows.append([row["sku"], row["qty"] * row["unit_price"]])
    return table(columns=["sku", "total"], rows=rows)
```

- `inputs.<name>.rows` is a list of dicts; `.columns` the column names in
  order; `.row_count()` the number of rows. Binding names come from the source
  table's title (`Orders` → `orders`), made unique with `_2`. See [[TableTyping]].
- `table(columns=..., rows=...)` builds a result; rows may be lists or dicts.
- Return one table (output `result`, shown in a derived table) or a dict of
  tables (`{"large": ..., "small": ...}`), one derived table per key.
- Errors point at the line in your Code block (`transform.star:LINE:COL`).

## Sandbox

| Guard | Where | What |
| --- | --- | --- |
| Static rejection | [src/starlark_rules.rs](../src/starlark_rules.rs) | Recursion (direct, mutual, lambdas, nested), `while` and `load()` are rejected before running |
| Resource limits | [src/runtime.rs](../src/runtime.rs) | Per run: 500,000 steps, 64 MB heap, 64 nested calls |
| Hermetic I/O | [src/runtime.rs](../src/runtime.rs) | No filesystem, network, clock or randomness |

## Execution and caching

- Runs happen on **background worker threads**; the UI thread never waits on
  evaluation or disk ([src/runtime.rs](../src/runtime.rs)).
- Inputs and code are read **by hash** on the worker thread, so only committed
  objects reach Starlark — drafts never feed other blocks ([[CommitGate]]).
- Cache key: `sha256(code_sha256 + sorted((binding, input_sha256)))`.
- Each output is committed with `parent_sha256` set to its block's previous
  head ([[ContentAddressedStorage]]); Lua places derived blocks for new keys.
- Status line (written by Lua, [lua/dataflow.lua](../lua/dataflow.lua)):
  not run yet, running…, `✓ done · 6 rows × 4 cols · 3 ms`, `✓ cached`,
  failed, **out of date** (code or an input changed).

## Planned helpers

Table methods `filter`, `map`, `select`, `group_by`, `sort_by` and `join`,
implemented without recursion (see [spec.md §5](../spec.md)).

## Related

- [[RustLuaHost]] — why evaluation is off the UI thread
- [[TableTyping]] — how results get typed, identically to user tables
- [[HaveWantContract]] — checking a run against an expected table