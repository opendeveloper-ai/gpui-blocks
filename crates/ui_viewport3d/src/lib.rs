//! Cross-platform 3D viewport transport and GPU resource bindings.
//!
//! The stable bridge contract and CPU fallback are renderer-neutral. The
//! optional `wgpu-backend` feature adds safe texture readback/upload, surface
//! lifecycle management, a hierarchical scene model, validated mesh/camera
//! data, textured diffuse materials, and depth-tested scene rendering.

#![deny(unsafe_op_in_unsafe_fn)]

mod animation;
mod asset_pipeline;
mod assets;
mod batching;
mod cpu_staging;
mod culling;
mod debug_overlay;
mod editor;
mod error;
mod gltf;
#[cfg(feature = "wgpu-backend")]
mod gpu;
#[cfg(feature = "wgpu-backend")]
mod gpu_commands;
#[cfg(feature = "wgpu-backend")]
mod gpu_renderer;
#[cfg(feature = "wgpu-backend")]
mod gpu_resources;
#[cfg(feature = "wgpu-backend")]
mod gpu_scene_renderer;
#[cfg(feature = "wgpu-backend")]
mod gpu_surface;
mod interaction;
mod pbr;
/// Native interop capability contracts and platform-specific adapter status.
/// Their status remains `ScaffoldOnly` until hardware validation completes.
pub mod platform;
mod post_process;
mod scene;
mod shadow;
mod surface;
mod viewport_runtime;

#[cfg(feature = "wgpu-backend")]
mod wgpu_bridge;

pub use animation::{
    AnimationClip, AnimationError, AnimationPlayer, Interpolation, PlaybackState,
    TransformKeyframe, TransformTrack,
};
pub use asset_pipeline::{
    AssetImportEvent, AssetImportInput, AssetImportJobId, AssetImportProgress, AssetImportRequest,
    AssetImportService, AssetImportStage, AssetPipelineError,
};
pub use assets::{
    AssetCatalog, AssetError, AssetFormat, AssetId, AssetKind, AssetPayload, AssetRecord,
    MeshImporter, ObjImporter,
};
pub use batching::{DrawBatchPlan, plan_draw_batches};
pub use cpu_staging::{CpuFrameSnapshot, CpuStagingBridge, PixelFrame};
pub use culling::{BoundingSphere, Frustum};
pub use debug_overlay::{DebugLine, DebugOverlay, DebugOverlayError, DebugOverlayOptions};
pub use editor::{
    NodeTransformEdit, NodeVisibilityEdit, SceneEditor, SceneEditorError, SceneEditorSnapshot,
    SelectionMode, TransformDelta, TransformEditSession, TransformSnapSettings,
};
pub use error::BridgeError;
pub use gltf::GltfImporter;
#[cfg(feature = "wgpu-backend")]
pub use gpu::{WgpuContext, WgpuDeviceOptions, WgpuInitError, WgpuInstance, WgpuInstanceOptions};
#[cfg(feature = "wgpu-backend")]
pub use gpu_commands::{GpuCommandError, GpuCommandManager, GpuSubmission};
#[cfg(feature = "wgpu-backend")]
pub use gpu_renderer::{
    GpuClearColor, GpuFrameError, GpuFrameOutcome, GpuFrameRenderer, GpuOffscreenResourceIds,
    GpuOffscreenTarget,
};
#[cfg(feature = "wgpu-backend")]
pub use gpu_resources::{
    GpuResourceId, GpuResourceInfo, GpuResourceKind, GpuResourceRegistry, GpuResourceRegistryError,
};
#[cfg(feature = "wgpu-backend")]
pub use gpu_scene_renderer::{
    GpuSceneMemoryStats, GpuSceneRenderError, GpuSceneRenderStats, GpuSceneRenderer,
    GpuSceneSurfaceOutcome,
};
#[cfg(feature = "wgpu-backend")]
pub use gpu_surface::{
    LogicalExtent2D, SurfaceAcquireError, SurfaceLifecycleError, SurfaceResizeResult,
    WgpuSurfaceFrame, WgpuSurfaceLifecycle, WgpuSurfaceOptions, WgpuSurfaceSnapshot,
};
pub use interaction::{
    GizmoAxis, GizmoAxisHit, GizmoDragSession, GizmoMode, InteractionError, OrbitController, Ray,
    SceneCommand, SceneCommandStack, SceneHierarchyEntry, ScenePick, SceneSelection,
    TransformGizmo, ViewportInteractionHandle, ViewportPointerButton, ViewportPointerPosition,
};
pub use pbr::{PbrMaterial, PbrMaterialError};
pub use platform::{NativeInteropAvailability, NativeInteropPlan, NativeInteropStatus};
pub use post_process::{PostProcessError, PostProcessSettings, ToneMapping};
pub use scene::{
    AlphaMode, Camera, CameraProjection, DirectionalLight, Mat4, Material, Mesh, MeshId,
    MeshVertex, Scene, SceneError, SceneHandle, SceneNode, SceneNodeId, SceneNodeLocation,
    SceneNodePlacement, SceneRenderItem, Texture2D, TextureId, Transform, Vec3,
};
pub use shadow::{ShadowMapSettings, ShadowSettingsError, directional_shadow_matrix};
pub use surface::{BridgeKind, Extent2D, FrameFormat, FrameMetadata, SurfaceBridge};
pub use ui_core::{GpuSignal, GpuSignalLease, GpuSignalSubscription};
pub use viewport_runtime::{
    FrameMetrics, FrameSample, ViewportId, ViewportProfiler, ViewportRegistry,
    ViewportRuntimeError, ViewportState,
};

#[cfg(feature = "wgpu-backend")]
pub use wgpu_bridge::{
    GpuBufferBinding, GpuSignalBindingError, WgpuTextureReadback, bind_gpu_signal_to_buffer,
    upload_latest_to_wgpu,
};
