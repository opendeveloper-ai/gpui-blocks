#![forbid(unsafe_code)]

//! The application-facing facade for gpui-blocks.
//!
//! Applications can depend on this crate alone (usually renamed to
//! `my_ui`). GPUI windowing and component implementation details remain behind
//! `ui_backend`; selected GPU context and frame-bridge types are exposed for
//! applications that provide their own rendering work.

pub use ui_backend::{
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
    ToggleBuilder, Toolbar, ToolbarBuilder, UiMetrics, UiMetricsSnapshot, ValueAction, Viewport3D,
    Viewport3DBuilder, ViewportFrameError, ViewportFrameStream, run, run_with_metrics,
};
pub use ui_core::{
    Accessibility, AccessibilityRole, Action, Alignment, Block, BlockKind, Color, Dimension,
    EdgeInsets, GpuSignal, GpuSignalLease, GpuSignalSubscription, Justify, Layout, LayoutDirection,
    LiveRegion, Signal, SignalLease, SignalSubscription, Style, Variant,
};
pub use ui_macro::widget;
pub use ui_viewport3d::{
    AlphaMode, AnimationClip, AnimationError, AnimationPlayer, AssetCatalog, AssetError,
    AssetFormat, AssetId, AssetImportEvent, AssetImportInput, AssetImportJobId,
    AssetImportProgress, AssetImportRequest, AssetImportService, AssetImportStage, AssetKind,
    AssetPayload, AssetPipelineError, AssetRecord, BoundingSphere, BridgeError, Camera,
    CameraProjection, CpuFrameSnapshot, CpuStagingBridge, DebugLine, DebugOverlay,
    DebugOverlayError, DebugOverlayOptions, DirectionalLight, DrawBatchPlan, Extent2D, FrameFormat,
    FrameMetadata, FrameMetrics, FrameSample, Frustum, GizmoAxis, GizmoAxisHit, GizmoDragSession,
    GizmoMode, GltfImporter, GpuClearColor, GpuCommandError, GpuCommandManager, GpuFrameError,
    GpuFrameOutcome, GpuFrameRenderer, GpuOffscreenResourceIds, GpuOffscreenTarget, GpuResourceId,
    GpuResourceInfo, GpuResourceKind, GpuResourceRegistry, GpuResourceRegistryError,
    GpuSceneMemoryStats, GpuSceneRenderError, GpuSceneRenderStats, GpuSceneRenderer,
    GpuSceneSurfaceOutcome, GpuSubmission, InteractionError, Interpolation, LogicalExtent2D, Mat4,
    Material, Mesh, MeshId, MeshImporter, MeshVertex, NodeTransformEdit, NodeVisibilityEdit,
    ObjImporter, OrbitController, PbrMaterial, PbrMaterialError, PixelFrame, PlaybackState,
    PostProcessError, PostProcessSettings, Ray, Scene, SceneCommand, SceneCommandStack,
    SceneEditor, SceneEditorError, SceneEditorSnapshot, SceneError, SceneHandle,
    SceneHierarchyEntry, SceneNode, SceneNodeId, SceneNodeLocation, SceneNodePlacement, ScenePick,
    SceneRenderItem, SceneSelection, SelectionMode, ShadowMapSettings, ShadowSettingsError,
    SurfaceAcquireError, SurfaceLifecycleError, SurfaceResizeResult, Texture2D, TextureId,
    ToneMapping, Transform, TransformDelta, TransformEditSession, TransformGizmo,
    TransformKeyframe, TransformSnapSettings, TransformTrack, Vec3, ViewportId,
    ViewportInteractionHandle, ViewportPointerButton, ViewportPointerPosition, ViewportProfiler,
    ViewportRegistry, ViewportRuntimeError, ViewportState, WgpuContext, WgpuDeviceOptions,
    WgpuInitError, WgpuInstance, WgpuInstanceOptions, WgpuSurfaceFrame, WgpuSurfaceLifecycle,
    WgpuSurfaceOptions, WgpuSurfaceSnapshot, WgpuTextureReadback, directional_shadow_matrix,
    plan_draw_batches,
};

/// Selected GPUI Kit components for the `Custom::factory` escape hatch.
/// This intentionally re-exports component widgets, not GPUI Window/App APIs.
pub mod kit {
    pub use gpui_kit::component;
}

/// Main application import surface.
pub mod prelude {
    pub use crate::{
        Accessibility, AccessibilityRole, Action, Alert, AlertBuilder, AlertTone, Alignment,
        AlphaMode, AnimationClip, AnimationError, AnimationPlayer, AssetCatalog, AssetError,
        AssetFormat, AssetId, AssetImportEvent, AssetImportInput, AssetImportJobId,
        AssetImportProgress, AssetImportRequest, AssetImportService, AssetImportStage, AssetKind,
        AssetPayload, AssetPipelineError, AssetRecord, Avatar, AvatarBuilder, Badge, BadgeBuilder,
        BadgeSize, BadgeTone, Block, BlockKind, BoundingSphere, Breadcrumbs, BreadcrumbsBuilder,
        BridgeError, Button, ButtonBuilder, Camera, CameraProjection, Card, Color, Column,
        ContainerBuilder, CpuFrameSnapshot, CpuStagingBridge, Custom, CustomBuilder,
        CustomWidgetPayload, DebugLine, DebugOverlay, DebugOverlayError, DebugOverlayOptions,
        Dimension, DirectionalLight, DrawBatchPlan, EdgeInsets, EmptyState, EmptyStateBuilder,
        Extent2D, FrameFormat, FrameMetadata, FrameMetrics, FrameSample, Frustum, GizmoAxis,
        GizmoAxisHit, GizmoDragSession, GizmoMode, GltfImporter, GpuClearColor, GpuCommandError,
        GpuCommandManager, GpuFrameError, GpuFrameOutcome, GpuFrameRenderer,
        GpuOffscreenResourceIds, GpuOffscreenTarget, GpuResourceId, GpuResourceInfo,
        GpuResourceKind, GpuResourceRegistry, GpuResourceRegistryError, GpuSceneMemoryStats,
        GpuSceneRenderError, GpuSceneRenderStats, GpuSceneRenderer, GpuSceneSurfaceOutcome,
        GpuSignal, GpuSignalLease, GpuSignalSubscription, GpuSubmission, Input, InputBuilder,
        InputValue, InspectorPanel, InspectorPanelBuilder, InteractionError, Interpolation,
        IntoCustomWidget, IntoDimension, IntoInputValue, IntoInsets, IntoSliderModel,
        IntoTextContent, IntoToggleValue, Justify, Kbd, KbdBuilder, Layout, LayoutDirection,
        LiveRegion, LogicalExtent2D, Mat4, Material, Mesh, MeshId, MeshImporter, MeshVertex,
        MetricCard, MetricCardBuilder, Modal, ModalBuilder, Navigation, NavigationBuilder,
        NodeTransformEdit, NodeVisibilityEdit, ObjImporter, OrbitController, PbrMaterial,
        PbrMaterialError, PixelFrame, PlaybackState, PostProcessError, PostProcessSettings,
        Progress, ProgressBuilder, Ray, Row, Scene, SceneCommand, SceneCommandStack, SceneEditor,
        SceneEditorError, SceneEditorSnapshot, SceneError, SceneHandle, SceneHierarchy,
        SceneHierarchyBuilder, SceneHierarchyEntry, SceneNode, SceneNodeId, SceneNodeLocation,
        SceneNodePlacement, ScenePick, SceneRenderItem, SceneSelection, Select, SelectBuilder,
        SelectionMode, Separator, SeparatorBuilder, SeparatorOrientation, ShadowMapSettings,
        ShadowSettingsError, Signal, SignalLease, SignalSubscription, Skeleton, SkeletonBuilder,
        Slider, SliderBuilder, SplitWorkspace, SplitWorkspaceBuilder, Stack, Style,
        SurfaceAcquireError, SurfaceLifecycleError, SurfaceResizeResult, Tabs, TabsBuilder,
        TabsVariant, Text, TextBuilder, TextContent, TextSignalSource, Texture2D, TextureId,
        Toggle, ToggleBuilder, ToneMapping, Toolbar, ToolbarBuilder, Transform, TransformDelta,
        TransformEditSession, TransformGizmo, TransformKeyframe, TransformSnapSettings,
        TransformTrack, UiMetrics, UiMetricsSnapshot, ValueAction, Variant, Vec3, Viewport3D,
        Viewport3DBuilder, ViewportFrameError, ViewportFrameStream, ViewportId,
        ViewportInteractionHandle, ViewportPointerButton, ViewportPointerPosition,
        ViewportProfiler, ViewportRegistry, ViewportRuntimeError, ViewportState, WgpuContext,
        WgpuDeviceOptions, WgpuInitError, WgpuInstance, WgpuInstanceOptions, WgpuSurfaceFrame,
        WgpuSurfaceLifecycle, WgpuSurfaceOptions, WgpuSurfaceSnapshot, WgpuTextureReadback,
        directional_shadow_matrix, plan_draw_batches, run, run_with_metrics, widget,
    };
}

#[cfg(test)]
mod integration_tests {
    use super::prelude::*;
    use std::sync::Arc;

    #[widget]
    fn api_smoke_scene_editor(scene: SceneHandle, scale: GpuSignal<f32>) -> Block {
        Row {
            gap: 12.0,
            padding: 16.0,
            children: [
                Viewport3D {
                    scene: scene.clone(),
                    instance_scale: scale,
                },
                Column {
                    gap: 8.0,
                    width: 260.0,
                    children: [
                        Slider {
                            value: scale,
                            min: 0.1,
                            max: 5.0,
                        },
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

    #[test]
    fn public_prelude_exposes_wgpu_context_and_gpui_frame_stream() {
        let _instance_options = WgpuInstanceOptions::default();
        let _device_options = WgpuDeviceOptions::default();
        let stream = ViewportFrameStream::new();
        let block = Viewport3D::builder().frame_stream(stream).build();
        assert_eq!(block.kind(), BlockKind::Viewport3D);
    }

    #[test]
    fn public_prelude_exposes_signal_backed_page_navigation() {
        let (selected, _selected_lease) = Signal::new_owned(0_usize);
        let navigation = Navigation::builder()
            .selected(selected)
            .page("Overview", Text::builder().value("Overview").build())
            .page("Components", Text::builder().value("Components").build())
            .build();

        assert_eq!(navigation.kind(), BlockKind::Navigation);
        assert_eq!(navigation.children().len(), 2);
    }

    #[test]
    fn prelude_exposes_stage_eight_scene_and_material_api() {
        let mesh = Arc::new(Mesh::cube([1.0; 4]).expect("valid cube mesh"));
        let texture = Arc::new(Texture2D::new_rgba8(1, 1, vec![255; 4]).expect("valid texture"));
        let material = Material::default().with_texture(texture);
        let mut node = SceneNode::new("Facade scene node").expect("node");
        node.set_mesh(Some(mesh), material);
        let mut scene = Scene::new();
        scene.add_root(node).expect("add scene root");
        assert_eq!(scene.render_items().expect("draw items").len(), 1);
        assert!(Camera::default().view_projection(1.0).is_ok());
        let _renderer: Option<GpuSceneRenderer> = None;
    }

    #[test]
    fn prelude_exposes_stage_seven_rendering_api() {
        let clear = GpuClearColor::default();
        assert!(GpuClearColor::new(0.1, 0.2, 0.3, 1.0).is_ok());
        let registry = GpuResourceRegistry::new();
        assert!(registry.is_empty().expect("resource registry lock"));
        let _renderer_type: Option<GpuFrameRenderer> = None;
        let _target_type: Option<GpuOffscreenTarget> = None;
        let _surface_type: Option<WgpuSurfaceLifecycle<'static>> = None;
        let _ = clear;
    }

    #[test]
    fn prelude_exposes_phase_thirteen_editor_and_phase_fourteen_asset_pipeline() {
        let mut scene = Scene::new();
        let mut editor = SceneEditor::default();
        let first = editor
            .create_node(&mut scene, "First", None)
            .expect("create node");
        editor
            .select(&scene, Some(first), SelectionMode::Replace)
            .expect("select node");
        editor
            .apply_transform_delta(
                &mut scene,
                TransformDelta {
                    translation: Vec3::X,
                    ..TransformDelta::default()
                },
            )
            .expect("transform node");
        assert!(editor.undo(&mut scene).expect("undo editor operation"));
        assert!(scene.node(first).is_some());

        let _gltf_importer = GltfImporter;
        let service = AssetImportService::new(1, 2).expect("asset import service");
        let request = AssetImportRequest::obj(
            "assets/smoke.obj",
            "Smoke mesh",
            b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3".to_vec(),
        );
        assert!(service.submit(request).is_ok());
    }

    #[test]
    fn prelude_exposes_stage_ten_asset_and_multi_viewport_runtime() {
        let obj = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3";
        let mut catalog = AssetCatalog::new();
        let asset_id = catalog
            .import_obj("assets/triangle.obj", "Triangle", obj)
            .expect("OBJ import");
        assert_eq!(
            catalog.get(asset_id).expect("asset").kind(),
            AssetKind::Mesh
        );

        let mut viewports = ViewportRegistry::new();
        let viewport = viewports
            .create("Perspective", Extent2D::new(640, 480), Camera::default())
            .expect("viewport");
        let top_viewport = viewports
            .create("Top", Extent2D::new(320, 320), Camera::default())
            .expect("top viewport");
        assert_eq!(viewports.active(), Some(viewport));
        viewports
            .rename(top_viewport, "Top Orthographic")
            .expect("rename viewport");
        viewports
            .record_frame(
                viewport,
                FrameMetrics {
                    elapsed: std::time::Duration::from_millis(4),
                    draw_calls: 1,
                    triangles: 12,
                    opaque_draw_calls: 1,
                    transparent_draw_calls: 0,
                    cached_meshes: 1,
                    cached_textures: 0,
                },
            )
            .expect("record perspective frame");
        viewports
            .record_frame(
                top_viewport,
                FrameMetrics {
                    elapsed: std::time::Duration::from_millis(7),
                    draw_calls: 2,
                    triangles: 24,
                    opaque_draw_calls: 2,
                    transparent_draw_calls: 0,
                    cached_meshes: 1,
                    cached_textures: 0,
                },
            )
            .expect("record top frame");
        assert_eq!(
            viewports
                .get(viewport)
                .expect("perspective")
                .profiler()
                .latest()
                .expect("perspective sample")
                .draw_calls,
            1
        );
        assert_eq!(
            viewports
                .get(top_viewport)
                .expect("top")
                .profiler()
                .latest()
                .expect("top sample")
                .draw_calls,
            2
        );

        let overlay = DebugOverlay::build(&Scene::new(), DebugOverlayOptions::default())
            .expect("debug overlay");
        assert!(!overlay.is_empty());
        let _memory_type: Option<GpuSceneMemoryStats> = None;
    }

    #[test]
    fn prelude_exposes_stage_nine_viewport_interaction_and_editor_models() {
        let interaction = ViewportInteractionHandle::default();
        let (camera_updates, _camera_lease) = Signal::new_owned(0_u32);
        let viewport = Viewport3D::builder()
            .interaction(interaction.clone())
            .on_camera_change(move |_| {
                let next = camera_updates
                    .try_get()
                    .unwrap_or_default()
                    .saturating_add(1);
                camera_updates.set_if_alive(next);
            })
            .on_pick_request(|_| {})
            .build();
        assert_eq!(viewport.kind(), BlockKind::Viewport3D);
        assert!(interaction.camera().expect("camera").validate().is_ok());

        let mesh = Arc::new(Mesh::triangle([1.0; 4]).expect("triangle"));
        let mut node = SceneNode::new("Editable node").expect("node");
        let node_id = node.id();
        node.set_mesh(Some(mesh), Material::default());
        let mut scene = Scene::new();
        scene.add_root(node).expect("root");
        let gizmo = TransformGizmo::new(GizmoMode::Translate);
        let mut history = SceneCommandStack::default();
        let mut drag = gizmo
            .begin_drag(&scene, node_id, GizmoAxis::X)
            .expect("drag");
        drag.update(&mut scene, 0.25).expect("update");
        drag.finish(&scene, &mut history).expect("commit");
        assert!(history.undo(&mut scene).expect("undo"));
        assert_eq!(scene.hierarchy_entries().len(), 1);

        let selection = SceneSelection::default();
        assert!(selection.select(&scene, Some(node_id)).expect("select"));
        let hierarchy = SceneHierarchy::builder()
            .entries(scene.hierarchy_entries())
            .selection(selection.clone())
            .on_select_node(|_| {})
            .build();
        assert_eq!(hierarchy.children().len(), 2);
        let ray = Ray::new(Vec3::new(0.0, 0.0, 2.0), Vec3::new(0.0, 0.0, -1.0)).expect("ray");
        let _hit = scene.raycast(ray).expect("pick");
        let _pointer = ViewportPointerPosition { x: 20.0, y: 20.0 };
        let _button = ViewportPointerButton::Middle;
        let _camera_controller = OrbitController::default();
        let _interaction_error: Option<InteractionError> = None;
    }

    #[test]
    fn prelude_exposes_stage_twelve_advanced_viewport_models() {
        let pbr = PbrMaterial::new(0.2, 0.35, 0.5, 0.9).expect("PBR factors");
        assert_eq!(pbr.metallic(), 0.2);
        assert!(!ShadowMapSettings::default().enabled);
        let shadows = ShadowMapSettings::new(true, 1024, 0.002, 1).expect("shadow settings");
        assert!(shadows.enabled);
        let post =
            PostProcessSettings::new(true, 1.2, 1.0, ToneMapping::Aces).expect("post settings");
        assert_eq!(post.shader_mode(), 2);
        let clip_target = SceneNode::new("animated facade node").expect("node");
        let track = TransformTrack::new(
            clip_target.id(),
            Interpolation::Linear,
            vec![
                TransformKeyframe::new(0.0, Transform::IDENTITY).expect("first keyframe"),
                TransformKeyframe::new(1.0, Transform::IDENTITY).expect("last keyframe"),
            ],
        )
        .expect("track");
        let clip = AnimationClip::new("facade smoke", 1.0, vec![track]).expect("clip");
        let mut player = AnimationPlayer::new(clip);
        player.play();
        assert_eq!(player.advance(0.25).expect("advance"), 0.25);
        let _batch_plan = DrawBatchPlan::default();
        let frustum = Frustum::from_view_projection(Mat4::IDENTITY).expect("identity frustum");
        assert!(frustum.intersects_sphere(BoundingSphere {
            center: Vec3::ZERO,
            radius: 0.1
        }));
        assert_eq!(
            directional_shadow_matrix(&[], DirectionalLight::default()),
            None
        );
        let _ = Material::default().with_pbr(pbr);
    }

    #[test]
    fn prelude_and_widget_macro_compose_the_app_api() {
        let (scale, _scale_lease) = GpuSignal::new_owned(1.0_f32);
        let root = api_smoke_scene_editor(SceneHandle::default(), scale);
        assert_eq!(root.kind(), BlockKind::Row);
        assert_eq!(root.children().len(), 2);
    }
    #[test]
    fn phase11_public_prelude_exposes_tabs_and_accessibility() {
        let (active, _active_lease) = Signal::new_owned(0_usize);
        let tabs = Tabs::builder()
            .selected(active)
            .page("General", Text::builder().value("Settings").build())
            .page("Privacy", Text::builder().value("Privacy settings").build())
            .build();
        assert_eq!(tabs.kind(), BlockKind::Tabs);
        let label = Accessibility::new(AccessibilityRole::Heading)
            .label("Settings")
            .heading_level(1);
        let status = MetricCard::builder()
            .label("GPU")
            .value("46%")
            .detail("Normal")
            .build();
        let empty = EmptyState::builder()
            .title("No experiments")
            .description("Start a run to see results")
            .build();
        assert_eq!(label.heading_level_value(), Some(1));
        assert_eq!(
            status.accessibility().unwrap().label_text(),
            Some("GPU: 46%")
        );
        assert_eq!(
            empty.accessibility().unwrap().label_text(),
            Some("No experiments")
        );
    }
}
