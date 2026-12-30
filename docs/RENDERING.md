# Rendering

## WGPU setup

The default `ui_viewport3d` feature enables `wgpu-backend`. `WgpuInstance` and `WgpuContext` wrap instance/device setup. `GpuCommandManager` owns queue submission helpers. `GpuResourceRegistry` tracks resource IDs and metadata; it is not a hard allocator or device recovery service.

## Render paths

### Offscreen

`GpuOffscreenTarget` owns a texture target and readback staging. `GpuFrameRenderer` can clear a target; `GpuSceneRenderer::render_offscreen` renders the scene. `WgpuTextureReadback` and frame bridges provide readback helpers. This path is used by the GPU smoke examples.

### Caller-owned WGPU surface

`WgpuSurfaceLifecycle` configures and resizes a surface, reports acquisition outcomes, and provides a frame that the caller presents. `GpuSceneRenderer::render_surface` renders into that lifecycle. The application remains responsible for creating the `wgpu::Surface` with a valid window handle and for its event loop.

### GPUI image presentation

`ViewportFrameStream` receives CPU snapshots for display by the GPUI adapter. An application-owned renderer/readback loop publishes frames. GPUI Blocks does not create the scene renderer or directly import a WGPU texture into GPUI.

## Scene features

The scene renderer implements depth-tested opaque and transparent passes, textured materials, directional lighting, optional PBR shading, optional directional shadow mapping, CPU frustum culling, compatible opaque instancing, debug overlays, and optional tone mapping/post-processing. Transparent meshes remain individually depth-sorted and are not instanced. Shadow and post-process passes add GPU work beyond main geometry statistics.

## Resource handling and limitations

Mesh/texture GPU objects are retained behind renderer caches. Depth and post-process targets are cached by extent. `GpuSceneMemoryStats` reports estimates based on known resource sizes; it does not enforce a limit. Explicit device-loss recovery, GPU timestamp queries, and memory-pressure eviction are not implemented.

Use `gpu-smoke` to test a clear/readback and `scene-smoke` to exercise scene pipeline creation and verify pixels on a real adapter. Do not use an offscreen result as evidence of native surface presentation. No native window surface test has yet been recorded in this audit.

