//! Renderer-independent viewport interaction, picking, transform gizmos, and
//! scene edit history. This module contains no GPUI or WGPU types.

use crate::scene::{Camera, CameraProjection, Scene, SceneError, SceneNodeId, Transform, Vec3};
use std::fmt;
use std::sync::{Arc, Mutex};

const RAY_EPSILON: f32 = 1.0e-6;
const CLICK_MOVEMENT_THRESHOLD: f32 = 4.0;

/// A normalized world-space ray used for CPU picking and gizmo hit tests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ray {
    pub origin: Vec3,
    pub direction: Vec3,
}

impl Ray {
    pub fn new(origin: Vec3, direction: Vec3) -> Result<Self, InteractionError> {
        if !origin.is_finite() {
            return Err(InteractionError::InvalidRay);
        }
        let direction = direction.normalized().ok_or(InteractionError::InvalidRay)?;
        Ok(Self { origin, direction })
    }

    pub fn at(self, distance: f32) -> Vec3 {
        self.origin + self.direction * distance
    }
}

/// Nearest triangle hit found by [`Scene::raycast`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScenePick {
    pub node_id: SceneNodeId,
    pub triangle_index: u32,
    pub distance: f32,
    pub world_position: Vec3,
    /// Barycentric coordinates in vertex order (A, B, C).
    pub barycentric: [f32; 3],
}

/// Errors from viewport interaction math and state management.
#[derive(Clone, Debug, PartialEq)]
pub enum InteractionError {
    Scene(SceneError),
    InvalidRay,
    InvalidViewport,
    InvalidPointerPosition,
    InvalidSensitivity,
    InvalidGizmoDelta,
    StatePoisoned,
}

impl fmt::Display for InteractionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Scene(error) => write!(formatter, "scene interaction failed: {error}"),
            Self::InvalidRay => formatter.write_str("ray origin or direction is invalid"),
            Self::InvalidViewport => {
                formatter.write_str("viewport dimensions must be finite and positive")
            }
            Self::InvalidPointerPosition => {
                formatter.write_str("pointer coordinates must be finite")
            }
            Self::InvalidSensitivity => {
                formatter.write_str("interaction sensitivity must be finite and positive")
            }
            Self::InvalidGizmoDelta => formatter.write_str("gizmo drag delta must be finite"),
            Self::StatePoisoned => {
                formatter.write_str("viewport interaction state lock was poisoned")
            }
        }
    }
}

impl std::error::Error for InteractionError {}

impl From<SceneError> for InteractionError {
    fn from(error: SceneError) -> Self {
        Self::Scene(error)
    }
}

impl Camera {
    /// Construct a world-space ray from viewport-local pixel coordinates.
    /// The origin is the camera position for perspective cameras and the
    /// corresponding point on the camera plane for orthographic cameras.
    pub fn ray_from_viewport(
        self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> Result<Ray, InteractionError> {
        if !x.is_finite()
            || !y.is_finite()
            || !width.is_finite()
            || !height.is_finite()
            || width <= 0.0
            || height <= 0.0
        {
            return Err(InteractionError::InvalidViewport);
        }
        self.validate()?;
        let forward = (self.target - self.position)
            .normalized()
            .ok_or(InteractionError::InvalidRay)?;
        let right = forward
            .cross(self.up)
            .normalized()
            .ok_or(InteractionError::InvalidRay)?;
        let up = right.cross(forward);
        let aspect = width / height;
        let ndc_x = (2.0 * x / width) - 1.0;
        let ndc_y = 1.0 - (2.0 * y / height);

        match self.projection {
            CameraProjection::Perspective {
                vertical_fov_radians,
                ..
            } => {
                let half_height = (vertical_fov_radians * 0.5).tan();
                let direction =
                    forward + right * (ndc_x * aspect * half_height) + up * (ndc_y * half_height);
                Ray::new(self.position, direction)
            }
            CameraProjection::Orthographic { vertical_size, .. } => {
                let half_height = vertical_size * 0.5;
                let half_width = half_height * aspect;
                let origin =
                    self.position + right * (ndc_x * half_width) + up * (ndc_y * half_height);
                Ray::new(origin, forward)
            }
        }
    }
}

impl Scene {
    /// Return the nearest visible mesh-triangle hit for a world-space ray.
    /// Meshes are tested after their full hierarchical world transform, so
    /// nested and non-uniformly scaled objects can be picked accurately.
    pub fn raycast(&self, ray: Ray) -> Result<Option<ScenePick>, SceneError> {
        let mut closest: Option<ScenePick> = None;
        for item in self.render_items()? {
            let vertices = item.mesh.vertices();
            for (triangle_index, triangle) in item.mesh.indices().chunks_exact(3).enumerate() {
                let a = item.world_transform.transform_point(Vec3::new(
                    vertices[triangle[0] as usize].position[0],
                    vertices[triangle[0] as usize].position[1],
                    vertices[triangle[0] as usize].position[2],
                ));
                let b = item.world_transform.transform_point(Vec3::new(
                    vertices[triangle[1] as usize].position[0],
                    vertices[triangle[1] as usize].position[1],
                    vertices[triangle[1] as usize].position[2],
                ));
                let c = item.world_transform.transform_point(Vec3::new(
                    vertices[triangle[2] as usize].position[0],
                    vertices[triangle[2] as usize].position[1],
                    vertices[triangle[2] as usize].position[2],
                ));
                let Some((distance, barycentric)) = intersect_triangle(ray, a, b, c) else {
                    continue;
                };
                if closest.is_none_or(|current| distance < current.distance) {
                    closest = Some(ScenePick {
                        node_id: item.node_id,
                        triangle_index: triangle_index as u32,
                        distance,
                        world_position: ray.at(distance),
                        barycentric,
                    });
                }
            }
        }
        Ok(closest)
    }

    /// Build a ray from viewport-local pixel coordinates and return its
    /// nearest scene hit, if any.
    pub fn pick_viewport(
        &self,
        camera: Camera,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> Result<Option<ScenePick>, InteractionError> {
        let ray = camera.ray_from_viewport(x, y, width, height)?;
        Ok(self.raycast(ray)?)
    }

    /// Flatten the complete hierarchy for tree/list UI synchronization.
    /// `visible` is effective visibility, including all ancestors.
    pub fn hierarchy_entries(&self) -> Vec<SceneHierarchyEntry> {
        let mut entries = Vec::new();
        for root in self.roots() {
            collect_hierarchy(root, None, 0, true, &mut entries);
        }
        entries
    }
}

fn intersect_triangle(ray: Ray, a: Vec3, b: Vec3, c: Vec3) -> Option<(f32, [f32; 3])> {
    let edge_1 = b - a;
    let edge_2 = c - a;
    let p = ray.direction.cross(edge_2);
    let determinant = edge_1.dot(p);
    if determinant.abs() <= RAY_EPSILON {
        return None;
    }
    let inverse_determinant = determinant.recip();
    let offset = ray.origin - a;
    let u = offset.dot(p) * inverse_determinant;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = offset.cross(edge_1);
    let v = ray.direction.dot(q) * inverse_determinant;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let distance = edge_2.dot(q) * inverse_determinant;
    if !distance.is_finite() || distance <= RAY_EPSILON {
        return None;
    }
    Some((distance, [1.0 - u - v, u, v]))
}

fn collect_hierarchy(
    node: &crate::scene::SceneNode,
    parent_id: Option<SceneNodeId>,
    depth: usize,
    parent_visible: bool,
    output: &mut Vec<SceneHierarchyEntry>,
) {
    let visible = parent_visible && node.is_visible();
    output.push(SceneHierarchyEntry {
        id: node.id(),
        parent_id,
        depth,
        name: node.name().to_owned(),
        visible,
        has_mesh: node.mesh().is_some(),
        child_count: node.children().len(),
    });
    for child in node.children() {
        collect_hierarchy(child, Some(node.id()), depth + 1, visible, output);
    }
}

/// Stable row data for synchronizing a scene graph with an editor hierarchy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneHierarchyEntry {
    pub id: SceneNodeId,
    pub parent_id: Option<SceneNodeId>,
    pub depth: usize,
    pub name: String,
    pub visible: bool,
    pub has_mesh: bool,
    pub child_count: usize,
}

/// Shared selection state that can be read by viewport and hierarchy widgets.
#[derive(Clone, Default)]
pub struct SceneSelection {
    selected: Arc<Mutex<Option<SceneNodeId>>>,
}

impl SceneSelection {
    pub fn selected(&self) -> Result<Option<SceneNodeId>, InteractionError> {
        self.selected
            .lock()
            .map(|selected| *selected)
            .map_err(|_| InteractionError::StatePoisoned)
    }

    /// Select a node only when it is still present in the supplied scene.
    pub fn select(
        &self,
        scene: &Scene,
        node: Option<SceneNodeId>,
    ) -> Result<bool, InteractionError> {
        if node.is_some_and(|id| scene.node(id).is_none()) {
            return Ok(false);
        }
        let mut selected = self
            .selected
            .lock()
            .map_err(|_| InteractionError::StatePoisoned)?;
        let changed = *selected != node;
        *selected = node;
        Ok(changed)
    }

    /// Select a node from the hierarchy snapshot used to build an editor
    /// tree. This validates against the supplied snapshot without requiring
    /// the widget to own or borrow the mutable Scene.
    pub fn select_from_hierarchy(
        &self,
        entries: &[SceneHierarchyEntry],
        node: Option<SceneNodeId>,
    ) -> Result<bool, InteractionError> {
        if node.is_some_and(|id| !entries.iter().any(|entry| entry.id == id)) {
            return Ok(false);
        }
        let mut selected = self
            .selected
            .lock()
            .map_err(|_| InteractionError::StatePoisoned)?;
        let changed = *selected != node;
        *selected = node;
        Ok(changed)
    }

    /// Clear a stale selection after scene deletion or replacement.
    pub fn reconcile(&self, scene: &Scene) -> Result<bool, InteractionError> {
        let mut selected = self
            .selected
            .lock()
            .map_err(|_| InteractionError::StatePoisoned)?;
        if selected.is_some_and(|id| scene.node(id).is_none()) {
            *selected = None;
            return Ok(true);
        }
        Ok(false)
    }
}

/// Camera navigation controller used by the viewport input bridge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrbitController {
    camera: Camera,
    min_distance: f32,
    max_distance: f32,
    orbit_sensitivity: f32,
    zoom_sensitivity: f32,
    pan_sensitivity: f32,
}

impl OrbitController {
    pub fn new(camera: Camera) -> Result<Self, InteractionError> {
        camera.validate()?;
        Ok(Self {
            camera,
            min_distance: 0.05,
            max_distance: 100_000.0,
            orbit_sensitivity: 0.008,
            zoom_sensitivity: 0.12,
            pan_sensitivity: 1.0,
        })
    }

    pub const fn camera(self) -> Camera {
        self.camera
    }

    pub fn set_camera(&mut self, camera: Camera) -> Result<(), InteractionError> {
        camera.validate()?;
        self.camera = camera;
        Ok(())
    }

    pub fn set_distance_limits(
        &mut self,
        minimum: f32,
        maximum: f32,
    ) -> Result<(), InteractionError> {
        if !minimum.is_finite() || !maximum.is_finite() || minimum <= 0.0 || maximum <= minimum {
            return Err(InteractionError::InvalidSensitivity);
        }
        self.min_distance = minimum;
        self.max_distance = maximum;
        Ok(())
    }

    pub fn set_sensitivities(
        &mut self,
        orbit: f32,
        zoom: f32,
        pan: f32,
    ) -> Result<(), InteractionError> {
        if [orbit, zoom, pan]
            .iter()
            .any(|value| !value.is_finite() || *value <= 0.0)
        {
            return Err(InteractionError::InvalidSensitivity);
        }
        self.orbit_sensitivity = orbit;
        self.zoom_sensitivity = zoom;
        self.pan_sensitivity = pan;
        Ok(())
    }

    /// Orbit around the camera target. Pitch is clamped before the camera can
    /// flip over the poles, keeping the world-up convention predictable.
    pub fn orbit(&mut self, delta_x: f32, delta_y: f32) -> Result<(), InteractionError> {
        if !delta_x.is_finite() || !delta_y.is_finite() {
            return Err(InteractionError::InvalidPointerPosition);
        }
        let offset = self.camera.position - self.camera.target;
        let distance = offset.length().clamp(self.min_distance, self.max_distance);
        let mut yaw = offset.x.atan2(offset.z);
        let mut pitch = (offset.y / distance).clamp(-1.0, 1.0).asin();
        yaw -= delta_x * self.orbit_sensitivity;
        pitch = (pitch + delta_y * self.orbit_sensitivity).clamp(-1.553_343, 1.553_343);
        let horizontal = pitch.cos() * distance;
        self.camera.position = self.camera.target
            + Vec3::new(
                yaw.sin() * horizontal,
                pitch.sin() * distance,
                yaw.cos() * horizontal,
            );
        self.camera.up = Vec3::Y;
        self.camera.validate()?;
        Ok(())
    }

    /// Pan camera position and target in the camera plane. `viewport_height`
    /// is in logical pixels so scaling is consistent across window sizes.
    pub fn pan(
        &mut self,
        delta_x: f32,
        delta_y: f32,
        viewport_height: f32,
    ) -> Result<(), InteractionError> {
        if !delta_x.is_finite()
            || !delta_y.is_finite()
            || !viewport_height.is_finite()
            || viewport_height <= 0.0
        {
            return Err(InteractionError::InvalidViewport);
        }
        let forward = (self.camera.target - self.camera.position)
            .normalized()
            .ok_or(InteractionError::InvalidRay)?;
        let right = forward
            .cross(self.camera.up)
            .normalized()
            .ok_or(InteractionError::InvalidRay)?;
        let up = right.cross(forward);
        let world_per_pixel = match self.camera.projection {
            CameraProjection::Perspective {
                vertical_fov_radians,
                ..
            } => {
                let distance = (self.camera.target - self.camera.position).length();
                2.0 * distance * (vertical_fov_radians * 0.5).tan() / viewport_height
            }
            CameraProjection::Orthographic { vertical_size, .. } => vertical_size / viewport_height,
        } * self.pan_sensitivity;
        let translation = right * (-delta_x * world_per_pixel) + up * (delta_y * world_per_pixel);
        self.camera.position = self.camera.position + translation;
        self.camera.target = self.camera.target + translation;
        self.camera.validate()?;
        Ok(())
    }

    /// Positive wheel delta zooms in; negative delta zooms out.
    pub fn zoom(&mut self, delta: f32) -> Result<(), InteractionError> {
        if !delta.is_finite() {
            return Err(InteractionError::InvalidPointerPosition);
        }
        let factor = (-delta * self.zoom_sensitivity).exp();
        match self.camera.projection {
            CameraProjection::Perspective { .. } => {
                let offset = self.camera.position - self.camera.target;
                let distance =
                    (offset.length() * factor).clamp(self.min_distance, self.max_distance);
                let direction = offset.normalized().ok_or(InteractionError::InvalidRay)?;
                self.camera.position = self.camera.target + direction * distance;
            }
            CameraProjection::Orthographic {
                vertical_size,
                near,
                far,
            } => {
                let vertical_size = (vertical_size * factor).clamp(0.001, 1_000_000.0);
                self.camera.projection = CameraProjection::Orthographic {
                    vertical_size,
                    near,
                    far,
                };
            }
        }
        self.camera.validate()?;
        Ok(())
    }
}

impl Default for OrbitController {
    fn default() -> Self {
        Self::new(Camera::default()).expect("the default camera is valid")
    }
}

/// Logical pointer position. Viewport picking APIs expect viewport-local pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewportPointerPosition {
    pub x: f32,
    pub y: f32,
}

impl ViewportPointerPosition {
    pub fn validate(self) -> Result<Self, InteractionError> {
        if self.x.is_finite() && self.y.is_finite() {
            Ok(self)
        } else {
            Err(InteractionError::InvalidPointerPosition)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewportPointerButton {
    Left,
    Middle,
    Right,
}

/// Shared state passed to the GPUI host. Pointer coordinates used for camera
/// deltas are window coordinates; pick requests returned by `pointer_up` are
/// the same coordinate space and must be converted to viewport-local pixels.
#[derive(Clone)]
pub struct ViewportInteractionHandle {
    inner: Arc<Mutex<ViewportInteractionState>>,
}

struct ViewportInteractionState {
    orbit: OrbitController,
    active_button: Option<ViewportPointerButton>,
    last_position: Option<ViewportPointerPosition>,
    left_down: Option<ViewportPointerPosition>,
    left_moved: bool,
}

impl fmt::Debug for ViewportInteractionHandle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ViewportInteractionHandle")
            .finish_non_exhaustive()
    }
}

impl ViewportInteractionHandle {
    pub fn new(camera: Camera) -> Result<Self, InteractionError> {
        Ok(Self {
            inner: Arc::new(Mutex::new(ViewportInteractionState {
                orbit: OrbitController::new(camera)?,
                active_button: None,
                last_position: None,
                left_down: None,
                left_moved: false,
            })),
        })
    }

    pub fn camera(&self) -> Result<Camera, InteractionError> {
        self.inner
            .lock()
            .map(|state| state.orbit.camera())
            .map_err(|_| InteractionError::StatePoisoned)
    }

    pub fn set_camera(&self, camera: Camera) -> Result<(), InteractionError> {
        self.inner
            .lock()
            .map_err(|_| InteractionError::StatePoisoned)?
            .orbit
            .set_camera(camera)
    }

    pub fn reset_camera(&self) -> Result<(), InteractionError> {
        self.set_camera(Camera::default())
    }

    pub fn pointer_down(
        &self,
        button: ViewportPointerButton,
        position: ViewportPointerPosition,
    ) -> Result<(), InteractionError> {
        position.validate()?;
        let mut state = self
            .inner
            .lock()
            .map_err(|_| InteractionError::StatePoisoned)?;
        match button {
            ViewportPointerButton::Left => {
                state.left_down = Some(position);
                state.left_moved = false;
            }
            ViewportPointerButton::Middle | ViewportPointerButton::Right => {
                state.active_button = Some(button);
                state.last_position = Some(position);
            }
        }
        Ok(())
    }

    /// Feed pointer movement to the active middle/right drag. Middle drag
    /// orbits; right drag pans. Returns true when the camera changed.
    pub fn pointer_move(
        &self,
        position: ViewportPointerPosition,
        viewport_height: f32,
    ) -> Result<bool, InteractionError> {
        position.validate()?;
        let mut state = self
            .inner
            .lock()
            .map_err(|_| InteractionError::StatePoisoned)?;
        if let Some(start) = state.left_down
            && ((position.x - start.x).powi(2) + (position.y - start.y).powi(2)).sqrt()
                > CLICK_MOVEMENT_THRESHOLD
        {
            state.left_moved = true;
        }
        let Some(button) = state.active_button else {
            return Ok(false);
        };
        let Some(previous) = state.last_position.replace(position) else {
            return Ok(false);
        };
        let delta_x = position.x - previous.x;
        let delta_y = position.y - previous.y;
        match button {
            ViewportPointerButton::Middle => state.orbit.orbit(delta_x, delta_y)?,
            ViewportPointerButton::Right => state.orbit.pan(delta_x, delta_y, viewport_height)?,
            ViewportPointerButton::Left => return Ok(false),
        }
        Ok(delta_x != 0.0 || delta_y != 0.0)
    }

    /// End a pointer gesture. A short left-button gesture returns its release
    /// position as a pick request; convert it to viewport-local pixels before
    /// calling `Scene::pick_viewport`.
    pub fn pointer_up(
        &self,
        button: ViewportPointerButton,
        position: ViewportPointerPosition,
    ) -> Result<Option<ViewportPointerPosition>, InteractionError> {
        position.validate()?;
        let mut state = self
            .inner
            .lock()
            .map_err(|_| InteractionError::StatePoisoned)?;
        match button {
            ViewportPointerButton::Left => {
                let start = state.left_down.take();
                let moved = std::mem::replace(&mut state.left_moved, false);
                Ok((!moved && start.is_some()).then_some(position))
            }
            ViewportPointerButton::Middle | ViewportPointerButton::Right => {
                if state.active_button == Some(button) {
                    state.active_button = None;
                    state.last_position = None;
                }
                Ok(None)
            }
        }
    }

    /// Cancel a gesture that ended outside the viewport. Unlike `pointer_up`,
    /// cancellation never returns a click/pick request.
    pub fn pointer_cancel(&self, button: ViewportPointerButton) -> Result<(), InteractionError> {
        let mut state = self
            .inner
            .lock()
            .map_err(|_| InteractionError::StatePoisoned)?;
        match button {
            ViewportPointerButton::Left => {
                state.left_down = None;
                state.left_moved = false;
            }
            ViewportPointerButton::Middle | ViewportPointerButton::Right => {
                if state.active_button == Some(button) {
                    state.active_button = None;
                    state.last_position = None;
                }
            }
        }
        Ok(())
    }

    pub fn scroll(&self, delta_y: f32) -> Result<(), InteractionError> {
        self.inner
            .lock()
            .map_err(|_| InteractionError::StatePoisoned)?
            .orbit
            .zoom(delta_y)
    }
}

impl Default for ViewportInteractionHandle {
    fn default() -> Self {
        Self::new(Camera::default()).expect("the default camera is valid")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GizmoMode {
    Translate,
    Rotate,
    Scale,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GizmoAxis {
    X,
    Y,
    Z,
}

impl GizmoAxis {
    pub const fn direction(self) -> Vec3 {
        match self {
            Self::X => Vec3::X,
            Self::Y => Vec3::Y,
            Self::Z => Vec3::Z,
        }
    }
}

/// Editor transform gizmo. Axis dragging operates in the selected node's
/// local transform space; the visual overlay can be rendered by the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransformGizmo {
    mode: GizmoMode,
}

/// Result of testing a pointer ray against a finite gizmo axis segment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GizmoAxisHit {
    pub axis: GizmoAxis,
    pub ray_distance: f32,
    pub axis_fraction: f32,
    pub separation: f32,
}

impl TransformGizmo {
    pub const fn new(mode: GizmoMode) -> Self {
        Self { mode }
    }

    pub const fn mode(self) -> GizmoMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: GizmoMode) {
        self.mode = mode;
    }

    /// Pick one of the three local-space axis segments. `axis_length` and
    /// `pick_radius` are expressed in world units; the caller should scale
    /// them with camera distance for a stable on-screen hit target.
    pub fn hit_test_axis(
        self,
        ray: Ray,
        origin: Vec3,
        axis_length: f32,
        pick_radius: f32,
    ) -> Option<GizmoAxisHit> {
        if !origin.is_finite()
            || !axis_length.is_finite()
            || !pick_radius.is_finite()
            || axis_length <= 0.0
            || pick_radius <= 0.0
        {
            return None;
        }
        [GizmoAxis::X, GizmoAxis::Y, GizmoAxis::Z]
            .into_iter()
            .filter_map(|axis| {
                let end = origin + axis.direction() * axis_length;
                let (ray_distance, axis_fraction, separation) =
                    closest_ray_segment(ray, origin, end)?;
                (separation <= pick_radius).then_some(GizmoAxisHit {
                    axis,
                    ray_distance,
                    axis_fraction,
                    separation,
                })
            })
            .min_by(|left, right| {
                left.separation
                    .total_cmp(&right.separation)
                    .then_with(|| left.ray_distance.total_cmp(&right.ray_distance))
            })
    }

    pub fn begin_drag(
        self,
        scene: &Scene,
        node_id: SceneNodeId,
        axis: GizmoAxis,
    ) -> Result<GizmoDragSession, SceneError> {
        let node = scene.node(node_id).ok_or(SceneError::NodeNotFound)?;
        Ok(GizmoDragSession {
            node_id,
            axis,
            mode: self.mode,
            before: node.transform(),
            last_amount: 0.0,
        })
    }
}

fn closest_ray_segment(ray: Ray, start: Vec3, end: Vec3) -> Option<(f32, f32, f32)> {
    let segment = end - start;
    let offset = ray.origin - start;
    let a = ray.direction.dot(ray.direction);
    let b = ray.direction.dot(segment);
    let c = segment.dot(segment);
    let d = ray.direction.dot(offset);
    let e = segment.dot(offset);
    if c <= RAY_EPSILON {
        return None;
    }
    let denominator = a * c - b * b;
    let (mut ray_distance, mut axis_fraction) = if denominator.abs() <= RAY_EPSILON {
        (0.0, (e / c).clamp(0.0, 1.0))
    } else {
        (
            ((b * e - c * d) / denominator).max(0.0),
            ((a * e - b * d) / denominator).clamp(0.0, 1.0),
        )
    };
    if denominator.abs() > RAY_EPSILON {
        ray_distance = (b * axis_fraction - d).max(0.0) / a;
        axis_fraction = ((b * ray_distance + e) / c).clamp(0.0, 1.0);
        ray_distance = (b * axis_fraction - d).max(0.0) / a;
    }
    let on_ray = ray.at(ray_distance);
    let on_segment = start + segment * axis_fraction;
    let separation = (on_ray - on_segment).length();
    (separation.is_finite()).then_some((ray_distance, axis_fraction, separation))
}

/// One continuous axis drag. Intermediate updates change the scene live, but
/// `finish` records a single undoable command for the complete gesture.
#[derive(Clone, Debug)]
pub struct GizmoDragSession {
    node_id: SceneNodeId,
    axis: GizmoAxis,
    mode: GizmoMode,
    before: Transform,
    last_amount: f32,
}

impl GizmoDragSession {
    pub const fn node_id(&self) -> SceneNodeId {
        self.node_id
    }

    pub fn update(
        &mut self,
        scene: &mut Scene,
        amount: f32,
    ) -> Result<Transform, InteractionError> {
        if !amount.is_finite() {
            return Err(InteractionError::InvalidGizmoDelta);
        }
        let axis = self.axis.direction();
        let mut transform = self.before;
        match self.mode {
            GizmoMode::Translate => {
                transform.translation = transform.translation + axis * amount;
            }
            GizmoMode::Rotate => {
                transform.rotation = transform.rotation + axis * amount;
            }
            GizmoMode::Scale => {
                let factor = (1.0 + amount).max(0.001);
                transform.scale = Vec3::new(
                    if self.axis == GizmoAxis::X {
                        transform.scale.x * factor
                    } else {
                        transform.scale.x
                    },
                    if self.axis == GizmoAxis::Y {
                        transform.scale.y * factor
                    } else {
                        transform.scale.y
                    },
                    if self.axis == GizmoAxis::Z {
                        transform.scale.z * factor
                    } else {
                        transform.scale.z
                    },
                );
            }
        }
        scene.set_node_transform(self.node_id, transform)?;
        self.last_amount = amount;
        Ok(transform)
    }

    pub fn finish(
        self,
        scene: &Scene,
        history: &mut SceneCommandStack,
    ) -> Result<bool, InteractionError> {
        let after = scene
            .node(self.node_id)
            .ok_or(SceneError::NodeNotFound)?
            .transform();
        if after == self.before {
            return Ok(false);
        }
        history.record_applied(SceneCommand::SetTransform {
            node_id: self.node_id,
            before: self.before,
            after,
        });
        Ok(true)
    }

    pub fn cancel(self, scene: &mut Scene) -> Result<(), SceneError> {
        scene.set_node_transform(self.node_id, self.before)
    }

    pub const fn last_amount(&self) -> f32 {
        self.last_amount
    }
}

/// Reversible scene edits supported by the first editor history implementation.
#[derive(Clone, Debug, PartialEq)]
pub enum SceneCommand {
    SetTransform {
        node_id: SceneNodeId,
        before: Transform,
        after: Transform,
    },
    SetVisibility {
        node_id: SceneNodeId,
        before: bool,
        after: bool,
    },
}

impl SceneCommand {
    fn apply_before(&self, scene: &mut Scene) -> Result<(), SceneError> {
        match self {
            Self::SetTransform {
                node_id, before, ..
            } => scene.set_node_transform(*node_id, *before),
            Self::SetVisibility {
                node_id, before, ..
            } => scene.set_node_visible(*node_id, *before),
        }
    }

    fn apply_after(&self, scene: &mut Scene) -> Result<(), SceneError> {
        match self {
            Self::SetTransform { node_id, after, .. } => scene.set_node_transform(*node_id, *after),
            Self::SetVisibility { node_id, after, .. } => scene.set_node_visible(*node_id, *after),
        }
    }
}

/// Bounded undo/redo history for scene transforms and visibility edits.
#[derive(Clone, Debug)]
pub struct SceneCommandStack {
    undo: Vec<SceneCommand>,
    redo: Vec<SceneCommand>,
    capacity: usize,
}

impl SceneCommandStack {
    pub fn new(capacity: usize) -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            capacity: capacity.max(1),
        }
    }

    pub fn execute(&mut self, scene: &mut Scene, command: SceneCommand) -> Result<(), SceneError> {
        command.apply_after(scene)?;
        self.record_applied(command);
        Ok(())
    }

    /// Record a command whose result has already been applied, used by live
    /// gizmo drags so an entire drag is one history entry.
    pub fn record_applied(&mut self, command: SceneCommand) {
        self.undo.push(command);
        if self.undo.len() > self.capacity {
            let excess = self.undo.len() - self.capacity;
            self.undo.drain(0..excess);
        }
        self.redo.clear();
    }

    pub fn undo(&mut self, scene: &mut Scene) -> Result<bool, SceneError> {
        let Some(command) = self.undo.pop() else {
            return Ok(false);
        };
        if let Err(error) = command.apply_before(scene) {
            self.undo.push(command);
            return Err(error);
        }
        self.redo.push(command);
        Ok(true)
    }

    pub fn redo(&mut self, scene: &mut Scene) -> Result<bool, SceneError> {
        let Some(command) = self.redo.pop() else {
            return Ok(false);
        };
        if let Err(error) = command.apply_after(scene) {
            self.redo.push(command);
            return Err(error);
        }
        self.undo.push(command);
        Ok(true)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}

impl Default for SceneCommandStack {
    fn default() -> Self {
        Self::new(256)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        GizmoAxis, GizmoMode, InteractionError, OrbitController, Ray, SceneCommandStack,
        SceneSelection, TransformGizmo, ViewportInteractionHandle, ViewportPointerButton,
        ViewportPointerPosition,
    };
    use crate::scene::{Camera, Material, Mesh, Scene, SceneNode, Transform, Vec3};
    use std::sync::Arc;

    fn triangle_scene() -> (Scene, crate::scene::SceneNodeId) {
        let mesh = Arc::new(Mesh::triangle([1.0; 4]).expect("triangle mesh"));
        let mut node = SceneNode::new("Triangle").expect("node");
        let id = node.id();
        node.set_mesh(Some(mesh), Material::default());
        let mut scene = Scene::new();
        scene.add_root(node).expect("root");
        (scene, id)
    }

    #[test]
    fn perspective_and_orthographic_rays_point_through_viewport_center() {
        let camera = Camera::default();
        let ray = camera
            .ray_from_viewport(400.0, 300.0, 800.0, 600.0)
            .expect("center ray");
        let forward = (camera.target - camera.position)
            .normalized()
            .expect("forward");
        assert!(ray.direction.dot(forward) > 0.9999);

        let ortho = Camera::orthographic(
            Vec3::new(0.0, 0.0, 5.0),
            Vec3::ZERO,
            Vec3::Y,
            4.0,
            0.1,
            100.0,
        )
        .expect("ortho camera");
        let ortho_ray = ortho
            .ray_from_viewport(50.0, 50.0, 100.0, 100.0)
            .expect("ortho ray");
        assert_eq!(ortho_ray.origin, ortho.position);
        assert_eq!(ortho_ray.direction, Vec3::new(0.0, 0.0, -1.0));
    }

    #[test]
    fn raycast_returns_nearest_triangle_in_world_space() {
        let (mut scene, node_id) = triangle_scene();
        let hit = scene
            .raycast(Ray::new(Vec3::new(0.0, 0.0, 2.0), Vec3::new(0.0, 0.0, -1.0)).expect("ray"))
            .expect("raycast")
            .expect("hit");
        assert_eq!(hit.node_id, node_id);
        assert!((hit.distance - 2.0).abs() < 1.0e-5);
        assert!((hit.barycentric.iter().sum::<f32>() - 1.0).abs() < 1.0e-5);

        let mut near = SceneNode::new("Nearer").expect("near node");
        near.set_transform(
            Transform::new(Vec3::new(0.0, 0.0, 0.5), Vec3::ZERO, Vec3::ONE).expect("transform"),
        )
        .expect("set transform");
        let mesh = Arc::new(Mesh::triangle([1.0; 4]).expect("mesh"));
        near.set_mesh(Some(mesh), Material::default());
        let near_id = near.id();
        scene.add_root(near).expect("near root");
        let hit = scene
            .raycast(Ray::new(Vec3::new(0.0, 0.0, 2.0), Vec3::new(0.0, 0.0, -1.0)).expect("ray"))
            .expect("raycast")
            .expect("hit");
        assert_eq!(hit.node_id, near_id);
    }

    #[test]
    fn hierarchy_and_selection_stay_synchronized_after_removal() {
        let (mut scene, root_id) = triangle_scene();
        let child = SceneNode::new("Child").expect("child");
        let child_id = child.id();
        scene.add_child(root_id, child).expect("add child");
        let rows = scene.hierarchy_entries();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].parent_id, Some(root_id));
        assert_eq!(rows[1].depth, 1);

        let selection = SceneSelection::default();
        assert!(selection.select(&scene, Some(child_id)).expect("select"));
        scene.remove_node(child_id).expect("remove child");
        assert!(selection.reconcile(&scene).expect("reconcile"));
        assert_eq!(selection.selected().expect("selected"), None);
    }

    #[test]
    fn pointer_cancel_clears_a_left_gesture_without_emitting_a_pick() {
        let interaction = ViewportInteractionHandle::default();
        let position = ViewportPointerPosition { x: 18.0, y: 24.0 };
        interaction
            .pointer_down(ViewportPointerButton::Left, position)
            .expect("down");
        interaction
            .pointer_cancel(ViewportPointerButton::Left)
            .expect("cancel");
        assert_eq!(
            interaction
                .pointer_up(ViewportPointerButton::Left, position)
                .expect("up"),
            None
        );
    }

    #[test]
    fn orbit_pan_and_zoom_keep_a_valid_camera() {
        let mut controller = OrbitController::new(Camera::default()).expect("controller");
        let original = controller.camera();
        controller.orbit(22.0, -12.0).expect("orbit");
        assert_ne!(controller.camera().position, original.position);
        controller.pan(14.0, -8.0, 600.0).expect("pan");
        controller.zoom(1.0).expect("zoom");
        controller.camera().validate().expect("valid camera");
    }

    #[test]
    fn shared_viewport_input_routes_middle_drag_and_wheel() {
        let controller = ViewportInteractionHandle::default();
        let before = controller.camera().expect("camera");
        let center = ViewportPointerPosition { x: 20.0, y: 20.0 };
        controller
            .pointer_down(ViewportPointerButton::Middle, center)
            .expect("down");
        controller
            .pointer_move(ViewportPointerPosition { x: 34.0, y: 28.0 }, 500.0)
            .expect("move");
        controller
            .pointer_up(
                ViewportPointerButton::Middle,
                ViewportPointerPosition { x: 34.0, y: 28.0 },
            )
            .expect("up");
        controller.scroll(1.0).expect("zoom");
        assert_ne!(
            controller.camera().expect("camera").position,
            before.position
        );
    }

    #[test]
    fn short_left_gesture_returns_pick_request_but_drag_does_not() {
        let interaction = ViewportInteractionHandle::default();
        let start = ViewportPointerPosition { x: 10.0, y: 15.0 };
        interaction
            .pointer_down(ViewportPointerButton::Left, start)
            .expect("down");
        assert_eq!(
            interaction
                .pointer_up(ViewportPointerButton::Left, start)
                .expect("up"),
            Some(start)
        );

        interaction
            .pointer_down(ViewportPointerButton::Left, start)
            .expect("down");
        interaction
            .pointer_move(ViewportPointerPosition { x: 30.0, y: 15.0 }, 500.0)
            .expect("move");
        assert_eq!(
            interaction
                .pointer_up(
                    ViewportPointerButton::Left,
                    ViewportPointerPosition { x: 30.0, y: 15.0 }
                )
                .expect("up"),
            None
        );
    }

    #[test]
    fn gizmo_drag_commits_one_undoable_transform_and_can_cancel() {
        let (mut scene, node_id) = triangle_scene();
        let gizmo = TransformGizmo::new(GizmoMode::Translate);
        let mut history = SceneCommandStack::default();
        let mut drag = gizmo
            .begin_drag(&scene, node_id, GizmoAxis::X)
            .expect("drag");
        drag.update(&mut scene, 2.0).expect("update");
        drag.update(&mut scene, 3.0).expect("update");
        assert_eq!(
            scene.node(node_id).expect("node").transform().translation.x,
            3.0
        );
        assert!(drag.finish(&scene, &mut history).expect("finish"));
        assert_eq!(history.undo_len(), 1);
        assert!(history.undo(&mut scene).expect("undo"));
        assert_eq!(
            scene.node(node_id).expect("node").transform(),
            Transform::IDENTITY
        );
        assert!(history.redo(&mut scene).expect("redo"));
        assert_eq!(
            scene.node(node_id).expect("node").transform().translation.x,
            3.0
        );

        let drag = gizmo
            .begin_drag(&scene, node_id, GizmoAxis::Z)
            .expect("drag");
        drag.cancel(&mut scene).expect("cancel");
    }

    #[test]
    fn gizmo_axis_hit_test_selects_the_nearest_axis_segment() {
        let gizmo = TransformGizmo::new(GizmoMode::Translate);
        let ray = Ray::new(Vec3::new(0.5, 0.02, 2.0), Vec3::new(0.0, 0.0, -1.0)).expect("ray");
        let hit = gizmo
            .hit_test_axis(ray, Vec3::ZERO, 1.0, 0.05)
            .expect("x-axis hit");
        assert_eq!(hit.axis, GizmoAxis::X);
        assert!((hit.axis_fraction - 0.5).abs() < 1.0e-4);
    }

    #[test]
    fn visibility_commands_are_undoable_and_history_is_bounded() {
        let (mut scene, node_id) = triangle_scene();
        let mut history = SceneCommandStack::new(2);
        history
            .execute(
                &mut scene,
                super::SceneCommand::SetVisibility {
                    node_id,
                    before: true,
                    after: false,
                },
            )
            .expect("hide");
        assert!(!scene.node(node_id).expect("node").is_visible());
        assert!(history.undo(&mut scene).expect("undo"));
        assert!(scene.node(node_id).expect("node").is_visible());
        assert!(history.redo(&mut scene).expect("redo"));
        assert!(!scene.node(node_id).expect("node").is_visible());

        let node = SceneNode::new("Another").expect("node");
        let another_id = node.id();
        scene.add_root(node).expect("root");
        history.record_applied(super::SceneCommand::SetVisibility {
            node_id: another_id,
            before: true,
            after: true,
        });
        assert!(history.undo_len() <= 2);
    }

    #[test]
    fn rejects_invalid_ray_and_viewport_inputs() {
        assert_eq!(
            Ray::new(Vec3::ZERO, Vec3::ZERO),
            Err(InteractionError::InvalidRay)
        );
        assert_eq!(
            Camera::default().ray_from_viewport(0.0, 0.0, 0.0, 100.0),
            Err(InteractionError::InvalidViewport)
        );
    }
}
