# koharu-renderer

`koharu-renderer` turns one page of a `koharu-scene` snapshot into a retained
`Frame`. The editor canvas, image export and PSD export all consume the same
frame.

- `Renderer` owns the reusable resources: fonts, decoded images, retained nodes
  and workers. Cloning shares them. `TypesettingConfig` changes are picked up
  while it runs.
- `render(&snapshot, page)` builds a page. `update(&frame, &snapshot, &change)`
  gives the same result for the next revision while reusing unchanged nodes, and
  rejects a change that is not contiguous.
- `Frame` is immutable: ordered layers, per-entity lookup and cropping,
  dependencies and diagnostics. It does not rasterize; `raster_frame` and
  `prepared` hand it to `koharu-rasterizer`.
- Only `Translation` is drawn. `SourceText` is never visual input.
- `texture` holds the sampling and tiling maths of the texture brush.

The renderer never writes to the scene.

```powershell
cargo test -p koharu-renderer
```
