#![forbid(unsafe_code)]

//! GPUI Kit adapter for renderer-neutral gpui-blocks values.
//!
//! This crate owns all GPUI runtime operations. The public facade exposes
//! block builders and `run`, not Window, App, Context, Entity, or wgpu types.

mod renderer;
mod viewport_host;
mod widgets;

use crate::renderer::UiRoot;
use gpui_kit::AppContext;

pub use renderer::{UiMetrics, UiMetricsSnapshot};
pub use viewport_host::{ViewportFrameError, ViewportFrameStream};
pub use widgets::{
    Alert, AlertBuilder, AlertTone, Avatar, AvatarBuilder, Badge, BadgeBuilder, BadgeSize,
    BadgeTone, Breadcrumbs, BreadcrumbsBuilder, Button, ButtonBuilder, Card, Column,
    ContainerBuilder, Custom, CustomBuilder, CustomWidgetPayload, EmptyState, EmptyStateBuilder,
    Input, InputBuilder, InputValue, InspectorPanel, InspectorPanelBuilder, IntoCustomWidget,
    IntoDimension, IntoInputValue, IntoInsets, IntoSliderModel, IntoTextContent, IntoToggleValue,
    Kbd, KbdBuilder, MetricCard, MetricCardBuilder, Modal, ModalBuilder, Navigation,
    NavigationBuilder, Progress, ProgressBuilder, Row, SceneHierarchy, SceneHierarchyBuilder,
    Select, SelectBuilder, Separator, SeparatorBuilder, SeparatorOrientation, Skeleton,
    SkeletonBuilder, Slider, SliderBuilder, SplitWorkspace, SplitWorkspaceBuilder, Stack, Tabs,
    TabsBuilder, TabsVariant, Text, TextBuilder, TextContent, TextSignalSource, Toggle,
    ToggleBuilder, Toolbar, ToolbarBuilder, ValueAction, Viewport3D, Viewport3DBuilder,
};

use ui_core::Block;

/// Launch a desktop window containing one gpui-blocks tree.
///
/// GPUI initialization, assets, window construction, and the retained root
/// Entity are owned entirely by this crate. Application code only supplies a
/// renderer-neutral [`Block`]. The returned metrics become available after
/// the application event loop exits; use [`run_with_metrics`] to observe them
/// while the window is running.
pub fn run(root: Block) -> UiMetrics {
    let metrics = UiMetrics::default();
    run_application(root, metrics.clone(), None);
    metrics
}

/// Launch a window and publish a cloneable metrics handle as soon as GPUI is
/// initialized. This lets callers sample leaf/root render counters while the
/// application is still running, without receiving GPUI types.
pub fn run_with_metrics(root: Block, on_metrics_ready: impl FnOnce(UiMetrics) + Send + 'static) {
    run_application(root, UiMetrics::default(), Some(Box::new(on_metrics_ready)));
}

fn run_application(
    root: Block,
    metrics: UiMetrics,
    on_metrics_ready: Option<Box<dyn FnOnce(UiMetrics) + Send + 'static>>,
) {
    let view_metrics = metrics;
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            if let Some(callback) = on_metrics_ready {
                callback(view_metrics.clone());
            }
            let root_for_window = root.clone();
            let metrics_for_window = view_metrics.clone();
            gpui_kit::open_window(gpui_kit::WindowOptions::default(), cx, move |_, cx| {
                cx.new(|_| UiRoot::with_metrics(root_for_window, metrics_for_window))
            })
            .expect("gpui-blocks could not open its application window");
        });
}
