<p align="center">
  <img src="assets/gpui-blocks.png" alt="GPUI Blocks logo" width="150" />
</p>

<h1 align="center">GPUI Blocks</h1>

<p align="center"><strong>Reusable Rust UI building blocks and a WGPU viewport foundation for GPUI desktop applications.</strong></p>

<p align="center">
  <img alt="Rust 1.95" src="https://img.shields.io/badge/Rust-1.95-orange?logo=rust&logoColor=white" />
  <img alt="Rust edition 2024" src="https://img.shields.io/badge/edition-2024-blue" />
  <img alt="WGPU 30.0.1" src="https://img.shields.io/badge/WGPU-30.0.1-7b61ff" />
  <img alt="Pre-release" src="https://img.shields.io/badge/status-pre--release-yellow" />
</p>

<p align="center">
  <img src="assets/feature-overview.png" alt="GPUI Blocks overview: Rust widget composition, GPUI Kit rendering, WGPU scenes, assets, and accessibility semantics" width="100%" />
</p>

GPUI Blocks is an independent toolkit built on the GPUI ecosystem. It adds an application-facing component and block API, a GPUI Kit renderer adapter, and reusable scene, interaction, asset, and WGPU rendering primitives. GPUI Blocks is not an official GPUI or GPUI Kit project.

## Project status

The project is pre-release (`0.1.0`). Workspace code and examples are under active audit. The Windows workspace check and test suite passed during root consolidation; strict Clippy and final release/documentation validation are still being completed. The GitHub repository and crate publication are not yet verified as a release. See [the validation report](docs/VALIDATION-REPORT.md).

## Capabilities

- Compose `Block` trees with typed builders, `Signal` state, and the `#[widget]` attribute macro.
- Use an application-facing prelude with text, buttons, inputs, toggles, sliders, tabs, navigation, dialogs, status components, layout containers, and viewport widgets.
- Render block trees through a GPUI Kit adapter while keeping GPUI runtime types behind `ui_backend`.
- Attach role, label, description, value, selection, expansion, and live-region metadata to blocks; the adapter maps supported semantics to GPUI Kit accessibility properties.
- Build hierarchical 3D scenes with validated transforms, indexed meshes, perspective or orthographic cameras, RGBA textures, materials, directional lighting, and visibility.
- Use CPU ray picking, orbit/pan/zoom controllers, hierarchy selection, transform editing, snapping, and bounded undo/redo models.
- Import OBJ, PNG, JPEG, and bounded glTF 2.0/GLB geometry. Applications provide external glTF buffer bytes and own file dialogs, filesystem access, and URI resolution.
- Render offscreen or into a caller-owned WGPU surface with depth, PBR lighting, optional directional shadows, frustum culling, compatible opaque instancing, tone mapping, and debug overlays.
- Send CPU-readback frames to the GPUI viewport through `ViewportFrameStream`.

The overview graphic is a feature diagram, not a screenshot of a running application. Renderer behavior and platform limits are documented in [3D viewport](docs/VIEWPORT-3D.md) and [rendering](docs/RENDERING.md).

## Architecture

The workspace separates renderer-neutral UI values, GPUI integration, macro expansion, and viewport/rendering code. The overview below shows the crate boundaries and the two viewport presentation paths.

![GPUI Blocks crate architecture](assets/architecture.png)

See the [architecture guide](docs/ARCHITECTURE.md) for the editable SVG diagram and data flow.

## GPUI ecosystem comparison

| Area | GPUI | GPUI Kit | GPUI Blocks |
|---|---|---|---|
| Primary role | Underlying UI framework and runtime | Higher-level components built on GPUI | Additional reusable toolkit abstractions and viewport code |
| Core UI infrastructure | Window, application, and rendering APIs | Uses GPUI infrastructure | Uses the existing GPUI ecosystem through its adapter |
| Component library | Framework primitives | Component layer | Toolkit widgets and composition helpers, with selected Kit components available through an escape hatch |
| 3D viewport | No GPUI Blocks scene toolkit is implied here | No GPUI Blocks scene toolkit is implied here | Scene model, interactions, WGPU renderer, surface lifecycle, and frame bridge APIs described in this repository |
| WGPU integration | Framework rendering relationship is owned by GPUI | Integrates with GPUI as a component layer | Provides separate WGPU scene and surface APIs; GPUI presentation uses an application-published frame stream |
| Developer abstractions | Framework-level | Component-level | Toolkit-level block, signal, macro, asset, editor-model, and viewport abstractions |
| Target audience | GPUI application developers | Developers using GPUI components | Developers composing reusable UI and 3D functionality with the GPUI ecosystem |

## Install and run

The project is not published to crates.io. Build the workspace from its Git checkout with Rust 1.95.0 (pinned by `rust-toolchain.toml`):

```powershell
git clone https://github.com/opendeveloper-ai/gpui-blocks.git
cd gpui-blocks
cargo run -p gpui-blocks --example showcase
```

The showcase opens a desktop window and exercises the UI components and viewport interaction callbacks. It does not attach a WGPU frame producer, so the viewport shows its waiting state. See [getting started](docs/GETTING-STARTED.md) for prerequisites and the separate GPU examples.

After the repository is released and the workspace crates are published or otherwise available, the intended facade dependency is:

```toml
[dependencies]
gpui-blocks = { git = "https://github.com/opendeveloper-ai/gpui-blocks" }
```

## Quick start

This uses the public prelude and actual builders exported by `gpui-blocks`:

```rust
use gpui_blocks::prelude::*;

fn main() {
    let page = Column::builder()
        .gap(12.0)
        .padding(20.0)
        .children([
            Text::builder()
                .value("Project settings")
                .size(22.0)
                .weight(700.0)
                .build(),
            Button::builder()
                .label("Save")
                .variant(Variant::Primary)
                .on_press(|| println!("Save pressed"))
                .build(),
        ])
        .build();

    run(page);
}
```

`run` owns GPUI application and window setup and accepts a renderer-neutral `Block`. For a complete example, see [`showcase.rs`](crates/ui_blocks/examples/showcase.rs).

### Widget macro

`#[widget]` accepts ordinary Rust struct-expression syntax for recognized widgets and expands it into builder calls:

```rust
use gpui_blocks::prelude::*;

#[widget]
fn toolbar() -> Block {
    Row {
        gap: 8.0,
        children: [
            Text { value: "Scene" },
            Button {
                label: "Reset camera",
                on_press: move || {},
            },
        ],
    }
}
```

The macro checks supported fields and duplicate names at compile time. See [API guide](docs/API-GUIDE.md).

### Scene and viewport

Create a scene independently of GPUI:

```rust
use std::sync::Arc;
use gpui_blocks::prelude::*;

fn make_scene() -> Result<Scene, SceneError> {
    let mut scene = Scene::new();
    let mut cube = SceneNode::new("Cube")?;
    cube.set_mesh(
        Some(Arc::new(Mesh::cube([0.25, 0.65, 0.95, 1.0])?)),
        Material::default(),
    );
    scene.add_root(cube)?;
    Ok(scene)
}
```

`Viewport3D` is an application-driven presentation widget. Supply a `SceneHandle`, an optional `ViewportInteractionHandle`, callbacks, and a `ViewportFrameStream`. The application owns the WGPU render loop and publishes readback frames; GPUI Blocks does not automatically schedule or attach a scene renderer to the GPUI window.

```rust
let frames = ViewportFrameStream::new();
let interaction = ViewportInteractionHandle::default();
let viewport = Viewport3D::builder()
    .scene(SceneHandle::new(|| {}))
    .interaction(interaction)
    .frame_stream(frames.clone())
    .on_pick_request(|position| println!("Pick at {}, {}", position.x, position.y))
    .build();
```

The pick callback reports a short left-click request in GPUI window coordinates. Convert it to viewport-local pixels and call `Scene::pick_viewport` in the application. See the runnable [editor workflow](crates/ui_viewport3d/examples/editor-workflow.rs), [asset workflow](crates/ui_viewport3d/examples/asset-import-workflow.rs), and [scene smoke example](crates/ui_viewport3d/examples/scene-smoke.rs).

## Crates

| Crate | Role |
|---|---|
| [`gpui-blocks`](crates/ui_blocks) | Application-facing facade, prelude, and showcase |
| [`ui_core`](crates/ui_core) | `Block`, styling, accessibility metadata, actions, arenas, and signals |
| [`ui_macro`](crates/ui_macro) | `#[widget]` builder-expansion attribute macro |
| [`ui_backend`](crates/ui_backend) | GPUI Kit rendering adapter, controls, and frame-stream host |
| [`ui_viewport3d`](crates/ui_viewport3d) | Scene, interaction, asset, WGPU renderer, and surface lifecycle APIs |

## 3D viewport and rendering

`ui_viewport3d` includes hierarchy-aware transforms and scenes, indexed triangle meshes, texture/material values, cameras, directional lighting, CPU ray casting, an editor model, bounded asset import, animation tracks, and a WGPU renderer. Optional renderer features include PBR, directional shadow maps, frustum culling, opaque instancing, and fullscreen tone mapping.

Offscreen rendering and native WGPU surface presentation are separate APIs. `GpuSceneRenderer::render_offscreen` targets a `GpuOffscreenTarget`; `render_surface` accepts a caller-owned `WgpuSurfaceLifecycle`. The GPUI adapter instead displays frames from `ViewportFrameStream` through GPUI's image compositor. The repository does not currently wire its scene renderer directly to a GPUI-owned native surface or provide zero-copy texture sharing.

## Accessibility and input

Blocks carry renderer-neutral roles and properties, and the backend maps supported values to GPUI Kit role and ARIA properties. Native controls and tabs use the behavior supplied by their GPUI Kit components; the tab bar includes roving focus with arrow, Home, and End navigation. The viewport currently handles middle-drag orbit, right-drag pan, wheel zoom, pointer cancellation, and left-click pick requests. It has no toolkit-owned keyboard camera controls. See [accessibility](docs/ACCESSIBILITY.md).

## Customization

Use builders and `#[widget]` for toolkit components, or compose a custom GPUI Kit `RenderOnce` component through `Custom::builder().widget(...)` or `.factory(...)`. The public facade exposes selected Kit components through `gpui_blocks::kit::component`; GPUI `Window`, `App`, and WGPU renderer types are not all re-exported through the toolkit facade.

## Performance and limits

Mesh and texture resources are retained and reused by renderer caches. Opaque compatible objects can be instanced; transparent objects remain individually depth-sorted. Renderer memory statistics are estimates, not hard budgets. Asset limits constrain encoded imports and decoded image size. Device-loss recovery, GPU timestamp queries, shared-texture import into GPUI, and an automatic multi-viewport scheduler are not implemented.

## Platform status

The current local validation was performed on Windows 11 with Rust 1.95.0. The source contains WGPU and GPUI integration code for the Windows build, but Linux and macOS have not been validated in this audit. Platform interop status types explicitly report their native shared-texture paths as scaffold-only. Do not infer supported platforms from source modules or CI configuration alone.

## Build, tests, and docs

From the workspace root:

```powershell
cargo fmt --all -- --check
cargo metadata --format-version 1
cargo check --workspace --all-targets --all-features
cargo test --workspace --all-targets --all-features
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo build --workspace --release
cargo doc --workspace --all-features --no-deps
```

For offscreen GPU and full scene smoke tests, run `cargo run -p ui_viewport3d --example gpu-smoke --release` and `cargo run -p ui_viewport3d --example scene-smoke --release` on a machine with an available WGPU adapter. These examples do not validate the GPUI native surface lifecycle. More detail is in [testing](docs/TESTING.md) and the [validation report](docs/VALIDATION-REPORT.md).

## Documentation

- [Documentation index](docs/README.md)
- [Getting started](docs/GETTING-STARTED.md)
- [API guide](docs/API-GUIDE.md)
- [Components](docs/COMPONENTS.md)
- [Architecture](docs/ARCHITECTURE.md)
- [3D viewport](docs/VIEWPORT-3D.md)
- [Rendering](docs/RENDERING.md)
- [Assets](docs/ASSETS.md)
- [Development](docs/DEVELOPMENT.md)
- [Roadmap](docs/ROADMAP.md)

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md), [development](docs/DEVELOPMENT.md), and [testing](docs/TESTING.md) before proposing changes. Bug reports and feature requests use the templates in `.github/ISSUE_TEMPLATE/`.

## Roadmap

The next work is focused on closing release gates: confirm the project license, finish the strict validation cycle, run and record GPU and native-surface tests, audit the dependency graph, establish CI, and publish reviewed documentation. Broader platform verification and a complete glTF scene pipeline remain future work. See [roadmap](docs/ROADMAP.md).

## License

No project `LICENSE` file is present yet. The workspace metadata currently says `MIT OR Apache-2.0`; maintainers must approve and add the corresponding license text before public release. See [license readiness](docs/REPOSITORY-AUDIT.md).

## Acknowledgments

GPUI Blocks is built on the GPUI ecosystem and uses GPUI Kit components and WGPU. Those projects retain their own names, ownership, and licenses. GPUI Blocks is independently maintained and is not presented as an official project of those upstreams.
