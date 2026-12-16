# [[Home|← Home]] · YamlManifest

`.canvas.yaml` is the human-readable heart of a workspace: layout, roles,
wiring and head hashes. It is the only mutable file in a workspace — content
lives in [[ContentAddressedStorage]].

```yaml
version: 1
title: Order Reconciliation
viewport:
  pan_x: 0
  pan_y: 0
  zoom: 1.0
ui_scale: 1.25
window:
  width: 1400
  height: 900
blocks:
- id: 1
  uuid: 019b24e8-7c10-…          # stable identity ([[CanonicalJson]])
  kind: table
  role: have                      # have | want | derived | input | note | transform
  title: Orders
  head_sha256: 9f86d081…          # pointer into .objects/
  x: 120
  y: 140
  width: 340
  height: 220
arrows:
- id: arrow-1
  from_uuid: 019b24e8-…
  to_uuid: 019b24e8-…
  binding: orders                 # → inputs.orders in the Code block
examples: []                      # Example frames ([[HaveWantContract]])
```

## Behavior

- **Saving:** a debounced background writer saves atomically after each
  change — and only after the objects it points to are written, so the
  manifest never names a missing object ([[ContentAddressedStorage]]).
- **Loading:** [src/manifest.rs](../src/manifest.rs) validates version,
  unique IDs/UUIDs, hash format, finite geometry, positive sizes, arrow
  endpoints, and that each head object exists with the block's kind. YAML
  syntax errors include line and column.
- **Hand editing:** titles, positions, roles, `hidden` and the `examples`
  list can be edited in a text editor while the app is closed, without
  touching hashes.
- Default roles: `text` → `note`, `code` → `transform`, `table` → `input`.
  Runs create `derived` tables.

## Workspace identity

The **current directory is the workspace**: the app reads and writes
`.canvas.yaml` and `.objects/` there. A folder without a `.canvas.yaml` opens
the example canvas. To start a separate canvas, launch the app from another
folder. If you keep a canvas in Git, commit `.objects/` together with
`.canvas.yaml`.

## Related

- [[ContentAddressedStorage]] — what the hashes point at
- [[HaveWantContract]] — roles and the `examples` list
- [[SpatialCanvas]] / [[LinearView]] — both views read this file