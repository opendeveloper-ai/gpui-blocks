//! Advanced production scene pass: metallic-roughness PBR, directional shadow
//! mapping, opaque GPU instancing, frustum culling and optional post-processing.
//!
//! Mesh/texture caches are pruned against the current scene on each render,
//! depth attachments are retained per renderer and resized on demand, and
//! explicit cache-clear operations are available for workspace lifecycle events.

use crate::batching::plan_draw_batches;
use crate::culling::Frustum;
use crate::scene::{
    Camera, DirectionalLight, Mat4, Mesh, MeshId, Scene, SceneError, SceneRenderItem, TextureId,
};
use crate::{
    DebugOverlay, Extent2D, GpuClearColor, GpuCommandError, GpuCommandManager, GpuSubmission,
    SurfaceAcquireError, WgpuContext, WgpuSurfaceLifecycle,
};
use bytemuck::{Pod, Zeroable};
use std::collections::{HashMap, HashSet};
use std::mem::size_of;
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use wgpu::util::DeviceExt;

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Failures reported by the scene renderer before/while encoding a 3D frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GpuSceneRenderError {
    Scene(SceneError),
    Command(GpuCommandError),
    InvalidExtent,
    ColorFormatMismatch {
        expected: wgpu::TextureFormat,
        actual: wgpu::TextureFormat,
    },
    CachePoisoned,
    IndexCountOverflow,
    BufferTooLarge,
    TextureTooLarge {
        width: u32,
        height: u32,
        maximum: u32,
    },
    ShadowResolutionTooLarge {
        requested: u32,
        maximum: u32,
    },
    PostProcess(crate::PostProcessError),
    Shadow(crate::ShadowSettingsError),
}

impl std::fmt::Display for GpuSceneRenderError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Scene(error) => write!(formatter, "scene data is invalid: {error}"),
            Self::Command(error) => write!(formatter, "scene GPU command failed: {error}"),
            Self::InvalidExtent => formatter.write_str("scene render extent must be non-zero"),
            Self::ColorFormatMismatch { expected, actual } => write!(
                formatter,
                "scene renderer was created for {expected:?}, but the target uses {actual:?}"
            ),
            Self::CachePoisoned => {
                formatter.write_str("scene GPU resource cache lock was poisoned")
            }
            Self::IndexCountOverflow => {
                formatter.write_str("mesh index count exceeds the draw range")
            }
            Self::BufferTooLarge => {
                formatter.write_str("mesh vertex or index data exceeds the device buffer limit")
            }
            Self::TextureTooLarge {
                width,
                height,
                maximum,
            } => write!(
                formatter,
                "material texture {width}x{height} exceeds the device limit of {maximum}x{maximum}"
            ),
            Self::ShadowResolutionTooLarge { requested, maximum } => write!(
                formatter,
                "shadow-map resolution {requested} exceeds device limit {maximum}"
            ),
            Self::PostProcess(error) => {
                write!(formatter, "post-process settings are invalid: {error}")
            }
            Self::Shadow(error) => write!(formatter, "shadow settings are invalid: {error}"),
        }
    }
}

impl std::error::Error for GpuSceneRenderError {}

impl From<SceneError> for GpuSceneRenderError {
    fn from(error: SceneError) -> Self {
        Self::Scene(error)
    }
}

impl From<GpuCommandError> for GpuSceneRenderError {
    fn from(error: GpuCommandError) -> Self {
        Self::Command(error)
    }
}

impl From<crate::PostProcessError> for GpuSceneRenderError {
    fn from(error: crate::PostProcessError) -> Self {
        Self::PostProcess(error)
    }
}

impl From<crate::ShadowSettingsError> for GpuSceneRenderError {
    fn from(error: crate::ShadowSettingsError) -> Self {
        Self::Shadow(error)
    }
}

/// Result of rendering against a surface. Acquisition failures are recoverable
/// and do not indicate a scene or pipeline failure.
#[derive(Clone, Debug)]
pub enum GpuSceneSurfaceOutcome {
    Presented {
        submission: GpuSubmission,
        stats: GpuSceneRenderStats,
        configuration_generation: u64,
        suboptimal: bool,
    },
    Skipped(SurfaceAcquireError),
}

/// Per-frame draw statistics useful for diagnostics and profiling.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuSceneRenderStats {
    pub draw_calls: u32,
    pub triangles: u64,
    pub opaque_draw_calls: u32,
    pub transparent_draw_calls: u32,
    pub cached_meshes: usize,
    pub cached_textures: usize,
    pub debug_line_vertices: u32,
    pub culled_objects: u32,
    pub visible_objects: u32,
    pub instanced_batches: u32,
}

impl GpuSceneRenderStats {
    /// Append this renderer result to a viewport's rolling CPU profiler.
    /// The elapsed value must be measured by the host around frame submission;
    /// it is not a GPU execution duration.
    pub fn record_into(self, profiler: &mut crate::ViewportProfiler, elapsed: std::time::Duration) {
        profiler.record(crate::FrameMetrics {
            elapsed,
            draw_calls: self.draw_calls,
            triangles: self.triangles,
            opaque_draw_calls: self.opaque_draw_calls,
            transparent_draw_calls: self.transparent_draw_calls,
            cached_meshes: self.cached_meshes,
            cached_textures: self.cached_textures,
        });
    }
}

/// Approximate retained device-memory footprint. Driver allocation overhead,
/// alignment and backend-private memory are not exposed by WGPU and are omitted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuSceneMemoryStats {
    pub mesh_buffer_bytes: u64,
    pub texture_bytes: u64,
    pub depth_target_bytes: u64,
    pub shadow_map_bytes: u64,
    pub post_process_bytes: u64,
    pub total_bytes: u64,
}

struct GpuMesh {
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    index_count: u32,
    byte_size: u64,
}

struct GpuDepthTarget {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    byte_size: u64,
}

struct GpuPostProcessTarget {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    byte_size: u64,
}

struct GpuShadowTarget {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    resolution: u32,
    byte_size: u64,
}

type DepthTargetCache = Mutex<Option<((u32, u32), Arc<GpuDepthTarget>)>>;

struct GpuTexture {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    byte_size: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DebugUniforms {
    view_projection: [f32; 16],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DebugVertex {
    position: [f32; 3],
    color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PostProcessUniforms {
    exposure: f32,
    contrast: f32,
    tone_mapping: u32,
    _padding: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ShadowUniforms {
    light_view_projection: [f32; 16],
}

struct PreparedDraw {
    mesh: Arc<GpuMesh>,
    _texture: Arc<GpuTexture>,
    _uniform_buffer: wgpu::Buffer,
    _instance_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    camera_distance_squared: f32,
    instance_count: u32,
}

struct PreparedShadowDraw {
    mesh: Arc<GpuMesh>,
    _instance_buffer: wgpu::Buffer,
    instance_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SceneUniforms {
    view_projection: [f32; 16],
    light_view_projection: [f32; 16],
    camera_position: [f32; 4],
    base_color: [f32; 4],
    light_direction_intensity: [f32; 4],
    light_color_ambient: [f32; 4],
    pbr_parameters: [f32; 4],
    shadow_parameters: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct InstanceRaw {
    model_0: [f32; 4],
    model_1: [f32; 4],
    model_2: [f32; 4],
    model_3: [f32; 4],
    normal_0: [f32; 4],
    normal_1: [f32; 4],
    normal_2: [f32; 4],
    normal_3: [f32; 4],
}

impl InstanceRaw {
    fn from_item(item: &SceneRenderItem) -> Self {
        let model = item.world_transform.0;
        let normal = item.world_transform.normal_matrix().0;
        Self {
            model_0: [model[0], model[1], model[2], model[3]],
            model_1: [model[4], model[5], model[6], model[7]],
            model_2: [model[8], model[9], model[10], model[11]],
            model_3: [model[12], model[13], model[14], model[15]],
            normal_0: [normal[0], normal[1], normal[2], normal[3]],
            normal_1: [normal[4], normal[5], normal[6], normal[7]],
            normal_2: [normal[8], normal[9], normal[10], normal[11]],
            normal_3: [normal[12], normal[13], normal[14], normal[15]],
        }
    }
}

struct RenderViewRequest<'a> {
    color_view: &'a wgpu::TextureView,
    extent: Extent2D,
    scene: &'a Scene,
    camera: Camera,
    clear_color: GpuClearColor,
    debug_overlay: Option<&'a DebugOverlay>,
    label: &'static str,
}

/// Reusable WGPU scene renderer for one color target format.
///
/// Construct once per viewport/format and reuse it across frames. Immutable
/// mesh geometry is uploaded once and retained by `MeshId`; material and
/// transform uniforms are refreshed for each frame.
pub struct GpuSceneRenderer {
    commands: GpuCommandManager,
    color_format: wgpu::TextureFormat,
    material_layout: wgpu::BindGroupLayout,
    opaque_pipeline: wgpu::RenderPipeline,
    transparent_pipeline: wgpu::RenderPipeline,
    debug_layout: wgpu::BindGroupLayout,
    debug_pipeline: wgpu::RenderPipeline,
    meshes: Mutex<HashMap<MeshId, Arc<GpuMesh>>>,
    textures: Mutex<HashMap<TextureId, Arc<GpuTexture>>>,
    depth_target: DepthTargetCache,
    shadow_layout: wgpu::BindGroupLayout,
    shadow_pipeline: wgpu::RenderPipeline,
    shadow_target: Mutex<Option<Arc<GpuShadowTarget>>>,
    shadow_settings: Mutex<crate::ShadowMapSettings>,
    frustum_culling_enabled: AtomicBool,
    post_process_layout: wgpu::BindGroupLayout,
    post_process_pipeline: wgpu::RenderPipeline,
    post_process_sampler: wgpu::Sampler,
    post_process_settings: Mutex<crate::PostProcessSettings>,
    post_process_target: Mutex<Option<CachedPostProcessTarget>>,
    fallback_texture: Arc<GpuTexture>,
}

type CachedPostProcessTarget = ((u32, u32), Arc<GpuPostProcessTarget>);

impl GpuSceneRenderer {
    pub fn new(context: &WgpuContext, color_format: wgpu::TextureFormat) -> Self {
        let device = context.device();
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gpui-blocks scene material layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(size_of::<SceneUniforms>() as u64),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gpui-blocks scene pipeline layout"),
            bind_group_layouts: &[Some(&material_layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gpui-blocks PBR scene shader"),
            source: wgpu::ShaderSource::Wgsl(SCENE_SHADER.into()),
        });
        let vertex_attributes = wgpu::vertex_attr_array![
            0 => Float32x3,
            1 => Float32x3,
            2 => Float32x2,
            3 => Float32x4
        ];
        let vertex_layout = wgpu::VertexBufferLayout {
            array_stride: size_of::<crate::MeshVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &vertex_attributes,
        };
        let instance_attributes = wgpu::vertex_attr_array![
            4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4,
            8 => Float32x4, 9 => Float32x4, 10 => Float32x4, 11 => Float32x4
        ];
        let instance_layout = wgpu::VertexBufferLayout {
            array_stride: size_of::<InstanceRaw>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &instance_attributes,
        };
        let opaque_pipeline = create_pipeline(
            device,
            &pipeline_layout,
            &shader,
            &vertex_layout,
            &instance_layout,
            color_format,
            false,
        );
        let transparent_pipeline = create_pipeline(
            device,
            &pipeline_layout,
            &shader,
            &vertex_layout,
            &instance_layout,
            color_format,
            true,
        );
        let shadow_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gpui-blocks directional shadow uniform layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: NonZeroU64::new(size_of::<ShadowUniforms>() as u64),
                },
                count: None,
            }],
        });
        let shadow_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("gpui-blocks directional shadow pipeline layout"),
                bind_group_layouts: &[Some(&shadow_layout)],
                immediate_size: 0,
            });
        let shadow_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gpui-blocks directional shadow depth shader"),
            source: wgpu::ShaderSource::Wgsl(SHADOW_SHADER.into()),
        });
        let shadow_pipeline = create_shadow_pipeline(
            device,
            &shadow_pipeline_layout,
            &shadow_shader,
            &vertex_layout,
            &instance_layout,
        );

        let debug_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gpui-blocks viewport debug overlay layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: NonZeroU64::new(size_of::<DebugUniforms>() as u64),
                },
                count: None,
            }],
        });
        let debug_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("gpui-blocks viewport debug overlay pipeline layout"),
                bind_group_layouts: &[Some(&debug_layout)],
                immediate_size: 0,
            });
        let debug_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gpui-blocks viewport debug line shader"),
            source: wgpu::ShaderSource::Wgsl(DEBUG_SHADER.into()),
        });
        let debug_attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4];
        let debug_vertex_layout = wgpu::VertexBufferLayout {
            array_stride: size_of::<DebugVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &debug_attributes,
        };
        let debug_pipeline = create_debug_pipeline(
            device,
            &debug_pipeline_layout,
            &debug_shader,
            &debug_vertex_layout,
            color_format,
        );
        let post_process_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("gpui-blocks post-process bind group layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: NonZeroU64::new(
                                size_of::<PostProcessUniforms>() as u64
                            ),
                        },
                        count: None,
                    },
                ],
            });
        let post_process_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("gpui-blocks post-process pipeline layout"),
                bind_group_layouts: &[Some(&post_process_layout)],
                immediate_size: 0,
            });
        let post_process_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gpui-blocks tone-mapping post-process shader"),
            source: wgpu::ShaderSource::Wgsl(POST_PROCESS_SHADER.into()),
        });
        let post_process_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("gpui-blocks fullscreen post-process pipeline"),
                layout: Some(&post_process_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &post_process_shader,
                    entry_point: Some("vs_main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &post_process_shader,
                    entry_point: Some("fs_main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
        let post_process_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("gpui-blocks post-process linear sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let commands = GpuCommandManager::new(context);
        let fallback_texture = Arc::new(upload_texture(
            device,
            commands.queue(),
            1,
            1,
            &[255, 255, 255, 255],
            "gpui-blocks default white material texture",
        ));
        Self {
            commands,
            color_format,
            material_layout,
            opaque_pipeline,
            transparent_pipeline,
            debug_layout,
            debug_pipeline,
            meshes: Mutex::new(HashMap::new()),
            textures: Mutex::new(HashMap::new()),
            depth_target: Mutex::new(None),
            shadow_layout,
            shadow_pipeline,
            shadow_target: Mutex::new(None),
            shadow_settings: Mutex::new(crate::ShadowMapSettings::default()),
            frustum_culling_enabled: AtomicBool::new(true),
            post_process_layout,
            post_process_pipeline,
            post_process_sampler,
            post_process_settings: Mutex::new(crate::PostProcessSettings::default()),
            post_process_target: Mutex::new(None),
            fallback_texture,
        }
    }

    pub const fn color_format(&self) -> wgpu::TextureFormat {
        self.color_format
    }

    /// Configure an optional fullscreen exposure/contrast/tone-mapping pass.
    pub fn set_post_process_settings(
        &self,
        settings: crate::PostProcessSettings,
    ) -> Result<(), GpuSceneRenderError> {
        settings.validate()?;
        *self
            .post_process_settings
            .lock()
            .map_err(|_| GpuSceneRenderError::CachePoisoned)? = settings;
        Ok(())
    }

    pub fn post_process_settings(&self) -> Result<crate::PostProcessSettings, GpuSceneRenderError> {
        Ok(*self
            .post_process_settings
            .lock()
            .map_err(|_| GpuSceneRenderError::CachePoisoned)?)
    }

    pub fn set_shadow_settings(
        &self,
        settings: crate::ShadowMapSettings,
    ) -> Result<(), GpuSceneRenderError> {
        settings.validate()?;
        *self
            .shadow_settings
            .lock()
            .map_err(|_| GpuSceneRenderError::CachePoisoned)? = settings;
        Ok(())
    }

    pub fn shadow_settings(&self) -> Result<crate::ShadowMapSettings, GpuSceneRenderError> {
        Ok(*self
            .shadow_settings
            .lock()
            .map_err(|_| GpuSceneRenderError::CachePoisoned)?)
    }

    /// Enable or disable CPU frustum rejection before GPU resource preparation.
    pub fn set_frustum_culling_enabled(&self, enabled: bool) {
        self.frustum_culling_enabled
            .store(enabled, Ordering::Relaxed);
    }

    /// Encode, submit, and render a complete scene into an offscreen target.
    /// The target can then be read back and published through `ViewportFrameStream`.
    pub fn render_offscreen(
        &self,
        target: &crate::GpuOffscreenTarget,
        scene: &Scene,
        camera: Camera,
        clear_color: GpuClearColor,
    ) -> Result<(GpuSubmission, GpuSceneRenderStats), GpuSceneRenderError> {
        let actual_format = crate::gpu_renderer::texture_format(target.format());
        if actual_format != self.color_format {
            return Err(GpuSceneRenderError::ColorFormatMismatch {
                expected: self.color_format,
                actual: actual_format,
            });
        }
        self.render_view(RenderViewRequest {
            color_view: target.view(),
            extent: target.extent(),
            scene,
            camera,
            clear_color,
            debug_overlay: None,
            label: "gpui-blocks offscreen 3D scene pass",
        })
    }

    /// Render a scene and a renderer-neutral grid/axis/bounds overlay to an
    /// offscreen target. Overlay lines are depth-tested after scene geometry.
    pub fn render_offscreen_with_debug_overlay(
        &self,
        target: &crate::GpuOffscreenTarget,
        scene: &Scene,
        camera: Camera,
        clear_color: GpuClearColor,
        overlay: &DebugOverlay,
    ) -> Result<(GpuSubmission, GpuSceneRenderStats), GpuSceneRenderError> {
        let actual_format = crate::gpu_renderer::texture_format(target.format());
        if actual_format != self.color_format {
            return Err(GpuSceneRenderError::ColorFormatMismatch {
                expected: self.color_format,
                actual: actual_format,
            });
        }
        self.render_view(RenderViewRequest {
            color_view: target.view(),
            extent: target.extent(),
            scene,
            camera,
            clear_color,
            debug_overlay: Some(overlay),
            label: "gpui-blocks offscreen 3D scene with debug overlay",
        })
    }

    /// Encode and present a complete scene to an acquired native surface.
    /// The renderer's color format must match the surface's selected format.
    pub fn render_surface(
        &self,
        surface: &mut WgpuSurfaceLifecycle<'_>,
        scene: &Scene,
        camera: Camera,
        clear_color: GpuClearColor,
    ) -> Result<GpuSceneSurfaceOutcome, GpuSceneRenderError> {
        self.render_surface_inner(surface, scene, camera, clear_color, None)
    }

    /// Present a scene with a depth-tested debug line overlay on a native surface.
    pub fn render_surface_with_debug_overlay(
        &self,
        surface: &mut WgpuSurfaceLifecycle<'_>,
        scene: &Scene,
        camera: Camera,
        clear_color: GpuClearColor,
        overlay: &DebugOverlay,
    ) -> Result<GpuSceneSurfaceOutcome, GpuSceneRenderError> {
        self.render_surface_inner(surface, scene, camera, clear_color, Some(overlay))
    }

    fn render_surface_inner(
        &self,
        surface: &mut WgpuSurfaceLifecycle<'_>,
        scene: &Scene,
        camera: Camera,
        clear_color: GpuClearColor,
        overlay: Option<&DebugOverlay>,
    ) -> Result<GpuSceneSurfaceOutcome, GpuSceneRenderError> {
        if surface.format() != self.color_format {
            return Err(GpuSceneRenderError::ColorFormatMismatch {
                expected: self.color_format,
                actual: surface.format(),
            });
        }
        let snapshot = surface.snapshot();
        let Some(extent) = snapshot.physical_extent else {
            return Ok(GpuSceneSurfaceOutcome::Skipped(
                SurfaceAcquireError::Suspended,
            ));
        };
        let frame = match surface.acquire() {
            Ok(frame) => frame,
            Err(error) => return Ok(GpuSceneSurfaceOutcome::Skipped(error)),
        };
        let suboptimal = frame.is_suboptimal();
        let view = frame
            .texture()
            .create_view(&wgpu::TextureViewDescriptor::default());
        let (submission, stats) = self.render_view(RenderViewRequest {
            color_view: &view,
            extent,
            scene,
            camera,
            clear_color,
            debug_overlay: overlay,
            label: "gpui-blocks surface 3D scene pass",
        })?;
        frame.present(self.commands.queue());
        Ok(GpuSceneSurfaceOutcome::Presented {
            submission,
            stats,
            configuration_generation: snapshot.configuration_generation,
            suboptimal,
        })
    }

    /// Return the number of retained geometry buffers.
    pub fn cached_mesh_count(&self) -> Result<usize, GpuSceneRenderError> {
        self.meshes
            .lock()
            .map(|cache| cache.len())
            .map_err(|_| GpuSceneRenderError::CachePoisoned)
    }

    /// Release all cached geometry buffers. Already-submitted command buffers
    /// retain the resources they reference until WGPU finishes those commands.
    pub fn clear_mesh_cache(&self) -> Result<usize, GpuSceneRenderError> {
        let mut cache = self
            .meshes
            .lock()
            .map_err(|_| GpuSceneRenderError::CachePoisoned)?;
        let removed = cache.len();
        cache.clear();
        Ok(removed)
    }

    pub fn cached_texture_count(&self) -> Result<usize, GpuSceneRenderError> {
        self.textures
            .lock()
            .map(|cache| cache.len())
            .map_err(|_| GpuSceneRenderError::CachePoisoned)
    }

    pub fn clear_texture_cache(&self) -> Result<usize, GpuSceneRenderError> {
        let mut cache = self
            .textures
            .lock()
            .map_err(|_| GpuSceneRenderError::CachePoisoned)?;
        let removed = cache.len();
        cache.clear();
        Ok(removed)
    }

    /// Approximate bytes retained by this renderer's geometry, textures and
    /// current-size depth target. This is diagnostic accounting, not a driver
    /// memory-budget guarantee.
    pub fn memory_stats(&self) -> Result<GpuSceneMemoryStats, GpuSceneRenderError> {
        let mesh_buffer_bytes = self
            .meshes
            .lock()
            .map_err(|_| GpuSceneRenderError::CachePoisoned)?
            .values()
            .fold(0_u64, |total, mesh| total.saturating_add(mesh.byte_size));
        let texture_bytes = self
            .textures
            .lock()
            .map_err(|_| GpuSceneRenderError::CachePoisoned)?
            .values()
            .fold(self.fallback_texture.byte_size, |total, texture| {
                total.saturating_add(texture.byte_size)
            });
        let depth_target_bytes = self
            .depth_target
            .lock()
            .map_err(|_| GpuSceneRenderError::CachePoisoned)?
            .as_ref()
            .map(|(_, target)| target.byte_size)
            .unwrap_or(0);
        let shadow_map_bytes = self
            .shadow_target
            .lock()
            .map_err(|_| GpuSceneRenderError::CachePoisoned)?
            .as_ref()
            .map(|target| target.byte_size)
            .unwrap_or(0);
        let post_process_bytes = self
            .post_process_target
            .lock()
            .map_err(|_| GpuSceneRenderError::CachePoisoned)?
            .as_ref()
            .map(|(_, target)| target.byte_size)
            .unwrap_or(0);
        let total_bytes = mesh_buffer_bytes
            .saturating_add(texture_bytes)
            .saturating_add(depth_target_bytes)
            .saturating_add(shadow_map_bytes)
            .saturating_add(post_process_bytes);
        Ok(GpuSceneMemoryStats {
            mesh_buffer_bytes,
            texture_bytes,
            depth_target_bytes,
            shadow_map_bytes,
            post_process_bytes,
            total_bytes,
        })
    }

    fn resolve_depth_target(
        &self,
        extent: Extent2D,
    ) -> Result<Arc<GpuDepthTarget>, GpuSceneRenderError> {
        let key = (extent.width, extent.height);
        let mut cached = self
            .depth_target
            .lock()
            .map_err(|_| GpuSceneRenderError::CachePoisoned)?;
        if let Some((cached_key, target)) = cached.as_ref()
            && *cached_key == key
        {
            return Ok(Arc::clone(target));
        }
        let texture = self
            .commands
            .device()
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("gpui-blocks pooled scene depth attachment"),
                size: wgpu::Extent3d {
                    width: extent.width,
                    height: extent.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let byte_size = u64::from(extent.width)
            .saturating_mul(u64::from(extent.height))
            .saturating_mul(4);
        let target = Arc::new(GpuDepthTarget {
            _texture: texture,
            view,
            byte_size,
        });
        *cached = Some((key, Arc::clone(&target)));
        Ok(target)
    }

    fn resolve_shadow_target(
        &self,
        resolution: u32,
    ) -> Result<Arc<GpuShadowTarget>, GpuSceneRenderError> {
        let mut cached = self
            .shadow_target
            .lock()
            .map_err(|_| GpuSceneRenderError::CachePoisoned)?;
        if let Some(target) = cached.as_ref()
            && target.resolution == resolution
        {
            return Ok(Arc::clone(target));
        }
        let texture = self
            .commands
            .device()
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("gpui-blocks directional shadow depth map"),
                size: wgpu::Extent3d {
                    width: resolution,
                    height: resolution,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let sampler = self
            .commands
            .device()
            .create_sampler(&wgpu::SamplerDescriptor {
                label: Some("gpui-blocks directional shadow comparison sampler"),
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                address_mode_w: wgpu::AddressMode::ClampToEdge,
                // Manual PCF offsets are evaluated in WGSL; nearest comparison
                // avoids relying on optional linear-filterable depth formats.
                mag_filter: wgpu::FilterMode::Nearest,
                min_filter: wgpu::FilterMode::Nearest,
                mipmap_filter: wgpu::MipmapFilterMode::Nearest,
                compare: Some(wgpu::CompareFunction::LessEqual),
                ..Default::default()
            });
        let byte_size = u64::from(resolution)
            .saturating_mul(u64::from(resolution))
            .saturating_mul(4);
        let target = Arc::new(GpuShadowTarget {
            _texture: texture,
            view,
            sampler,
            resolution,
            byte_size,
        });
        *cached = Some(Arc::clone(&target));
        Ok(target)
    }

    fn resolve_post_process_target(
        &self,
        extent: Extent2D,
    ) -> Result<Arc<GpuPostProcessTarget>, GpuSceneRenderError> {
        let key = (extent.width, extent.height);
        let mut cached = self
            .post_process_target
            .lock()
            .map_err(|_| GpuSceneRenderError::CachePoisoned)?;
        if let Some((cached_key, target)) = cached.as_ref()
            && *cached_key == key
        {
            return Ok(Arc::clone(target));
        }
        let texture = self
            .commands
            .device()
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("gpui-blocks retained post-process color target"),
                size: wgpu::Extent3d {
                    width: extent.width,
                    height: extent.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.color_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let byte_size = u64::from(extent.width)
            .saturating_mul(u64::from(extent.height))
            .saturating_mul(4);
        let target = Arc::new(GpuPostProcessTarget {
            _texture: texture,
            view,
            byte_size,
        });
        *cached = Some((key, Arc::clone(&target)));
        Ok(target)
    }

    fn render_view(
        &self,
        request: RenderViewRequest<'_>,
    ) -> Result<(GpuSubmission, GpuSceneRenderStats), GpuSceneRenderError> {
        let RenderViewRequest {
            color_view,
            extent,
            scene,
            camera,
            clear_color,
            debug_overlay,
            label,
        } = request;
        if extent.width == 0 || extent.height == 0 {
            return Err(GpuSceneRenderError::InvalidExtent);
        }
        let aspect_ratio = extent.width as f32 / extent.height as f32;
        let view_projection = camera.view_projection(aspect_ratio)?;
        let all_items = scene.render_items()?;
        let original_object_count = all_items.len();
        let mut visible_indices = (0..all_items.len()).collect::<Vec<_>>();
        if self.frustum_culling_enabled.load(Ordering::Relaxed)
            && let Some(frustum) = Frustum::from_view_projection(view_projection)
        {
            visible_indices
                .retain(|index| frustum.intersects_sphere(all_items[*index].world_bounds));
        }
        let culled_objects = original_object_count.saturating_sub(visible_indices.len());
        let items = visible_indices
            .iter()
            .map(|index| all_items[*index].clone())
            .collect::<Vec<_>>();
        // Resolve mesh geometry once from the full scene so camera culling does
        // not evict and re-upload off-screen shadow casters every frame.
        let all_meshes = self.resolve_meshes(&all_items)?;
        let meshes = visible_indices
            .iter()
            .map(|index| Arc::clone(&all_meshes[*index]))
            .collect::<Vec<_>>();
        let textures = self.resolve_textures(&items)?;
        let light = scene.directional_light();
        let shadow_settings = self.shadow_settings()?;
        // Shadow fitting uses the complete scene, not only camera-visible items:
        // an off-screen object can still cast a shadow into the current view.
        let light_view_projection =
            crate::directional_shadow_matrix(&all_items, light).unwrap_or(Mat4::IDENTITY);
        let maximum_shadow_resolution = self.commands.device().limits().max_texture_dimension_2d;
        if shadow_settings.enabled && shadow_settings.resolution > maximum_shadow_resolution {
            return Err(GpuSceneRenderError::ShadowResolutionTooLarge {
                requested: shadow_settings.resolution,
                maximum: maximum_shadow_resolution,
            });
        }
        let target_resolution = if shadow_settings.enabled {
            shadow_settings.resolution
        } else {
            1
        };
        let shadow_target = self.resolve_shadow_target(target_resolution)?;
        let batch_plan = plan_draw_batches(&items);
        let mut opaque = Vec::with_capacity(batch_plan.opaque_batches.len());
        let mut transparent = Vec::with_capacity(batch_plan.transparent_items.len());
        let mut triangle_count = 0_u64;

        for item in &items {
            let mesh = item.mesh.indices().len() as u64;
            triangle_count = triangle_count.saturating_add(mesh / 3);
        }

        for group in batch_plan.opaque_batches {
            let Some(&first_index) = group.first() else {
                continue;
            };
            let first_item = &items[first_index];
            let gpu_mesh = Arc::clone(&meshes[first_index]);
            let gpu_texture = Arc::clone(&textures[first_index]);
            let instances = group
                .iter()
                .map(|index| InstanceRaw::from_item(&items[*index]))
                .collect::<Vec<_>>();
            let instance_count = u32::try_from(instances.len()).unwrap_or(u32::MAX);
            let uniforms = make_uniforms(
                first_item,
                view_projection,
                light_view_projection,
                light,
                camera.position,
                shadow_settings,
            );
            let uniform_buffer =
                self.commands
                    .device()
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("gpui-blocks opaque batch scene uniforms"),
                        contents: bytemuck::bytes_of(&uniforms),
                        usage: wgpu::BufferUsages::UNIFORM,
                    });
            let instance_buffer =
                self.commands
                    .device()
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("gpui-blocks opaque instance transforms"),
                        contents: bytemuck::cast_slice(&instances),
                        usage: wgpu::BufferUsages::VERTEX,
                    });
            let bind_group =
                self.create_material_bind_group(&uniform_buffer, &gpu_texture, &shadow_target);
            let center = group.iter().fold(crate::Vec3::ZERO, |sum, index| {
                sum + items[*index].world_bounds.center
            }) / instances.len().max(1) as f32;
            let camera_delta = center - camera.position;
            opaque.push(PreparedDraw {
                mesh: gpu_mesh,
                _texture: gpu_texture,
                _uniform_buffer: uniform_buffer,
                _instance_buffer: instance_buffer,
                bind_group,
                camera_distance_squared: camera_delta.dot(camera_delta),
                instance_count,
            });
        }

        for index in batch_plan.transparent_items {
            let item = &items[index];
            let gpu_mesh = Arc::clone(&meshes[index]);
            let gpu_texture = Arc::clone(&textures[index]);
            let instance = [InstanceRaw::from_item(item)];
            let uniforms = make_uniforms(
                item,
                view_projection,
                light_view_projection,
                light,
                camera.position,
                shadow_settings,
            );
            let uniform_buffer =
                self.commands
                    .device()
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("gpui-blocks transparent object scene uniforms"),
                        contents: bytemuck::bytes_of(&uniforms),
                        usage: wgpu::BufferUsages::UNIFORM,
                    });
            let instance_buffer =
                self.commands
                    .device()
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("gpui-blocks transparent object transform"),
                        contents: bytemuck::cast_slice(&instance),
                        usage: wgpu::BufferUsages::VERTEX,
                    });
            let bind_group =
                self.create_material_bind_group(&uniform_buffer, &gpu_texture, &shadow_target);
            let camera_delta = item.world_bounds.center - camera.position;
            transparent.push(PreparedDraw {
                mesh: gpu_mesh,
                _texture: gpu_texture,
                _uniform_buffer: uniform_buffer,
                _instance_buffer: instance_buffer,
                bind_group,
                camera_distance_squared: camera_delta.dot(camera_delta),
                instance_count: 1,
            });
        }
        // Alpha blended surfaces remain per-object and are rendered far-to-near.
        transparent.sort_by(|left, right| {
            right
                .camera_distance_squared
                .partial_cmp(&left.camera_distance_squared)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        let debug_vertices = debug_overlay
            .map(|overlay| {
                let mut vertices = Vec::with_capacity(overlay.lines().len().saturating_mul(2));
                for line in overlay.lines() {
                    for point in [line.start, line.end] {
                        vertices.push(DebugVertex {
                            position: point.to_array(),
                            color: line.color,
                        });
                    }
                }
                vertices
            })
            .unwrap_or_default();
        let debug_line_vertices = u32::try_from(debug_vertices.len()).unwrap_or(u32::MAX);
        let debug_vertex_buffer = if debug_vertices.is_empty() {
            None
        } else {
            Some(
                self.commands
                    .device()
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("gpui-blocks viewport debug overlay vertices"),
                        contents: bytemuck::cast_slice(&debug_vertices),
                        usage: wgpu::BufferUsages::VERTEX,
                    }),
            )
        };
        let debug_uniform_buffer = debug_vertex_buffer.as_ref().map(|_| {
            self.commands
                .device()
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("gpui-blocks viewport debug overlay camera uniforms"),
                    contents: bytemuck::bytes_of(&DebugUniforms {
                        view_projection: view_projection.0,
                    }),
                    usage: wgpu::BufferUsages::UNIFORM,
                })
        });
        let debug_bind_group = debug_uniform_buffer.as_ref().map(|uniform_buffer| {
            self.commands
                .device()
                .create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("gpui-blocks viewport debug overlay bind group"),
                    layout: &self.debug_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform_buffer.as_entire_binding(),
                    }],
                })
        });

        let (shadow_draws, shadow_bind_group) = if shadow_settings.enabled {
            let shadow_plan = plan_draw_batches(&all_items);
            let mut draws = Vec::with_capacity(shadow_plan.opaque_batches.len());
            for group in shadow_plan.opaque_batches {
                let Some(&first_index) = group.first() else {
                    continue;
                };
                let instances = group
                    .iter()
                    .map(|index| InstanceRaw::from_item(&all_items[*index]))
                    .collect::<Vec<_>>();
                let instance_count = u32::try_from(instances.len()).unwrap_or(u32::MAX);
                let instance_buffer =
                    self.commands
                        .device()
                        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                            label: Some("gpui-blocks complete-scene shadow caster transforms"),
                            contents: bytemuck::cast_slice(&instances),
                            usage: wgpu::BufferUsages::VERTEX,
                        });
                draws.push(PreparedShadowDraw {
                    mesh: Arc::clone(&all_meshes[first_index]),
                    _instance_buffer: instance_buffer,
                    instance_count,
                });
            }
            let uniform_buffer =
                self.commands
                    .device()
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("gpui-blocks directional shadow frame uniforms"),
                        contents: bytemuck::bytes_of(&ShadowUniforms {
                            light_view_projection: light_view_projection.0,
                        }),
                        usage: wgpu::BufferUsages::UNIFORM,
                    });
            let bind_group = self
                .commands
                .device()
                .create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("gpui-blocks directional shadow frame bind group"),
                    layout: &self.shadow_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform_buffer.as_entire_binding(),
                    }],
                });
            (draws, Some((uniform_buffer, bind_group)))
        } else {
            (Vec::new(), None)
        };

        let depth_target = self.resolve_depth_target(extent)?;
        let post_process_settings = self.post_process_settings()?;
        let post_process_target = if post_process_settings.enabled {
            Some(self.resolve_post_process_target(extent)?)
        } else {
            None
        };
        let scene_color_view = post_process_target
            .as_ref()
            .map_or(color_view, |target| &target.view);
        let post_process_bind_group = if let Some(target) = &post_process_target {
            let uniforms = PostProcessUniforms {
                exposure: post_process_settings.exposure,
                contrast: post_process_settings.contrast,
                tone_mapping: post_process_settings.shader_mode(),
                _padding: 0,
            };
            let uniform_buffer =
                self.commands
                    .device()
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("gpui-blocks post-process settings uniform"),
                        contents: bytemuck::bytes_of(&uniforms),
                        usage: wgpu::BufferUsages::UNIFORM,
                    });
            let bind_group = self
                .commands
                .device()
                .create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("gpui-blocks post-process source bind group"),
                    layout: &self.post_process_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&target.view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.post_process_sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: uniform_buffer.as_entire_binding(),
                        },
                    ],
                });
            Some((uniform_buffer, bind_group))
        } else {
            None
        };
        let mut encoder = self.commands.create_encoder(Some(label));
        if let Some((_shadow_uniform_buffer, shadow_bind_group)) = &shadow_bind_group {
            let shadow_attachments = [];
            let mut shadow_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("gpui-blocks directional shadow depth pass"),
                color_attachments: &shadow_attachments,
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &shadow_target.view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            shadow_pass.set_pipeline(&self.shadow_pipeline);
            shadow_pass.set_bind_group(0, shadow_bind_group, &[]);
            for draw in &shadow_draws {
                shadow_pass.set_vertex_buffer(0, draw.mesh.vertex_buffer.slice(..));
                shadow_pass.set_vertex_buffer(1, draw._instance_buffer.slice(..));
                shadow_pass
                    .set_index_buffer(draw.mesh.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
                shadow_pass.draw_indexed(0..draw.mesh.index_count, 0, 0..draw.instance_count);
            }
        }
        let color_attachments = [Some(wgpu::RenderPassColorAttachment {
            view: scene_color_view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(clear_color.as_wgpu()),
                store: wgpu::StoreOp::Store,
            },
        })];
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &color_attachments,
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_target.view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.opaque_pipeline);
            for draw in &opaque {
                encode_draw(&mut pass, draw);
            }
            pass.set_pipeline(&self.transparent_pipeline);
            for draw in &transparent {
                encode_draw(&mut pass, draw);
            }
            if let (Some(vertex_buffer), Some(bind_group)) =
                (&debug_vertex_buffer, &debug_bind_group)
            {
                pass.set_pipeline(&self.debug_pipeline);
                pass.set_bind_group(0, bind_group, &[]);
                pass.set_vertex_buffer(0, vertex_buffer.slice(..));
                pass.draw(0..debug_line_vertices, 0..1);
            }
        }
        if let Some((_uniform_buffer, bind_group)) = &post_process_bind_group {
            let post_attachments = [Some(wgpu::RenderPassColorAttachment {
                view: color_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })];
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("gpui-blocks fullscreen post-process pass"),
                color_attachments: &post_attachments,
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.post_process_pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        let submission = self.commands.submit([encoder.finish()])?;
        let opaque_count = u32::try_from(opaque.len()).unwrap_or(u32::MAX);
        let transparent_count = u32::try_from(transparent.len()).unwrap_or(u32::MAX);
        let stats = GpuSceneRenderStats {
            draw_calls: opaque_count.saturating_add(transparent_count),
            triangles: triangle_count,
            opaque_draw_calls: opaque_count,
            transparent_draw_calls: transparent_count,
            cached_meshes: self.cached_mesh_count()?,
            cached_textures: self.cached_texture_count()?,
            debug_line_vertices,
            culled_objects: u32::try_from(culled_objects).unwrap_or(u32::MAX),
            visible_objects: u32::try_from(items.len()).unwrap_or(u32::MAX),
            instanced_batches: u32::try_from(
                opaque.iter().filter(|draw| draw.instance_count > 1).count(),
            )
            .unwrap_or(u32::MAX),
        };
        Ok((submission, stats))
    }

    fn create_material_bind_group(
        &self,
        uniform_buffer: &wgpu::Buffer,
        texture: &GpuTexture,
        shadow: &GpuShadowTarget,
    ) -> wgpu::BindGroup {
        self.commands
            .device()
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("gpui-blocks scene material bind group"),
                layout: &self.material_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&texture.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&texture.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&shadow.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::Sampler(&shadow.sampler),
                    },
                ],
            })
    }

    fn resolve_meshes(
        &self,
        items: &[SceneRenderItem],
    ) -> Result<Vec<Arc<GpuMesh>>, GpuSceneRenderError> {
        let live_ids = items
            .iter()
            .map(|item| item.mesh.id())
            .collect::<HashSet<_>>();
        let mut cache = self
            .meshes
            .lock()
            .map_err(|_| GpuSceneRenderError::CachePoisoned)?;
        // Remove geometry no longer referenced by the rendered scene. WGPU
        // command submissions retain their own references when already encoded.
        cache.retain(|mesh_id, _| live_ids.contains(mesh_id));
        let mut resolved = Vec::with_capacity(items.len());
        for item in items {
            let mesh = item.mesh.as_ref();
            let gpu_mesh = if let Some(existing) = cache.get(&mesh.id()) {
                Arc::clone(existing)
            } else {
                let uploaded = Arc::new(upload_mesh(self.commands.device(), mesh)?);
                cache.insert(mesh.id(), Arc::clone(&uploaded));
                uploaded
            };
            resolved.push(gpu_mesh);
        }
        Ok(resolved)
    }

    fn resolve_textures(
        &self,
        items: &[SceneRenderItem],
    ) -> Result<Vec<Arc<GpuTexture>>, GpuSceneRenderError> {
        let live_ids = items
            .iter()
            .filter_map(|item| item.material.texture().map(|texture| texture.id()))
            .collect::<HashSet<_>>();
        let mut cache = self
            .textures
            .lock()
            .map_err(|_| GpuSceneRenderError::CachePoisoned)?;
        cache.retain(|texture_id, _| live_ids.contains(texture_id));
        let mut resolved = Vec::with_capacity(items.len());
        for item in items {
            let Some(texture) = item.material.texture() else {
                resolved.push(Arc::clone(&self.fallback_texture));
                continue;
            };
            let maximum = self.commands.device().limits().max_texture_dimension_2d;
            if texture.width() > maximum || texture.height() > maximum {
                return Err(GpuSceneRenderError::TextureTooLarge {
                    width: texture.width(),
                    height: texture.height(),
                    maximum,
                });
            }
            let gpu_texture = if let Some(existing) = cache.get(&texture.id()) {
                Arc::clone(existing)
            } else {
                let uploaded = Arc::new(upload_texture(
                    self.commands.device(),
                    self.commands.queue(),
                    texture.width(),
                    texture.height(),
                    texture.pixels(),
                    "gpui-blocks scene material texture",
                ));
                cache.insert(texture.id(), Arc::clone(&uploaded));
                uploaded
            };
            resolved.push(gpu_texture);
        }
        Ok(resolved)
    }
}

fn upload_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    width: u32,
    height: u32,
    pixels: &[u8],
    label: &'static str,
) -> GpuTexture {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        pixels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("gpui-blocks scene material sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Nearest,
        ..Default::default()
    });
    let byte_size = u64::from(width)
        .saturating_mul(u64::from(height))
        .saturating_mul(4);
    GpuTexture {
        _texture: texture,
        view,
        sampler,
        byte_size,
    }
}

fn upload_mesh(device: &wgpu::Device, mesh: &Mesh) -> Result<GpuMesh, GpuSceneRenderError> {
    let index_count =
        u32::try_from(mesh.indices().len()).map_err(|_| GpuSceneRenderError::IndexCountOverflow)?;
    let vertex_bytes = size_of::<crate::MeshVertex>()
        .checked_mul(mesh.vertices().len())
        .ok_or(GpuSceneRenderError::BufferTooLarge)?;
    let index_bytes = size_of::<u32>()
        .checked_mul(mesh.indices().len())
        .ok_or(GpuSceneRenderError::BufferTooLarge)?;
    if vertex_bytes as u64 > device.limits().max_buffer_size
        || index_bytes as u64 > device.limits().max_buffer_size
    {
        return Err(GpuSceneRenderError::BufferTooLarge);
    }
    let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("gpui-blocks scene mesh vertices"),
        contents: bytemuck::cast_slice(mesh.vertices()),
        usage: wgpu::BufferUsages::VERTEX,
    });
    let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("gpui-blocks scene mesh indices"),
        contents: bytemuck::cast_slice(mesh.indices()),
        usage: wgpu::BufferUsages::INDEX,
    });
    let byte_size = u64::try_from(vertex_bytes)
        .unwrap_or(u64::MAX)
        .saturating_add(u64::try_from(index_bytes).unwrap_or(u64::MAX));
    Ok(GpuMesh {
        vertex_buffer,
        index_buffer,
        index_count,
        byte_size,
    })
}

fn make_uniforms(
    item: &SceneRenderItem,
    view_projection: Mat4,
    light_view_projection: Mat4,
    light: DirectionalLight,
    camera_position: crate::Vec3,
    shadow_settings: crate::ShadowMapSettings,
) -> SceneUniforms {
    let direction = light
        .direction
        .normalized()
        .unwrap_or(crate::Vec3::new(0.0, -1.0, 0.0));
    let material = &item.material;
    let pbr = material.pbr();
    SceneUniforms {
        view_projection: view_projection.0,
        light_view_projection: light_view_projection.0,
        camera_position: [camera_position.x, camera_position.y, camera_position.z, 1.0],
        base_color: material.base_color(),
        light_direction_intensity: [
            direction.x,
            direction.y,
            direction.z,
            light.intensity * material.diffuse(),
        ],
        light_color_ambient: [
            light.color[0],
            light.color[1],
            light.color[2],
            material.ambient(),
        ],
        pbr_parameters: pbr.to_array(),
        shadow_parameters: [
            shadow_settings.depth_bias,
            shadow_settings.pcf_radius as f32,
            if shadow_settings.enabled { 1.0 } else { 0.0 },
            0.0,
        ],
    }
}

fn encode_draw<'pass>(pass: &mut wgpu::RenderPass<'pass>, draw: &'pass PreparedDraw) {
    pass.set_bind_group(0, &draw.bind_group, &[]);
    pass.set_vertex_buffer(0, draw.mesh.vertex_buffer.slice(..));
    pass.set_vertex_buffer(1, draw._instance_buffer.slice(..));
    pass.set_index_buffer(draw.mesh.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
    pass.draw_indexed(0..draw.mesh.index_count, 0, 0..draw.instance_count);
}

fn create_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    vertex_layout: &wgpu::VertexBufferLayout<'_>,
    instance_layout: &wgpu::VertexBufferLayout<'_>,
    color_format: wgpu::TextureFormat,
    transparent: bool,
) -> wgpu::RenderPipeline {
    let blend = transparent.then_some(wgpu::BlendState::ALPHA_BLENDING);
    // WGPU 30 models each vertex-buffer slot as an optional layout.
    let buffers = [Some(vertex_layout.clone()), Some(instance_layout.clone())];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(if transparent {
            "gpui-blocks transparent scene pipeline"
        } else {
            "gpui-blocks opaque scene pipeline"
        }),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &buffers,
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(!transparent),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: color_format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn create_shadow_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    vertex_layout: &wgpu::VertexBufferLayout<'_>,
    instance_layout: &wgpu::VertexBufferLayout<'_>,
) -> wgpu::RenderPipeline {
    let buffers = [Some(vertex_layout.clone()), Some(instance_layout.clone())];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("gpui-blocks directional shadow depth pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &buffers,
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState {
                constant: 2,
                slope_scale: 2.0,
                clamp: 0.0,
            },
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: None,
        multiview_mask: None,
        cache: None,
    })
}

fn create_debug_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    vertex_layout: &wgpu::VertexBufferLayout<'_>,
    color_format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let buffers = [Some(vertex_layout.clone())];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("gpui-blocks viewport debug overlay pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &buffers,
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::LineList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: color_format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

const DEBUG_SHADER: &str = r#"
struct DebugUniforms { view_projection: mat4x4<f32>, };
@group(0) @binding(0) var<uniform> debug: DebugUniforms;
struct VertexInput { @location(0) position: vec3<f32>, @location(1) color: vec4<f32>, };
struct VertexOutput { @builtin(position) clip_position: vec4<f32>, @location(0) color: vec4<f32>, };
@vertex fn vs_main(input: VertexInput) -> VertexOutput { var output: VertexOutput; output.clip_position = debug.view_projection * vec4<f32>(input.position, 1.0); output.color = input.color; return output; }
@fragment fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> { return input.color; }
"#;

const SCENE_SHADER: &str = r#"
struct SceneUniforms {
    view_projection: mat4x4<f32>,
    light_view_projection: mat4x4<f32>,
    camera_position: vec4<f32>,
    base_color: vec4<f32>,
    light_direction_intensity: vec4<f32>,
    light_color_ambient: vec4<f32>,
    pbr_parameters: vec4<f32>,
    shadow_parameters: vec4<f32>,
};

@group(0) @binding(0) var<uniform> scene: SceneUniforms;
@group(0) @binding(1) var diffuse_texture: texture_2d<f32>;
@group(0) @binding(2) var diffuse_sampler: sampler;
@group(0) @binding(3) var shadow_texture: texture_depth_2d;
@group(0) @binding(4) var shadow_sampler: sampler_comparison;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) model_0: vec4<f32>,
    @location(5) model_1: vec4<f32>,
    @location(6) model_2: vec4<f32>,
    @location(7) model_3: vec4<f32>,
    @location(8) normal_0: vec4<f32>,
    @location(9) normal_1: vec4<f32>,
    @location(10) normal_2: vec4<f32>,
    @location(11) normal_3: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) vertex_color: vec4<f32>,
};

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    var output: VertexOutput;
    let model = mat4x4<f32>(input.model_0, input.model_1, input.model_2, input.model_3);
    let normal_matrix = mat4x4<f32>(input.normal_0, input.normal_1, input.normal_2, input.normal_3);
    let world_position = model * vec4<f32>(input.position, 1.0);
    output.clip_position = scene.view_projection * world_position;
    output.world_position = world_position.xyz;
    output.world_normal = normalize((normal_matrix * vec4<f32>(input.normal, 0.0)).xyz);
    output.uv = input.uv;
    output.vertex_color = input.color * scene.base_color;
    return output;
}

fn distribution_ggx(n_dot_h: f32, roughness: f32) -> f32 {
    let alpha = roughness * roughness;
    let alpha_squared = alpha * alpha;
    let denominator = n_dot_h * n_dot_h * (alpha_squared - 1.0) + 1.0;
    return alpha_squared / max(3.14159265 * denominator * denominator, 0.000001);
}

fn geometry_schlick_ggx(n_dot_v: f32, roughness: f32) -> f32 {
    let k = (roughness + 1.0) * (roughness + 1.0) / 8.0;
    return n_dot_v / max(n_dot_v * (1.0 - k) + k, 0.000001);
}

fn fresnel_schlick(cos_theta: f32, f0: vec3<f32>) -> vec3<f32> {
    return f0 + (vec3<f32>(1.0) - f0) * pow(clamp(1.0 - cos_theta, 0.0, 1.0), 5.0);
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let texel = textureSample(diffuse_texture, diffuse_sampler, input.uv);
    let surface = texel * input.vertex_color;
    let albedo = max(surface.rgb, vec3<f32>(0.0));
    let metallic = clamp(scene.pbr_parameters.x, 0.0, 1.0);
    let roughness = clamp(scene.pbr_parameters.y, 0.04, 1.0);
    let reflectance = clamp(scene.pbr_parameters.z, 0.0, 1.0);
    let ao = clamp(scene.pbr_parameters.w, 0.0, 1.0);
    let n = normalize(input.world_normal);
    let v = normalize(scene.camera_position.xyz - input.world_position);
    let l = normalize(-scene.light_direction_intensity.xyz);
    let h = normalize(v + l);
    let n_dot_l = max(dot(n, l), 0.0);
    let n_dot_v = max(dot(n, v), 0.0001);
    let n_dot_h = max(dot(n, h), 0.0);
    let v_dot_h = max(dot(v, h), 0.0);
    let dielectric_f0 = vec3<f32>(0.16 * reflectance * reflectance);
    let f0 = mix(dielectric_f0, albedo, metallic);
    let fresnel = fresnel_schlick(v_dot_h, f0);
    let distribution = distribution_ggx(n_dot_h, roughness);
    let geometry = geometry_schlick_ggx(n_dot_v, roughness) * geometry_schlick_ggx(n_dot_l, roughness);
    let numerator = distribution * geometry * fresnel;
    let denominator = max(4.0 * n_dot_v * max(n_dot_l, 0.0001), 0.0001);
    let specular = numerator / denominator;
    let diffuse_weight = (vec3<f32>(1.0) - fresnel) * (1.0 - metallic);
    let diffuse = diffuse_weight * albedo / 3.14159265;
    let radiance = scene.light_color_ambient.rgb * scene.light_direction_intensity.w;
    let direct = (diffuse + specular) * radiance * n_dot_l;
    let ambient = albedo * scene.light_color_ambient.w * ao;
    var shadow_visibility = 1.0;
    if scene.shadow_parameters.z > 0.5 {
        let light_clip = scene.light_view_projection * vec4<f32>(input.world_position, 1.0);
        let light_ndc = light_clip.xyz / max(light_clip.w, 0.0001);
        let shadow_uv = vec2<f32>(light_ndc.x * 0.5 + 0.5, 0.5 - light_ndc.y * 0.5);
        if all(shadow_uv >= vec2<f32>(0.0)) && all(shadow_uv <= vec2<f32>(1.0)) && light_ndc.z >= 0.0 && light_ndc.z <= 1.0 {
            let dimensions = vec2<f32>(textureDimensions(shadow_texture));
            let shadow_texel_size = vec2<f32>(1.0) / dimensions;
            var visibility_sum = 0.0;
            var sample_count = 0.0;
            for (var y = -3; y <= 3; y = y + 1) {
                for (var x = -3; x <= 3; x = x + 1) {
                    if abs(x) <= i32(scene.shadow_parameters.y) && abs(y) <= i32(scene.shadow_parameters.y) {
                        let offset = vec2<f32>(f32(x), f32(y)) * shadow_texel_size;
                        visibility_sum += textureSampleCompare(shadow_texture, shadow_sampler, shadow_uv + offset, light_ndc.z - scene.shadow_parameters.x);
                        sample_count += 1.0;
                    }
                }
            }
            shadow_visibility = visibility_sum / max(sample_count, 1.0);
        }
    }
    return vec4<f32>(ambient + direct * shadow_visibility, surface.a);
}
"#;

const SHADOW_SHADER: &str = r#"
struct ShadowUniforms { light_view_projection: mat4x4<f32>, };
@group(0) @binding(0) var<uniform> shadow: ShadowUniforms;
struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(4) model_0: vec4<f32>,
    @location(5) model_1: vec4<f32>,
    @location(6) model_2: vec4<f32>,
    @location(7) model_3: vec4<f32>,
};
@vertex
fn vs_main(input: VertexInput) -> @builtin(position) vec4<f32> {
    let model = mat4x4<f32>(input.model_0, input.model_1, input.model_2, input.model_3);
    return shadow.light_view_projection * model * vec4<f32>(input.position, 1.0);
}
"#;

const POST_PROCESS_SHADER: &str = r#"
struct PostProcessUniforms {
    exposure: f32,
    contrast: f32,
    tone_mapping: u32,
    padding: u32,
};
@group(0) @binding(0) var source_texture: texture_2d<f32>;
@group(0) @binding(1) var source_sampler: sampler;
@group(0) @binding(2) var<uniform> settings: PostProcessUniforms;
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    var positions = array<vec2<f32>, 3>(vec2<f32>(-1.0, -3.0), vec2<f32>(3.0, 1.0), vec2<f32>(-1.0, 1.0));
    var output: VertexOutput;
    let position = positions[index];
    output.position = vec4<f32>(position, 0.0, 1.0);
    output.uv = vec2<f32>(position.x * 0.5 + 0.5, 0.5 - position.y * 0.5);
    return output;
}
fn aces_fitted(color: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((color * (a * color + b)) / (color * (c * color + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}
@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let source = textureSample(source_texture, source_sampler, input.uv);
    var color = max(source.rgb * exp2(settings.exposure), vec3<f32>(0.0));
    color = (color - vec3<f32>(0.5)) * settings.contrast + vec3<f32>(0.5);
    if settings.tone_mapping == 1u {
        color = color / (vec3<f32>(1.0) + color);
    } else if settings.tone_mapping == 2u {
        color = aces_fitted(color);
    }
    return vec4<f32>(max(color, vec3<f32>(0.0)), source.a);
}
"#;

#[cfg(test)]
mod tests {
    use super::SceneUniforms;
    use bytemuck::{Pod, Zeroable};
    use std::mem::size_of;

    #[test]
    fn scene_uniform_layout_is_wgsl_aligned() {
        assert_eq!(size_of::<SceneUniforms>() % 16, 0);
        assert_eq!(size_of::<SceneUniforms>(), 224);
        fn assert_pod<T: Pod + Zeroable>() {}
        assert_pod::<SceneUniforms>();
    }
}
