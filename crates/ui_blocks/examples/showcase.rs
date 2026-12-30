#![forbid(unsafe_code)]

//! Interactive desktop showcase for the public `gpui_blocks` facade.
//!
//! Run with:
//! `cargo run -p gpui-blocks --example showcase`

use std::any::Any;

use gpui_blocks::prelude::*;

const BACKGROUND: Color = Color::rgb(13, 18, 27);
const SURFACE: Color = Color::rgb(23, 31, 44);
const BORDER: Color = Color::rgb(48, 62, 82);
const TEXT: Color = Color::rgb(229, 237, 247);
const MUTED: Color = Color::rgb(155, 171, 191);
const ACCENT: Color = Color::rgb(92, 211, 230);

fn text(value: impl Into<String>, size: f32, weight: f32) -> Block {
    Text::builder()
        .value(value.into())
        .color(TEXT)
        .size(size)
        .weight(weight)
        .build()
}

fn muted(value: impl Into<String>, size: f32) -> Block {
    Text::builder()
        .value(value.into())
        .color(MUTED)
        .size(size)
        .build()
}

fn card(title: &str, children: impl IntoIterator<Item = Block>) -> Block {
    Card::builder()
        .gap(10.0)
        .padding(16.0)
        .background(SURFACE)
        .border_color(BORDER)
        .border_width(1.0)
        .radius(12.0)
        .children(std::iter::once(text(title, 15.0, 650.0)).chain(children))
        .build()
}

/// Exercises the Stage 9 viewport input bridge and camera/pick callbacks.
/// A host-supplied WGPU frame producer is still required for live geometry.
#[widget]
fn viewport_demo(
    scene: SceneHandle,
    instance_scale: GpuSignal<f32>,
    interaction: ViewportInteractionHandle,
    camera_status: Signal<String>,
    pick_status: Signal<String>,
) -> Block {
    Row {
        gap: 12.0,
        padding: 12.0,
        children: [
            Viewport3D {
                scene: scene.clone(),
                instance_scale,
                interaction,
                on_camera_change: move |camera| {
                    camera_status.set_if_alive(format!(
                        "Position: ({:.2}, {:.2}, {:.2}) · Target: ({:.2}, {:.2}, {:.2})",
                        camera.position.x,
                        camera.position.y,
                        camera.position.z,
                        camera.target.x,
                        camera.target.y,
                        camera.target.z,
                    ));
                },
                on_pick_request: move |position| {
                    pick_status.set_if_alive(format!(
                        "Pick requested at window position ({:.0}, {:.0})",
                        position.x, position.y,
                    ));
                },
            },
            Column {
                gap: 8.0,
                width: 280.0,
                children: [
                    Text {
                        value: "Viewport interaction inspector",
                    },
                    Text {
                        value: camera_status,
                    },
                    Text { value: pick_status },
                    Button {
                        label: "Reset Camera",
                        variant: Variant::Primary,
                        on_press: move || scene.reset_camera(),
                    },
                ],
            },
        ],
    }
}

fn build_showcase() -> (Block, Vec<Box<dyn Any>>) {
    let (project_name, project_name_lease) =
        Signal::new_owned(String::from("gpui-blocks-showcase"));
    let (enabled, enabled_lease) = Signal::new_owned(true);
    let (zoom, zoom_lease) = Signal::new_owned(1.0_f32);
    let (activity, activity_lease) = Signal::new_owned(String::from("All systems ready"));
    let (active_page, active_page_lease) = Signal::new_owned(0_usize);
    let (component_tab, component_tab_lease) = Signal::new_owned(0_usize);
    let (camera_status, camera_status_lease) =
        Signal::new_owned(String::from("Camera at default pose"));
    let (pick_status, pick_status_lease) = Signal::new_owned(String::from("No pick request yet"));
    let (instance_scale, instance_scale_lease) = GpuSignal::new_owned(1.0_f32);
    let (camera_reset_count, camera_reset_count_lease) = Signal::new_owned(0_u32);

    let input_activity = activity;
    let project_input = Input::builder()
        .value(project_name)
        .placeholder("Enter a project name")
        .on_change(move |value| {
            input_activity.set_if_alive(format!("Project name changed: {value}"));
        })
        .build();

    let toggle_activity = activity;
    let feature_toggle = Toggle::builder()
        .value(enabled)
        .on_change(move |value| {
            toggle_activity.set_if_alive(if value {
                "Reactive feature enabled".to_owned()
            } else {
                "Reactive feature disabled".to_owned()
            });
        })
        .build();

    let slider_activity = activity;
    let zoom_slider = Slider::builder()
        .value(zoom)
        .min(0.25)
        .max(2.0)
        .step(0.05)
        .on_change(move |value| {
            slider_activity.set_if_alive(format!("Zoom changed to {value:.2}x"));
        })
        .build();

    let select_activity = activity;
    let mode_select = Select::builder()
        .options(["Balanced", "Compact", "Spacious"])
        .value(0)
        .placeholder("Choose layout density")
        .on_change(move |index| {
            let mode = match index {
                0 => "Balanced",
                1 => "Compact",
                2 => "Spacious",
                _ => "Unknown",
            };
            select_activity.set_if_alive(format!("Layout profile: {mode}"));
        })
        .build();

    let project_reset = project_name;
    let enabled_reset = enabled;
    let zoom_reset = zoom;
    let activity_reset = activity;
    let reset_button = Button::builder()
        .label("Reset controls")
        .variant(Variant::Primary)
        .on_press(move || {
            project_reset.set_if_alive("gpui-blocks-showcase".to_owned());
            enabled_reset.set_if_alive(true);
            zoom_reset.set_if_alive(1.0);
            activity_reset.set_if_alive("Controls reset to their defaults".to_owned());
        })
        .build();

    let components_page = Column::builder()
        .gap(12.0)
        .children([
            text("Component gallery", 22.0, 700.0),
            muted(
                "Controls below are backed by the public gpui_blocks facade.",
                12.0,
            ),
            card(
                "Text input and button",
                [
                    muted("Project name", 12.0),
                    project_input,
                    Text::builder()
                        .value(project_name)
                        .color(ACCENT)
                        .size(13.0)
                        .build(),
                    reset_button,
                ],
            ),
            card(
                "Selection and range controls",
                [
                    muted("Feature switch", 12.0),
                    feature_toggle,
                    muted("Zoom level", 12.0),
                    zoom_slider,
                    Text::builder().value(zoom).color(ACCENT).size(12.0).build(),
                    muted("Layout profile", 12.0),
                    mode_select,
                ],
            ),
            card(
                "Feedback and status components",
                [
                    Row::builder()
                        .gap(8.0)
                        .children([
                            Badge::builder()
                                .label("Connected")
                                .tone(BadgeTone::Success)
                                .build(),
                            Badge::builder()
                                .label("Preview")
                                .tone(BadgeTone::Info)
                                .build(),
                            Badge::builder()
                                .label("Attention")
                                .tone(BadgeTone::Warning)
                                .build(),
                        ])
                        .build(),
                    Alert::builder()
                        .title("Workspace saved")
                        .message("All changes are stored locally.")
                        .tone(AlertTone::Success)
                        .build(),
                    Progress::builder()
                        .label("Indexing assets")
                        .value(68.0)
                        .show_value(true)
                        .build(),
                    Row::builder()
                        .gap(10.0)
                        .align(Alignment::Center)
                        .children([
                            Avatar::builder().name("Ada Lovelace").build(),
                            Kbd::builder().keycap("Ctrl").keycap("K").build(),
                            Text::builder().value("Command palette").size(12.0).build(),
                        ])
                        .build(),
                    Skeleton::builder().width(180.0).height(12.0).build(),
                    Separator::builder().build(),
                    Breadcrumbs::builder()
                        .item("Projects")
                        .item("Toolkit")
                        .item("Components")
                        .build(),
                    MetricCard::builder()
                        .label("Render throughput")
                        .value("120 FPS")
                        .detail("Stable")
                        .tone(BadgeTone::Success)
                        .build(),
                    EmptyState::builder()
                        .title("No pending jobs")
                        .description("New jobs will appear here.")
                        .build(),
                    Tabs::builder()
                        .selected(component_tab)
                        .variant(TabsVariant::Underline)
                        .page(
                            "Summary",
                            Text::builder().value("Component summary panel").build(),
                        )
                        .page(
                            "Details",
                            Text::builder().value("Component detail panel").build(),
                        )
                        .build(),
                ],
            ),
        ])
        .build();

    let overview_page = Column::builder()
        .gap(12.0)
        .children([
            text("Toolkit overview", 22.0, 700.0),
            muted("A renderer-neutral block API with a GPUI Kit desktop adapter.", 12.0),
            card(
                "Architecture",
                [
                    text("Public facade · gpui_blocks::prelude", 14.0, 600.0),
                    text("Core model · Block / Signal / Layout", 14.0, 600.0),
                    text("Desktop adapter · ui_backend", 14.0, 600.0),
                    text("GPU transport · ui_viewport3d", 14.0, 600.0),
                ],
            ),
            card(
                "Runtime validation",
                [
                    text("Baseline workspace compilation and tests passed before this navigation patch.", 13.0, 500.0),
                    text("Stage 6.1 validation: run the workspace checks after installation.", 13.0, 500.0),
                    muted("This screen is an interactive runtime test, not a performance claim.", 11.0),
                ],
            ),
        ])
        .build();

    let reactive_page = Column::builder()
        .gap(12.0)
        .children([
            text("Reactive state", 22.0, 700.0),
            muted(
                "These values are read from application-owned typed signals.",
                12.0,
            ),
            card(
                "Live signal snapshots",
                [
                    muted("Project name", 12.0),
                    Text::builder()
                        .value(project_name)
                        .color(ACCENT)
                        .size(13.0)
                        .build(),
                    muted("Feature enabled", 12.0),
                    Text::builder()
                        .value(enabled)
                        .color(ACCENT)
                        .size(13.0)
                        .build(),
                    muted("Zoom", 12.0),
                    Text::builder().value(zoom).color(ACCENT).size(13.0).build(),
                    muted("Latest interaction", 12.0),
                    Text::builder()
                        .value(activity)
                        .color(ACCENT)
                        .size(13.0)
                        .build(),
                ],
            ),
            card(
                "Signal ownership",
                [
                    text(
                        "Signal<T> handles are Copy and renderer-neutral.",
                        13.0,
                        500.0,
                    ),
                    text("SignalLease<T> keeps each owned signal alive.", 13.0, 500.0),
                    text(
                        "UI subscribers are notified outside the arena lock.",
                        13.0,
                        500.0,
                    ),
                ],
            ),
        ])
        .build();

    let interaction = ViewportInteractionHandle::default();
    let interaction_for_reset = interaction.clone();
    let camera_reset_signal = camera_reset_count;
    let scene = SceneHandle::new(move || {
        let count = camera_reset_signal.try_get().unwrap_or_default();
        camera_reset_signal.set_if_alive(count.saturating_add(1));
        let _ = interaction_for_reset.reset_camera();
    });
    let viewport = viewport_demo(
        scene,
        instance_scale,
        interaction,
        camera_status,
        pick_status,
    );
    let viewport_page = Column::builder()
        .gap(12.0)
        .children([
            text("3D viewport integration", 22.0, 700.0),
            muted("Stage 9 adds camera navigation, pointer routing, CPU ray picking, scene selection, gizmo operations, and edit history.", 12.0),
            card(
                "Viewport input bridge",
                [
                    text("Middle drag: orbit · Right drag: pan · Wheel: zoom", 14.0, 600.0),
                    muted("This example has no live WGPU frame producer attached. The renderer remains application-driven; use on_camera_change to schedule a frame and on_pick_request with Scene::pick_viewport for selection.", 12.0),
                    viewport,
                    muted("Camera reset requests", 12.0),
                    Text::builder().value(camera_reset_count).color(ACCENT).size(13.0).build(),
                ],
            ),
        ])
        .build();

    let api_activity = activity;
    let api_page = Column::builder()
        .gap(12.0)
        .children([
            text("Public API smoke test", 22.0, 700.0),
            card(
                "Application-facing imports",
                [
                    text("use gpui_blocks::prelude::*;", 14.0, 600.0),
                    muted("Build Block trees with typed builders, Signals, and the widget macro.", 12.0),
                    Button::builder()
                        .label("Trigger facade callback")
                        .variant(Variant::Secondary)
                        .on_press(move || {
                            api_activity.set_if_alive("Public facade callback executed".to_owned());
                        })
                        .build(),
                ],
            ),
            card(
                "Current navigation example",
                [
                    text("Navigation::builder()", 14.0, 600.0),
                    text("    .selected(active_page)", 13.0, 500.0),
                    text("    .page(\"Overview\", overview)", 13.0, 500.0),
                    text("    .page(\"Components\", components)", 13.0, 500.0),
                    text("    .build();", 13.0, 500.0),
                    muted("Page changes are driven by a Signal<usize> and a retained backend subscription.", 12.0),
                ],
            ),
        ])
        .build();

    let navigation = Navigation::builder()
        .selected(active_page)
        .sidebar_width(190.0)
        .gap(16.0)
        .page("Overview", overview_page)
        .page("Components", components_page)
        .page("Reactive state", reactive_page)
        .page("3D viewport", viewport_page)
        .page("API smoke test", api_page)
        .build();

    let header = Row::builder()
        .gap(12.0)
        .align(Alignment::Center)
        .children([
            text("GPUI BLOCKS", 22.0, 800.0),
            muted("PHASE 11 · COMPONENTS & ACCESSIBILITY", 11.0),
        ])
        .build();

    let root = Column::builder()
        .gap(14.0)
        .padding(18.0)
        .width(Dimension::Fill)
        .height(Dimension::Fill)
        .background(BACKGROUND)
        .children([
            header,
            muted("A component and application toolkit built on GPUI.", 12.0),
            navigation,
            card(
                "Activity",
                [Text::builder()
                    .value(activity)
                    .color(ACCENT)
                    .size(12.0)
                    .build()],
            ),
        ])
        .build();

    // Keep every application-owned signal alive for the entire event loop.
    let leases: Vec<Box<dyn Any>> = vec![
        Box::new(project_name_lease),
        Box::new(enabled_lease),
        Box::new(zoom_lease),
        Box::new(activity_lease),
        Box::new(active_page_lease),
        Box::new(component_tab_lease),
        Box::new(camera_status_lease),
        Box::new(pick_status_lease),
        Box::new(instance_scale_lease),
        Box::new(camera_reset_count_lease),
    ];

    (root, leases)
}

fn main() {
    let (root, _signal_leases) = build_showcase();
    let _metrics = run(root);
}
