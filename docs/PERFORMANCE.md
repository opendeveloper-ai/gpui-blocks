# Performance

## Existing controls

- Scene meshes and textures are retained by `GpuSceneRenderer` caches and reused by ID.
- Depth and post-process targets are retained by extent.
- Opaque items with compatible mesh, texture, and material factors can be batched into instanced draws.
- CPU frustum culling uses transformed mesh bounding spheres and fails open when bounds are invalid or overflowed.
- Transparent items are sorted and drawn individually.
- Asset services bound worker count, queue size, and aggregate reserved encoded bytes.
- `ViewportProfiler` keeps a bounded rolling sample window; renderer stats expose draw/cull/cache estimates.

## Limits

Renderer memory statistics are approximate. There is no hard GPU-memory budget, eviction under pressure, device-loss reconstruction, GPU timestamp profiling, or automatic multi-viewport scheduler. The host owns frame cadence and render requests. PBR, shadows, debug overlays, and post-processing add work; shadows and post-processing use additional passes not fully represented by main-pass draw statistics.

No benchmark results are included because a controlled benchmark suite has not been run. Profile representative scenes and adapters before making throughput or latency claims.

