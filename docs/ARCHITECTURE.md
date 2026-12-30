# Architecture

## Workspace crates

The dependency direction is intentionally layered. `ui_core` contains renderer-neutral values and does not depend on GPUI or WGPU. `ui_backend` owns GPUI runtime integration and turns `Block` trees into GPUI Kit elements. `ui_viewport3d` owns scene, interaction, asset, and optional WGPU APIs. `ui_macro` expands widget expressions into typed builder calls. `gpui-blocks` re-exports the app-facing API.

![GPUI Blocks crate dependency and frame-flow diagram](../assets/architecture.png)

Editable source: [`architecture.svg`](../assets/architecture.svg).

```mermaid
flowchart LR
  App[Application] --> Facade[gpui-blocks facade]
  Facade --> Core[ui_core: Block, Style, Accessibility, Signal]
  Facade --> Macro[ui_macro: #[widget]]
  Facade --> Backend[ui_backend: GPUI Kit adapter]
  Backend --> Core
  Backend --> Kit[GPUI Kit / GPUI]
  Backend --> Viewport[ui_viewport3d API]
  Viewport --> Core
  Viewport --> WGPU[WGPU 30.0.1]
  Producer[Application-owned scene/render loop] --> WGPU
  WGPU --> Surface[Caller-owned native WGPU surface]
  WGPU --> Readback[Offscreen target + CPU readback]
  Readback --> Stream[ViewportFrameStream]
  Stream --> Backend
```

## UI data flow

1. Application code creates `Block` values with component builders or `#[widget]`.
2. `ui_core` stores layout, style, typed payloads, and optional accessibility metadata without GPUI types.
3. `ui_backend` traverses the block tree and constructs GPUI Kit components and GPUI elements.
4. The application can supply custom Kit `RenderOnce` values through `Custom`.

`run(Block)` owns GPUI app/window initialization. It currently opens one default window for one root tree.

## Viewport data flow

The scene and GPU APIs are separate from the GPUI widget tree. An application owns WGPU device initialization, render scheduling, and the scene renderer. A renderer can target an offscreen texture, read it back to CPU memory, and publish a `CpuFrameSnapshot` through `ViewportFrameStream`; the adapter presents that image using GPUI's image compositor. Independently, `GpuSceneRenderer::render_surface` can draw to a caller-owned `WgpuSurfaceLifecycle`.

The project does not connect `GpuSceneRenderer` to a GPUI-owned native surface, share WGPU textures zero-copy with GPUI, or own an automatic frame scheduler. Native interop capability structs report platform shared-texture support as scaffold-only.

## Dependency and feature model

- Workspace toolchain: Rust 1.95.0, edition 2024.
- WGPU: exact workspace pin `=30.0.1`.
- GPUI Kit: pinned Git revision `99576db58ec8103417c41a092e891b4022d24e7e`.
- `ui_viewport3d` has a `wgpu-backend` feature enabled by default. Renderer types are feature-gated there.
- `ui_backend` depends on GPUI Kit and `ui_viewport3d`; the app-facing `gpui-blocks` facade re-exports the integrated APIs.
- `Cargo.lock` pins the workspace resolution. Transitive version duplicates are present in the GPUI Kit dependency graph; they are not duplicate direct workspace dependencies.

## Design boundaries

- Applications own filesystem permissions, file dialogs, glTF external URI resolution, and import source bytes.
- Applications own WGPU render loops and publish viewport frames.
- The editor model is renderer-independent; applications map UI events to editor methods.
- Renderer memory statistics are estimates. No hard GPU allocation budget or device-loss reconstruction path is provided.

