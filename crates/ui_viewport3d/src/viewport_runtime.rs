//! Multi-viewport state and CPU frame profiling.
//!
//! Each viewport has independent dimensions and camera state. The host owns
//! one renderer/surface per viewport and chooses when to schedule frames.

use crate::{Camera, Extent2D};
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static NEXT_VIEWPORT_ID: AtomicU64 = AtomicU64::new(1);
const MAX_PROFILE_SAMPLES: usize = 240;

/// Stable key for one logical viewport in an editor workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ViewportId(u64);

impl ViewportId {
    pub const fn get(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewportRuntimeError {
    EmptyName,
    InvalidExtent,
    InvalidCamera,
    ViewportNotFound,
    IdentifierExhausted,
}

impl fmt::Display for ViewportRuntimeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyName => formatter.write_str("viewport name cannot be empty"),
            Self::InvalidExtent => formatter.write_str("viewport extent must be non-zero"),
            Self::InvalidCamera => formatter.write_str("viewport camera parameters are invalid"),
            Self::ViewportNotFound => formatter.write_str("viewport identifier was not found"),
            Self::IdentifierExhausted => formatter.write_str("viewport identifiers are exhausted"),
        }
    }
}
impl std::error::Error for ViewportRuntimeError {}

/// State owned by an individual viewport surface/editor panel.
#[derive(Clone, Debug)]
pub struct ViewportState {
    id: ViewportId,
    name: String,
    extent: Extent2D,
    camera: Camera,
    focused: bool,
    revision: u64,
    profiler: ViewportProfiler,
}

impl ViewportState {
    pub const fn id(&self) -> ViewportId {
        self.id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub const fn extent(&self) -> Extent2D {
        self.extent
    }
    pub const fn camera(&self) -> Camera {
        self.camera
    }
    pub const fn is_focused(&self) -> bool {
        self.focused
    }
    pub const fn revision(&self) -> u64 {
        self.revision
    }
    pub fn profiler(&self) -> &ViewportProfiler {
        &self.profiler
    }
}

/// Registry for independent viewport camera/size/focus state.
#[derive(Default)]
pub struct ViewportRegistry {
    viewports: BTreeMap<ViewportId, ViewportState>,
    active: Option<ViewportId>,
    revision: u64,
}

impl ViewportRegistry {
    pub fn new() -> Self {
        Self::default()
    }
    pub const fn revision(&self) -> u64 {
        self.revision
    }
    pub const fn active(&self) -> Option<ViewportId> {
        self.active
    }
    pub fn len(&self) -> usize {
        self.viewports.len()
    }
    pub fn is_empty(&self) -> bool {
        self.viewports.is_empty()
    }
    pub fn get(&self, id: ViewportId) -> Option<&ViewportState> {
        self.viewports.get(&id)
    }
    pub fn iter(&self) -> impl Iterator<Item = &ViewportState> {
        self.viewports.values()
    }

    pub fn create(
        &mut self,
        name: impl Into<String>,
        extent: Extent2D,
        camera: Camera,
    ) -> Result<ViewportId, ViewportRuntimeError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(ViewportRuntimeError::EmptyName);
        }
        if extent.width == 0 || extent.height == 0 {
            return Err(ViewportRuntimeError::InvalidExtent);
        }
        if camera.validate().is_err() {
            return Err(ViewportRuntimeError::InvalidCamera);
        }
        let id = NEXT_VIEWPORT_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .map(ViewportId)
            .map_err(|_| ViewportRuntimeError::IdentifierExhausted)?;
        let focused = self.active.is_none();
        let state = ViewportState {
            id,
            name,
            extent,
            camera,
            focused,
            revision: 0,
            profiler: ViewportProfiler::default(),
        };
        self.viewports.insert(id, state);
        if focused {
            self.active = Some(id);
        }
        self.revision = self.revision.saturating_add(1);
        Ok(id)
    }

    pub fn remove(&mut self, id: ViewportId) -> Result<ViewportState, ViewportRuntimeError> {
        let removed = self
            .viewports
            .remove(&id)
            .ok_or(ViewportRuntimeError::ViewportNotFound)?;
        if self.active == Some(id) {
            self.active = self.viewports.keys().next().copied();
            for state in self.viewports.values_mut() {
                let focused = Some(state.id) == self.active;
                if state.focused != focused {
                    state.focused = focused;
                    state.revision = state.revision.saturating_add(1);
                }
            }
        }
        self.revision = self.revision.saturating_add(1);
        Ok(removed)
    }

    pub fn activate(&mut self, id: ViewportId) -> Result<(), ViewportRuntimeError> {
        if !self.viewports.contains_key(&id) {
            return Err(ViewportRuntimeError::ViewportNotFound);
        }
        if self.active != Some(id) {
            self.active = Some(id);
            for state in self.viewports.values_mut() {
                let focused = state.id == id;
                if state.focused != focused {
                    state.focused = focused;
                    state.revision = state.revision.saturating_add(1);
                }
            }
            self.revision = self.revision.saturating_add(1);
        }
        Ok(())
    }

    pub fn resize(&mut self, id: ViewportId, extent: Extent2D) -> Result<(), ViewportRuntimeError> {
        if extent.width == 0 || extent.height == 0 {
            return Err(ViewportRuntimeError::InvalidExtent);
        }
        let state = self
            .viewports
            .get_mut(&id)
            .ok_or(ViewportRuntimeError::ViewportNotFound)?;
        if state.extent != extent {
            state.extent = extent;
            state.revision = state.revision.saturating_add(1);
            self.revision = self.revision.saturating_add(1);
        }
        Ok(())
    }

    pub fn rename(
        &mut self,
        id: ViewportId,
        name: impl Into<String>,
    ) -> Result<(), ViewportRuntimeError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(ViewportRuntimeError::EmptyName);
        }
        let state = self
            .viewports
            .get_mut(&id)
            .ok_or(ViewportRuntimeError::ViewportNotFound)?;
        if state.name != name {
            state.name = name;
            state.revision = state.revision.saturating_add(1);
            self.revision = self.revision.saturating_add(1);
        }
        Ok(())
    }

    /// Record timing and draw statistics in the selected viewport's own
    /// bounded history. Profiles remain independent when multiple viewports
    /// are active in one workspace.
    pub fn record_frame(
        &mut self,
        id: ViewportId,
        metrics: FrameMetrics,
    ) -> Result<(), ViewportRuntimeError> {
        let state = self
            .viewports
            .get_mut(&id)
            .ok_or(ViewportRuntimeError::ViewportNotFound)?;
        state.profiler.record(metrics);
        Ok(())
    }

    #[cfg(feature = "wgpu-backend")]
    pub fn record_render(
        &mut self,
        id: ViewportId,
        elapsed: Duration,
        stats: crate::gpu_scene_renderer::GpuSceneRenderStats,
    ) -> Result<(), ViewportRuntimeError> {
        let state = self
            .viewports
            .get_mut(&id)
            .ok_or(ViewportRuntimeError::ViewportNotFound)?;
        stats.record_into(&mut state.profiler, elapsed);
        Ok(())
    }

    pub fn set_camera(
        &mut self,
        id: ViewportId,
        camera: Camera,
    ) -> Result<(), ViewportRuntimeError> {
        if camera.validate().is_err() {
            return Err(ViewportRuntimeError::InvalidCamera);
        }
        let state = self
            .viewports
            .get_mut(&id)
            .ok_or(ViewportRuntimeError::ViewportNotFound)?;
        if state.camera != camera {
            state.camera = camera;
            state.revision = state.revision.saturating_add(1);
            self.revision = self.revision.saturating_add(1);
        }
        Ok(())
    }
}

/// Measurements associated with one submitted viewport frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameMetrics {
    pub elapsed: Duration,
    pub draw_calls: u32,
    pub triangles: u64,
    pub opaque_draw_calls: u32,
    pub transparent_draw_calls: u32,
    pub cached_meshes: usize,
    pub cached_textures: usize,
}
/// CPU-side summary for one submitted viewport frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameSample {
    pub cpu_frame_time_micros: u64,
    pub draw_calls: u32,
    pub triangles: u64,
    pub opaque_draw_calls: u32,
    pub transparent_draw_calls: u32,
    pub cached_meshes: u64,
    pub cached_textures: u64,
}

/// Rolling frame profiler. GPU duration is intentionally not inferred from
/// CPU submission time; hardware timestamp queries can be added separately.
#[derive(Clone, Debug)]
pub struct ViewportProfiler {
    samples: VecDeque<FrameSample>,
    capacity: usize,
    total_frames: u64,
}

impl Default for ViewportProfiler {
    fn default() -> Self {
        Self {
            samples: VecDeque::with_capacity(MAX_PROFILE_SAMPLES),
            capacity: MAX_PROFILE_SAMPLES,
            total_frames: 0,
        }
    }
}

impl ViewportProfiler {
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.clamp(1, MAX_PROFILE_SAMPLES);
        Self {
            samples: VecDeque::with_capacity(capacity),
            capacity,
            total_frames: 0,
        }
    }

    pub fn record(&mut self, metrics: FrameMetrics) {
        let sample = FrameSample {
            cpu_frame_time_micros: u64::try_from(metrics.elapsed.as_micros()).unwrap_or(u64::MAX),
            draw_calls: metrics.draw_calls,
            triangles: metrics.triangles,
            opaque_draw_calls: metrics.opaque_draw_calls,
            transparent_draw_calls: metrics.transparent_draw_calls,
            cached_meshes: u64::try_from(metrics.cached_meshes).unwrap_or(u64::MAX),
            cached_textures: u64::try_from(metrics.cached_textures).unwrap_or(u64::MAX),
        };
        if self.samples.len() == self.capacity {
            self.samples.pop_front();
        }
        self.samples.push_back(sample);
        self.total_frames = self.total_frames.saturating_add(1);
    }

    pub fn samples(&self) -> impl Iterator<Item = &FrameSample> {
        self.samples.iter()
    }
    pub const fn total_frames(&self) -> u64 {
        self.total_frames
    }
    pub fn sample_count(&self) -> usize {
        self.samples.len()
    }
    pub fn average_cpu_frame_time_micros(&self) -> u64 {
        if self.samples.is_empty() {
            return 0;
        }
        let total = self.samples.iter().fold(0_u128, |sum, sample| {
            sum + u128::from(sample.cpu_frame_time_micros)
        });
        u64::try_from(total / self.samples.len() as u128).unwrap_or(u64::MAX)
    }
    pub fn max_cpu_frame_time_micros(&self) -> u64 {
        self.samples
            .iter()
            .map(|sample| sample.cpu_frame_time_micros)
            .max()
            .unwrap_or(0)
    }
    pub fn latest(&self) -> Option<FrameSample> {
        self.samples.back().copied()
    }
    /// Clear retained rolling samples while preserving the lifetime frame count.
    pub fn clear(&mut self) {
        self.samples.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::{ViewportProfiler, ViewportRegistry, ViewportRuntimeError};
    use crate::FrameMetrics;
    use crate::{Camera, Extent2D};
    use std::time::Duration;

    #[test]
    fn viewport_registry_keeps_camera_and_extent_per_viewport() {
        let mut registry = ViewportRegistry::new();
        let first = registry
            .create("Perspective", Extent2D::new(800, 600), Camera::default())
            .expect("first");
        let second = registry
            .create("Top", Extent2D::new(400, 400), Camera::default())
            .expect("second");
        registry
            .resize(second, Extent2D::new(512, 512))
            .expect("resize");
        registry.activate(second).expect("activate");
        assert_eq!(registry.active(), Some(second));
        assert_eq!(
            registry.get(first).expect("first state").extent(),
            Extent2D::new(800, 600)
        );
        assert!(registry.get(second).expect("second state").is_focused());
        registry.remove(second).expect("remove");
        assert_eq!(registry.active(), Some(first));
    }

    #[test]
    fn viewport_registry_rejects_invalid_extent() {
        let mut registry = ViewportRegistry::new();
        assert_eq!(
            registry
                .create("Bad", Extent2D::new(0, 10), Camera::default())
                .err(),
            Some(ViewportRuntimeError::InvalidExtent)
        );
    }

    #[test]
    fn viewport_cameras_are_independent_and_camera_changes_are_revisioned() {
        let mut registry = ViewportRegistry::new();
        let perspective = registry
            .create("Perspective", Extent2D::new(800, 600), Camera::default())
            .expect("perspective");
        let orthographic = registry
            .create("Top", Extent2D::new(400, 400), Camera::default())
            .expect("top");
        let next_camera = Camera::orthographic(
            crate::Vec3::new(0.0, 8.0, 0.0),
            crate::Vec3::ZERO,
            crate::Vec3::Z,
            12.0,
            0.1,
            100.0,
        )
        .expect("orthographic camera");
        let revision = registry.revision();
        registry
            .set_camera(orthographic, next_camera)
            .expect("set top camera");
        assert!(registry.revision() > revision);
        assert_eq!(
            registry.get(orthographic).expect("top").camera(),
            next_camera
        );
        assert_ne!(
            registry.get(perspective).expect("perspective").camera(),
            next_camera
        );
    }

    #[test]
    fn viewport_profiles_are_isolated_and_names_are_revisioned() {
        let mut registry = ViewportRegistry::new();
        let first = registry
            .create("Perspective", Extent2D::new(800, 600), Camera::default())
            .expect("first");
        let second = registry
            .create("Top", Extent2D::new(400, 400), Camera::default())
            .expect("second");
        let initial_revision = registry.revision();
        registry.rename(second, "Top Orthographic").expect("rename");
        assert!(registry.revision() > initial_revision);
        registry
            .record_frame(
                first,
                FrameMetrics {
                    elapsed: Duration::from_millis(5),
                    draw_calls: 2,
                    triangles: 12,
                    opaque_draw_calls: 2,
                    transparent_draw_calls: 0,
                    cached_meshes: 1,
                    cached_textures: 0,
                },
            )
            .expect("first frame");
        registry
            .record_frame(
                second,
                FrameMetrics {
                    elapsed: Duration::from_millis(9),
                    draw_calls: 4,
                    triangles: 24,
                    opaque_draw_calls: 3,
                    transparent_draw_calls: 1,
                    cached_meshes: 2,
                    cached_textures: 1,
                },
            )
            .expect("second frame");
        assert_eq!(
            registry
                .get(first)
                .expect("first")
                .profiler()
                .latest()
                .expect("first sample")
                .draw_calls,
            2
        );
        assert_eq!(
            registry
                .get(second)
                .expect("second")
                .profiler()
                .latest()
                .expect("second sample")
                .draw_calls,
            4
        );
    }

    #[cfg(feature = "wgpu-backend")]
    #[test]
    fn registry_can_record_gpu_scene_render_stats() {
        let mut registry = ViewportRegistry::new();
        let id = registry
            .create("Perspective", Extent2D::new(640, 480), Camera::default())
            .expect("viewport");
        let stats = crate::gpu_scene_renderer::GpuSceneRenderStats {
            draw_calls: 3,
            triangles: 18,
            opaque_draw_calls: 2,
            transparent_draw_calls: 1,
            cached_meshes: 2,
            cached_textures: 1,
            debug_line_vertices: 24,
            culled_objects: 0,
            visible_objects: 3,
            instanced_batches: 0,
        };
        registry
            .record_render(id, Duration::from_millis(3), stats)
            .expect("record render");
        let sample = registry
            .get(id)
            .expect("viewport")
            .profiler()
            .latest()
            .expect("sample");
        assert_eq!(sample.draw_calls, 3);
        assert_eq!(sample.triangles, 18);
        assert_eq!(sample.transparent_draw_calls, 1);
    }

    #[test]
    fn profiler_keeps_a_bounded_rolling_window() {
        let mut profiler = ViewportProfiler::new(2);
        profiler.record(FrameMetrics {
            elapsed: Duration::from_micros(100),
            draw_calls: 2,
            triangles: 10,
            opaque_draw_calls: 1,
            transparent_draw_calls: 1,
            cached_meshes: 1,
            cached_textures: 1,
        });
        profiler.record(FrameMetrics {
            elapsed: Duration::from_micros(200),
            draw_calls: 3,
            triangles: 20,
            opaque_draw_calls: 2,
            transparent_draw_calls: 1,
            cached_meshes: 2,
            cached_textures: 1,
        });
        profiler.record(FrameMetrics {
            elapsed: Duration::from_micros(300),
            draw_calls: 4,
            triangles: 30,
            opaque_draw_calls: 3,
            transparent_draw_calls: 1,
            cached_meshes: 3,
            cached_textures: 2,
        });
        assert_eq!(profiler.total_frames(), 3);
        assert_eq!(profiler.sample_count(), 2);
        assert_eq!(profiler.average_cpu_frame_time_micros(), 250);
        assert_eq!(profiler.max_cpu_frame_time_micros(), 300);
    }
}
