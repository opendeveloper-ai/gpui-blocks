# Components

All components below are exported by the `gpui-blocks` facade and built as `Block` values. Their builder setters and defaults are defined in `ui_backend::widgets`.

## Layout and composition

- `Row`, `Column`, `Stack`, and `ContainerBuilder` for layout direction, sizing, spacing, padding, style, and child composition.
- `Card`, `SplitWorkspace`, `InspectorPanel`, and `Toolbar` for common desktop composition patterns.
- `Custom` accepts a cloneable GPUI Kit `RenderOnce` value or a factory for constructing one at render time.

## Text and controls

- `Text` supports static display values and `Signal<T>` text content.
- `Button`, `Input`, `Toggle`, `Slider`, and `Select` expose controlled values and callbacks.
- `Tabs` uses a selected-page signal and GPUI Kit's tab bar.

## Feedback and navigation

- `Badge`, `Alert`, `Progress`, `Skeleton`, `EmptyState`, `MetricCard`, and `Avatar`.
- `Modal`, `Navigation`, `Breadcrumbs`, `Separator`, and `Kbd`.
- `SceneHierarchy` displays scene hierarchy entries and can share selected node state with viewport/editor code.
- `Viewport3D` hosts interaction callbacks and application-published frames.

## Example

```rust
let status = Column::builder()
    .gap(8.0)
    .children([
        Badge::builder().label("Ready").tone(BadgeTone::Success).build(),
        Progress::builder().label("Upload").value(Some(0.65)).show_value(true).build(),
    ])
    .build();
```

Builder signatures can evolve during the 0.1 pre-release. Consult generated rustdoc after the current validation run before relying on a method not shown in repository examples.

