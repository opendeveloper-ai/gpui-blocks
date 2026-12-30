# 3D viewport

`ui_viewport3d` provides renderer-independent scene and editor data plus optional WGPU rendering. The GPUI `Viewport3D` widget is a host bridge, not an automatic scene editor window.

## Scene model

`Scene` stores root `SceneNode`s. Nodes have stable IDs, parent/child relationships, local transforms, visibility, optional shared mesh geometry, and material values. Scene mutation methods validate input and advance a revision used by caches. Transform composition and hierarchy traversal are implemented in `scene.rs`.

`Camera` supports perspective and orthographic projection. `Mesh` validates vertex/index data; built-in triangle and cube constructors are available. Materials support alpha mode, RGBA textures, directional lighting values, and optional metallic-roughness `PbrMaterial` factors.

## Interactions and editor model

- `OrbitController` handles camera orbit, pan, zoom, and pointer lifecycle.
- `Scene::raycast` and `Scene::pick_viewport` perform CPU triangle picking.
- `SceneSelection` manages selection modes.
- `TransformGizmo` and `GizmoDragSession` model axis/plane manipulation.
- `SceneEditor` provides hierarchy operations, multi-selection, snapping, transform sessions, visibility edits, and bounded undo/redo.
- `AnimationClip`, `TransformTrack`, and `AnimationPlayer` provide host-driven transform animation. They do not own a timer.

The GPUI widget maps middle drag to orbit, right drag to pan, wheel to zoom, and a short left click to `on_pick_request`. That callback receives GPUI window coordinates; convert to viewport-local pixels before `Scene::pick_viewport`. The widget does not perform geometry picking itself, and the unconnected ID callback has been removed.

## Frame presentation

An application owns `WgpuContext`, `GpuSceneRenderer`, the scene, scheduling, and error policy. It can:

1. Render to `GpuOffscreenTarget`, read the result, and publish a `CpuFrameSnapshot` through `ViewportFrameStream` for GPUI image presentation; or
2. Configure `WgpuSurfaceLifecycle` around an application-owned WGPU surface and call `GpuSceneRenderer::render_surface`.

These are separate paths. Passing the offscreen smoke test does not verify the caller-owned surface lifecycle or the GPUI window path. Zero-copy shared-texture presentation inside GPUI is not implemented.

## Native interop status

`platform` exposes platform-specific capability plans/status, but native shared-texture interop is reported as scaffold-only. Applications should not treat these types as working zero-copy integration.

