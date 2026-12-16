# [[Home|← Home]] · Watchdog & Performance

Keeping the UI thread honest.

## Watchdog

A watchdog thread ([src/watchdog.rs](../src/watchdog.rs)) checks a heartbeat
stamped at the start and end of each frame:

- Frames over **50 ms** are logged with per-phase timings to stderr and
  `logs/watchdog.log`.
- A frame stuck for **2 s** writes a report (recent messages, block counts,
  runs in flight) and exits with an error.
- Thresholds: `CANVAS_WATCHDOG_WARN_MS`, `CANVAS_WATCHDOG_STUCK_MS`.

## What is off the UI thread

- Starlark runs and their input reads ([[StarlarkRuntime]])
- Object writes ([[ContentAddressedStorage]])
- CSV/JSON import parsing ([src/import.rs](../src/import.rs))
- The manifest writer ([[YamlManifest]])
- Idle frames reuse the last render snapshot; table edits are sent as cell /
  row / column messages, not whole drafts; tables render only visible rows.

Still on the UI thread: table typing and content hashing during commit
(candidates for a worker thread if budgets are exceeded).

## Stress test

The opt-in 10,000-row stress test measures draft transfer, commit, snapshot,
cell editing and rendering, and checks that rendering stays limited to visible
rows:

```sh
cargo test --release stress_large_table -- --ignored --nocapture
# optionally enforce a budget, e.g.:
CANVAS_STRESS_BUDGET_MS=50 cargo test --release stress_large_table -- --ignored --nocapture
```

## Related

- [[RustLuaHost]] — the thread split
- [[Watchdog]] log location: `logs/watchdog.log` in every workspace
  ([[YamlManifest]])