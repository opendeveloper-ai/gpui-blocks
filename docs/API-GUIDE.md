# API guide

The `gpui-blocks` package is the application facade. `gpui_blocks::prelude::*` re-exports the stable toolkit builders, renderer-neutral values, scene/viewport APIs, and `#[widget]` macro.

## Build and compose blocks

Builders return `ui_core::Block` values. Containers own child blocks and layout values; leaves carry typed payloads.

```rust
use gpui_blocks::prelude::*;

let root = Column::builder()
    .gap(10.0)
    .children([
        Text::builder().value("Preferences").size(20.0).build(),
        Button::builder()
            .label("Apply")
            .on_press(|| {})
            .build(),
    ])
    .build();
```

`run(root)` initializes a GPUI application window. It accepts a block tree and returns renderer metrics after the event loop ends. Use `run_with_metrics` to receive a cloneable metrics handle during application initialization.

## Signals and lifetimes

`Signal<T>` is a copyable handle to arena-backed UI state. `GpuSignal<T>` supports values that can be copied into WGPU buffers when `T: bytemuck::Pod`. For an owned signal, keep its `SignalLease` or `GpuSignalLease` alive for as long as the state should remain valid:

```rust
let (enabled, _lease) = Signal::new_owned(true);
let toggle = Toggle::builder().value(enabled).build();
```

`Signal::new` and `GpuSignal::new` use the bounded shared arena. Fallible `try_new` reports arena exhaustion. Subscription handles detach observers when dropped.

## `#[widget]`

The macro rewrites recognized Rust struct expressions into builder chains. It preserves paths and nested expressions, validates field names, reports duplicate/unknown fields, and rejects struct update syntax. It does not define a custom token grammar. Supported names and fields are maintained in `ui_macro` and tested in that crate.

```rust
#[widget]
fn command_bar() -> Block {
    Row {
        gap: 8.0,
        children: [
            Text { value: "Scene" },
            Button { label: "Reset", on_press: move || {} },
        ],
    }
}
```

## Viewport event and render ownership

`Viewport3DBuilder` accepts `SceneHandle`, optional `ViewportInteractionHandle`, optional `ViewportFrameStream`, and callbacks. Middle drag orbits, right drag pans, and scroll zooms when an interaction handle is attached. `on_pick_request` returns a click position; the application converts it to viewport-local coordinates and resolves it against its own `Scene` and camera. The GPUI widget does not own or automatically schedule the scene renderer.

See [components](COMPONENTS.md), [3D viewport](VIEWPORT-3D.md), and [rendering](RENDERING.md) for subsystem details.

