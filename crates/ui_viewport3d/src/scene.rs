use crate::culling::BoundingSphere;
use crate::pbr::PbrMaterial;
use bytemuck::{Pod, Zeroable};
use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_SCENE_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_NODE_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_MESH_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_TEXTURE_ID: AtomicU64 = AtomicU64::new(1);

/// Thread-safe, renderer-independent handle to a scene controller.
///
/// This lightweight command handle is retained for compatibility with the
/// widget API. Scene storage lives in [`Scene`], and GPU ownership lives in
/// `GpuSceneRenderer`; neither is coupled to GPUI.
#[derive(Clone)]
pub struct SceneHandle {
    id: u64,
    reset_camera: Arc<dyn Fn() + Send + Sync + 'static>,
}

impl SceneHandle {
    /// Create a scene handle backed by an application-owned camera reset
    /// callback. The callback is invoked synchronously by `reset_camera`.
    pub fn new(reset_camera: impl Fn() + Send + Sync + 'static) -> Self {
        let id = NEXT_SCENE_ID.fetch_add(1, Ordering::Relaxed);
        Self {
            id,
            reset_camera: Arc::new(reset_camera),
        }
    }

    /// Stable identity for the lifetime of this handle.
    pub const fn id(&self) -> u64 {
        self.id
    }

    /// Request a camera reset. A callback copied out of a widget remains safe
    /// after that widget unmounts because the handle owns its callback.
    pub fn reset_camera(&self) {
        (self.reset_camera)();
    }
}

impl Default for SceneHandle {
    fn default() -> Self {
        Self::new(|| {})
    }
}

impl fmt::Debug for SceneHandle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SceneHandle")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl PartialEq for SceneHandle {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for SceneHandle {}

/// Errors returned while constructing or evaluating scene data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneError {
    EmptyNodeName,
    DuplicateNodeId,
    NodeNotFound,
    EmptyMesh,
    EmptyTexture,
    TextureDataSizeMismatch,
    NonTriangularIndexCount,
    IndexOutOfBounds,
    NonFiniteVertex,
    DegenerateNormal,
    InvalidTransform,
    InvalidMaterial,
    InvalidCamera,
    InvalidAspectRatio,
    InvalidLight,
    IdentifierExhausted,
    HierarchyCycle,
}

impl fmt::Display for SceneError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::EmptyNodeName => "scene node names must not be empty",
            Self::DuplicateNodeId => "scene node identifiers must be unique within a scene",
            Self::NodeNotFound => "the requested scene node does not exist",
            Self::EmptyMesh => "a mesh must contain vertices and triangle indices",
            Self::EmptyTexture => "texture dimensions must be non-zero",
            Self::TextureDataSizeMismatch => {
                "RGBA8 texture data length must equal width times height times four"
            }
            Self::NonTriangularIndexCount => "mesh indices must describe complete triangles",
            Self::IndexOutOfBounds => "a mesh index references a missing vertex",
            Self::NonFiniteVertex => "mesh vertex attributes must be finite",
            Self::DegenerateNormal => "mesh vertex normals must be non-zero",
            Self::InvalidTransform => {
                "transform components must be finite and scale must be non-zero"
            }
            Self::InvalidMaterial => {
                "material color and lighting values must be finite and normalized"
            }
            Self::InvalidCamera => "camera vectors and projection parameters are invalid",
            Self::InvalidAspectRatio => "camera aspect ratio must be finite and greater than zero",
            Self::InvalidLight => "directional light parameters are invalid",
            Self::IdentifierExhausted => "scene identifier space exhausted",
            Self::HierarchyCycle => {
                "a scene node cannot be parented beneath itself or one of its descendants"
            }
        };
        formatter.write_str(message)
    }
}

impl std::error::Error for SceneError {}

/// Stable identifier for a scene-graph node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SceneNodeId(u64);

impl SceneNodeId {
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Stable identifier for immutable mesh geometry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MeshId(u64);

impl MeshId {
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Stable identifier for immutable CPU-side texture data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TextureId(u64);

impl TextureId {
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Three-dimensional vector used by the renderer-independent scene model.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const ZERO: Self = Self::new(0.0, 0.0, 0.0);
    pub const ONE: Self = Self::new(1.0, 1.0, 1.0);
    pub const X: Self = Self::new(1.0, 0.0, 0.0);
    pub const Y: Self = Self::new(0.0, 1.0, 0.0);
    pub const Z: Self = Self::new(0.0, 0.0, 1.0);

    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    pub fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    pub fn cross(self, other: Self) -> Self {
        Self::new(
            self.y * other.z - self.z * other.y,
            self.z * other.x - self.x * other.z,
            self.x * other.y - self.y * other.x,
        )
    }

    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }

    pub fn normalized(self) -> Option<Self> {
        let length = self.length();
        (length.is_finite() && length > 1.0e-6).then(|| self / length)
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }

    pub const fn to_array(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }
}

impl std::ops::Add for Vec3 {
    type Output = Self;
    fn add(self, rhs: Self) -> Self::Output {
        Self::new(self.x + rhs.x, self.y + rhs.y, self.z + rhs.z)
    }
}

impl std::ops::Sub for Vec3 {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self::Output {
        Self::new(self.x - rhs.x, self.y - rhs.y, self.z - rhs.z)
    }
}

impl std::ops::Mul<f32> for Vec3 {
    type Output = Self;
    fn mul(self, rhs: f32) -> Self::Output {
        Self::new(self.x * rhs, self.y * rhs, self.z * rhs)
    }
}

impl std::ops::Div<f32> for Vec3 {
    type Output = Self;
    fn div(self, rhs: f32) -> Self::Output {
        Self::new(self.x / rhs, self.y / rhs, self.z / rhs)
    }
}

/// Column-major 4x4 transform matrix compatible with WGSL `mat4x4<f32>`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4(pub [f32; 16]);

impl Mat4 {
    pub const IDENTITY: Self = Self([
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]);

    pub fn multiply(self, rhs: Self) -> Self {
        let mut result = [0.0; 16];
        for column in 0..4 {
            for row in 0..4 {
                result[column * 4 + row] = (0..4)
                    .map(|index| self.0[index * 4 + row] * rhs.0[column * 4 + index])
                    .sum();
            }
        }
        Self(result)
    }

    pub fn transform_point(self, point: Vec3) -> Vec3 {
        let x = self.0[0] * point.x + self.0[4] * point.y + self.0[8] * point.z + self.0[12];
        let y = self.0[1] * point.x + self.0[5] * point.y + self.0[9] * point.z + self.0[13];
        let z = self.0[2] * point.x + self.0[6] * point.y + self.0[10] * point.z + self.0[14];
        let w = self.0[3] * point.x + self.0[7] * point.y + self.0[11] * point.z + self.0[15];
        if w.abs() > 1.0e-6 && (w - 1.0).abs() > 1.0e-6 {
            Vec3::new(x / w, y / w, z / w)
        } else {
            Vec3::new(x, y, z)
        }
    }

    pub(crate) fn normal_matrix(self) -> Self {
        // Inverse-transpose of the upper-left 3x3. This handles non-uniform
        // scale correctly while keeping the result in a WGSL mat4 uniform.
        let a = self.0[0];
        let b = self.0[4];
        let c = self.0[8];
        let d = self.0[1];
        let e = self.0[5];
        let f = self.0[9];
        let g = self.0[2];
        let h = self.0[6];
        let i = self.0[10];
        let c00 = e * i - f * h;
        let c01 = f * g - d * i;
        let c02 = d * h - e * g;
        let c10 = c * h - b * i;
        let c11 = a * i - c * g;
        let c12 = b * g - a * h;
        let c20 = b * f - c * e;
        let c21 = c * d - a * f;
        let c22 = a * e - b * d;
        let determinant = a * c00 + b * c01 + c * c02;
        if !determinant.is_finite() || determinant.abs() <= f32::MIN_POSITIVE {
            return Self::IDENTITY;
        }
        let inverse_determinant = determinant.recip();
        Self([
            c00 * inverse_determinant,
            c10 * inverse_determinant,
            c20 * inverse_determinant,
            0.0,
            c01 * inverse_determinant,
            c11 * inverse_determinant,
            c21 * inverse_determinant,
            0.0,
            c02 * inverse_determinant,
            c12 * inverse_determinant,
            c22 * inverse_determinant,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
        ])
    }
}

/// Translation, Euler rotation (radians), and non-zero scale for a scene node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub translation: Vec3,
    pub rotation: Vec3,
    pub scale: Vec3,
}

impl Transform {
    pub const IDENTITY: Self = Self {
        translation: Vec3::ZERO,
        rotation: Vec3::ZERO,
        scale: Vec3::ONE,
    };

    pub fn new(translation: Vec3, rotation: Vec3, scale: Vec3) -> Result<Self, SceneError> {
        let value = Self {
            translation,
            rotation,
            scale,
        };
        value.validate()?;
        Ok(value)
    }

    pub fn validate(self) -> Result<(), SceneError> {
        if !self.translation.is_finite()
            || !self.rotation.is_finite()
            || !self.scale.is_finite()
            || self.scale.x.abs() <= 1.0e-6
            || self.scale.y.abs() <= 1.0e-6
            || self.scale.z.abs() <= 1.0e-6
        {
            return Err(SceneError::InvalidTransform);
        }
        Ok(())
    }

    pub fn matrix(self) -> Result<Mat4, SceneError> {
        self.validate()?;
        let (sx, cx) = self.rotation.x.sin_cos();
        let (sy, cy) = self.rotation.y.sin_cos();
        let (sz, cz) = self.rotation.z.sin_cos();
        let scale = Mat4([
            self.scale.x,
            0.0,
            0.0,
            0.0,
            0.0,
            self.scale.y,
            0.0,
            0.0,
            0.0,
            0.0,
            self.scale.z,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
        ]);
        let rotate_x = Mat4([
            1.0, 0.0, 0.0, 0.0, 0.0, cx, sx, 0.0, 0.0, -sx, cx, 0.0, 0.0, 0.0, 0.0, 1.0,
        ]);
        let rotate_y = Mat4([
            cy, 0.0, -sy, 0.0, 0.0, 1.0, 0.0, 0.0, sy, 0.0, cy, 0.0, 0.0, 0.0, 0.0, 1.0,
        ]);
        let rotate_z = Mat4([
            cz, sz, 0.0, 0.0, -sz, cz, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ]);
        let translate = Mat4([
            1.0,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
            0.0,
            self.translation.x,
            self.translation.y,
            self.translation.z,
            1.0,
        ]);
        let matrix = translate
            .multiply(rotate_z)
            .multiply(rotate_y)
            .multiply(rotate_x)
            .multiply(scale);
        if matrix.0.iter().any(|value| !value.is_finite()) {
            return Err(SceneError::InvalidTransform);
        }
        Ok(matrix)
    }
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// Interleaved GPU vertex format (position, normal, UV, RGBA vertex color).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct MeshVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

impl MeshVertex {
    pub const fn new(position: [f32; 3], normal: [f32; 3], color: [f32; 4]) -> Self {
        Self {
            position,
            normal,
            uv: [0.0, 0.0],
            color,
        }
    }

    pub const fn with_uv(mut self, uv: [f32; 2]) -> Self {
        self.uv = uv;
        self
    }
}

/// Immutable, validated triangle-list geometry. Clones share CPU vertex/index data.
#[derive(Clone, Debug)]
pub struct Mesh {
    id: MeshId,
    vertices: Arc<[MeshVertex]>,
    indices: Arc<[u32]>,
    local_bounds: BoundingSphere,
}

impl Mesh {
    pub fn new(vertices: Vec<MeshVertex>, indices: Vec<u32>) -> Result<Self, SceneError> {
        if vertices.is_empty() || indices.is_empty() {
            return Err(SceneError::EmptyMesh);
        }
        if !indices.len().is_multiple_of(3) {
            return Err(SceneError::NonTriangularIndexCount);
        }
        if vertices.iter().any(|vertex| {
            vertex.position.iter().any(|value| !value.is_finite())
                || vertex.normal.iter().any(|value| !value.is_finite())
                || vertex.uv.iter().any(|value| !value.is_finite())
                || vertex
                    .color
                    .iter()
                    .any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
        }) {
            return Err(SceneError::NonFiniteVertex);
        }
        if vertices.iter().any(|vertex| {
            let normal = Vec3::new(vertex.normal[0], vertex.normal[1], vertex.normal[2]);
            normal.normalized().is_none()
        }) {
            return Err(SceneError::DegenerateNormal);
        }
        if indices
            .iter()
            .any(|index| *index as usize >= vertices.len())
        {
            return Err(SceneError::IndexOutOfBounds);
        }
        let local_bounds = BoundingSphere::from_vertices(&vertices);
        let id = NEXT_MESH_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .map(MeshId)
            .map_err(|_| SceneError::IdentifierExhausted)?;
        Ok(Self {
            id,
            vertices: vertices.into(),
            indices: indices.into(),
            local_bounds,
        })
    }

    pub const fn id(&self) -> MeshId {
        self.id
    }

    pub fn vertices(&self) -> &[MeshVertex] {
        &self.vertices
    }

    pub fn indices(&self) -> &[u32] {
        &self.indices
    }

    pub const fn local_bounds(&self) -> BoundingSphere {
        self.local_bounds
    }

    pub fn triangle(color: [f32; 4]) -> Result<Self, SceneError> {
        Self::new(
            vec![
                MeshVertex::new([-0.8, -0.65, 0.0], [0.0, 0.0, 1.0], color),
                MeshVertex::new([0.8, -0.65, 0.0], [0.0, 0.0, 1.0], color),
                MeshVertex::new([0.0, 0.8, 0.0], [0.0, 0.0, 1.0], color),
            ],
            vec![0, 1, 2],
        )
    }

    /// Build a unit cube with face normals and per-vertex color.
    pub fn cube(color: [f32; 4]) -> Result<Self, SceneError> {
        let faces = [
            (
                [0.0, 0.0, 1.0],
                [
                    [-0.5, -0.5, 0.5],
                    [0.5, -0.5, 0.5],
                    [0.5, 0.5, 0.5],
                    [-0.5, 0.5, 0.5],
                ],
            ),
            (
                [0.0, 0.0, -1.0],
                [
                    [0.5, -0.5, -0.5],
                    [-0.5, -0.5, -0.5],
                    [-0.5, 0.5, -0.5],
                    [0.5, 0.5, -0.5],
                ],
            ),
            (
                [1.0, 0.0, 0.0],
                [
                    [0.5, -0.5, 0.5],
                    [0.5, -0.5, -0.5],
                    [0.5, 0.5, -0.5],
                    [0.5, 0.5, 0.5],
                ],
            ),
            (
                [-1.0, 0.0, 0.0],
                [
                    [-0.5, -0.5, -0.5],
                    [-0.5, -0.5, 0.5],
                    [-0.5, 0.5, 0.5],
                    [-0.5, 0.5, -0.5],
                ],
            ),
            (
                [0.0, 1.0, 0.0],
                [
                    [-0.5, 0.5, 0.5],
                    [0.5, 0.5, 0.5],
                    [0.5, 0.5, -0.5],
                    [-0.5, 0.5, -0.5],
                ],
            ),
            (
                [0.0, -1.0, 0.0],
                [
                    [-0.5, -0.5, -0.5],
                    [0.5, -0.5, -0.5],
                    [0.5, -0.5, 0.5],
                    [-0.5, -0.5, 0.5],
                ],
            ),
        ];
        let mut vertices = Vec::with_capacity(24);
        let mut indices = Vec::with_capacity(36);
        for (normal, positions) in faces {
            let base = vertices.len() as u32;
            let face_uvs = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
            for (position, uv) in positions.into_iter().zip(face_uvs) {
                vertices.push(MeshVertex::new(position, normal, color).with_uv(uv));
            }
            indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        Self::new(vertices, indices)
    }
}

/// Opaque surfaces write depth; blended surfaces are drawn back-to-front.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AlphaMode {
    #[default]
    Opaque,
    Blend,
}

/// Immutable RGBA8 texture source. Pixel bytes are tightly packed, row-major.
#[derive(Clone, Debug, PartialEq)]
pub struct Texture2D {
    id: TextureId,
    width: u32,
    height: u32,
    pixels: Arc<[u8]>,
}

impl Texture2D {
    pub fn new_rgba8(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self, SceneError> {
        if width == 0 || height == 0 {
            return Err(SceneError::EmptyTexture);
        }
        width
            .checked_mul(4)
            .ok_or(SceneError::TextureDataSizeMismatch)?;
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(SceneError::TextureDataSizeMismatch)?;
        if pixels.len() != expected {
            return Err(SceneError::TextureDataSizeMismatch);
        }
        let id = NEXT_TEXTURE_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .map(TextureId)
            .map_err(|_| SceneError::IdentifierExhausted)?;
        Ok(Self {
            id,
            width,
            height,
            pixels: pixels.into(),
        })
    }

    pub const fn id(&self) -> TextureId {
        self.id
    }
    pub const fn width(&self) -> u32 {
        self.width
    }
    pub const fn height(&self) -> u32 {
        self.height
    }
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }
}

/// PBR material with optional sampled RGBA base-color texture. The renderer
/// combines texture, vertex tint, metallic-roughness factors and scene lighting.
#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    base_color: [f32; 4],
    ambient: f32,
    diffuse: f32,
    alpha_mode: AlphaMode,
    texture: Option<Arc<Texture2D>>,
    pbr: PbrMaterial,
}

impl Material {
    pub fn new(
        base_color: [f32; 4],
        ambient: f32,
        diffuse: f32,
        alpha_mode: AlphaMode,
    ) -> Result<Self, SceneError> {
        if base_color
            .iter()
            .any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
            || !ambient.is_finite()
            || !(0.0..=1.0).contains(&ambient)
            || !diffuse.is_finite()
            || !(0.0..=4.0).contains(&diffuse)
        {
            return Err(SceneError::InvalidMaterial);
        }
        Ok(Self {
            base_color,
            ambient,
            diffuse,
            alpha_mode,
            texture: None,
            pbr: PbrMaterial::default(),
        })
    }

    pub fn with_texture(mut self, texture: Arc<Texture2D>) -> Self {
        self.texture = Some(texture);
        self
    }

    pub fn with_pbr(mut self, pbr: PbrMaterial) -> Self {
        self.pbr = pbr;
        self
    }

    pub const fn pbr(&self) -> PbrMaterial {
        self.pbr
    }
    pub const fn base_color(&self) -> [f32; 4] {
        self.base_color
    }
    pub const fn ambient(&self) -> f32 {
        self.ambient
    }
    pub const fn diffuse(&self) -> f32 {
        self.diffuse
    }
    pub const fn alpha_mode(&self) -> AlphaMode {
        self.alpha_mode
    }
    pub fn texture(&self) -> Option<&Arc<Texture2D>> {
        self.texture.as_ref()
    }
}

impl Default for Material {
    fn default() -> Self {
        Self {
            base_color: [0.78, 0.84, 0.95, 1.0],
            ambient: 0.22,
            diffuse: 0.9,
            alpha_mode: AlphaMode::Opaque,
            texture: None,
            pbr: PbrMaterial::default(),
        }
    }
}

/// Directional light shared by all objects in a scene.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DirectionalLight {
    pub direction: Vec3,
    pub color: [f32; 3],
    pub intensity: f32,
}

impl DirectionalLight {
    pub fn new(direction: Vec3, color: [f32; 3], intensity: f32) -> Result<Self, SceneError> {
        if direction.normalized().is_none()
            || color
                .iter()
                .any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
            || !intensity.is_finite()
            || !(0.0..=16.0).contains(&intensity)
        {
            return Err(SceneError::InvalidLight);
        }
        Ok(Self {
            direction,
            color,
            intensity,
        })
    }
}

impl Default for DirectionalLight {
    fn default() -> Self {
        Self {
            direction: Vec3::new(-0.45, -0.8, -0.55),
            color: [1.0, 0.97, 0.92],
            intensity: 1.0,
        }
    }
}

/// Perspective or orthographic camera projection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CameraProjection {
    Perspective {
        vertical_fov_radians: f32,
        near: f32,
        far: f32,
    },
    Orthographic {
        vertical_size: f32,
        near: f32,
        far: f32,
    },
}

/// Camera pose and projection, independent of any window or GPU device.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub position: Vec3,
    pub target: Vec3,
    pub up: Vec3,
    pub projection: CameraProjection,
}

impl Camera {
    pub fn perspective(
        position: Vec3,
        target: Vec3,
        up: Vec3,
        vertical_fov_radians: f32,
        near: f32,
        far: f32,
    ) -> Result<Self, SceneError> {
        let camera = Self {
            position,
            target,
            up,
            projection: CameraProjection::Perspective {
                vertical_fov_radians,
                near,
                far,
            },
        };
        camera.validate()?;
        Ok(camera)
    }

    pub fn orthographic(
        position: Vec3,
        target: Vec3,
        up: Vec3,
        vertical_size: f32,
        near: f32,
        far: f32,
    ) -> Result<Self, SceneError> {
        let camera = Self {
            position,
            target,
            up,
            projection: CameraProjection::Orthographic {
                vertical_size,
                near,
                far,
            },
        };
        camera.validate()?;
        Ok(camera)
    }

    pub fn validate(self) -> Result<(), SceneError> {
        if !self.position.is_finite()
            || !self.target.is_finite()
            || !self.up.is_finite()
            || (self.target - self.position).normalized().is_none()
            || self.up.normalized().is_none()
            || (self.target - self.position)
                .cross(self.up)
                .normalized()
                .is_none()
        {
            return Err(SceneError::InvalidCamera);
        }
        match self.projection {
            CameraProjection::Perspective {
                vertical_fov_radians,
                near,
                far,
            } => {
                if !vertical_fov_radians.is_finite()
                    || !(0.01..std::f32::consts::PI - 0.01).contains(&vertical_fov_radians)
                    || !valid_clip_planes(near, far)
                {
                    return Err(SceneError::InvalidCamera);
                }
            }
            CameraProjection::Orthographic {
                vertical_size,
                near,
                far,
            } => {
                if !vertical_size.is_finite()
                    || vertical_size <= 0.0
                    || !valid_clip_planes(near, far)
                {
                    return Err(SceneError::InvalidCamera);
                }
            }
        }
        Ok(())
    }

    pub fn view_projection(self, aspect_ratio: f32) -> Result<Mat4, SceneError> {
        self.validate()?;
        if !aspect_ratio.is_finite() || aspect_ratio <= 0.0 {
            return Err(SceneError::InvalidAspectRatio);
        }
        let forward = (self.target - self.position)
            .normalized()
            .ok_or(SceneError::InvalidCamera)?;
        let right = forward
            .cross(self.up)
            .normalized()
            .ok_or(SceneError::InvalidCamera)?;
        let up = right.cross(forward);
        let view = Mat4([
            right.x,
            up.x,
            -forward.x,
            0.0,
            right.y,
            up.y,
            -forward.y,
            0.0,
            right.z,
            up.z,
            -forward.z,
            0.0,
            -right.dot(self.position),
            -up.dot(self.position),
            forward.dot(self.position),
            1.0,
        ]);
        let projection = match self.projection {
            CameraProjection::Perspective {
                vertical_fov_radians,
                near,
                far,
            } => {
                let focal = (vertical_fov_radians * 0.5).tan().recip();
                Mat4([
                    focal / aspect_ratio,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    focal,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    far / (near - far),
                    -1.0,
                    0.0,
                    0.0,
                    (far * near) / (near - far),
                    0.0,
                ])
            }
            CameraProjection::Orthographic {
                vertical_size,
                near,
                far,
            } => {
                let half_height = vertical_size * 0.5;
                let half_width = half_height * aspect_ratio;
                Mat4([
                    1.0 / half_width,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    1.0 / half_height,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    1.0 / (near - far),
                    0.0,
                    0.0,
                    0.0,
                    near / (near - far),
                    1.0,
                ])
            }
        };
        let view_projection = projection.multiply(view);
        if view_projection.0.iter().any(|value| !value.is_finite()) {
            return Err(SceneError::InvalidAspectRatio);
        }
        Ok(view_projection)
    }
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            position: Vec3::new(3.5, 2.8, 4.5),
            target: Vec3::ZERO,
            up: Vec3::Y,
            projection: CameraProjection::Perspective {
                vertical_fov_radians: 45.0_f32.to_radians(),
                near: 0.05,
                far: 500.0,
            },
        }
    }
}

fn valid_clip_planes(near: f32, far: f32) -> bool {
    near.is_finite() && far.is_finite() && near > 0.0 && far > near
}

/// Mutable node in a hierarchical scene graph.
#[derive(Clone, Debug)]
pub struct SceneNode {
    id: SceneNodeId,
    name: String,
    transform: Transform,
    visible: bool,
    mesh: Option<Arc<Mesh>>,
    material: Material,
    children: Vec<SceneNode>,
}

impl SceneNode {
    pub fn new(name: impl Into<String>) -> Result<Self, SceneError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(SceneError::EmptyNodeName);
        }
        let id = NEXT_NODE_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .map(SceneNodeId)
            .map_err(|_| SceneError::IdentifierExhausted)?;
        Ok(Self {
            id,
            name,
            transform: Transform::IDENTITY,
            visible: true,
            mesh: None,
            material: Material::default(),
            children: Vec::new(),
        })
    }

    pub const fn id(&self) -> SceneNodeId {
        self.id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub const fn transform(&self) -> Transform {
        self.transform
    }
    pub const fn is_visible(&self) -> bool {
        self.visible
    }
    pub fn mesh(&self) -> Option<&Arc<Mesh>> {
        self.mesh.as_ref()
    }
    pub fn material(&self) -> &Material {
        &self.material
    }
    pub fn children(&self) -> &[SceneNode] {
        &self.children
    }

    pub fn set_transform(&mut self, transform: Transform) -> Result<(), SceneError> {
        transform.validate()?;
        self.transform = transform;
        Ok(())
    }

    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
    }

    pub fn set_mesh(&mut self, mesh: Option<Arc<Mesh>>, material: Material) {
        self.mesh = mesh;
        self.material = material;
    }

    pub fn add_child(&mut self, child: SceneNode) {
        self.children.push(child);
    }

    pub fn remove_child(&mut self, id: SceneNodeId) -> Option<SceneNode> {
        self.children
            .iter()
            .position(|child| child.id == id)
            .map(|index| self.children.remove(index))
    }
}

/// Stable placement information for a node removed from a scene hierarchy.
/// The node subtree retains its original IDs so undo can restore references.
#[derive(Clone, Debug)]
pub struct SceneNodePlacement {
    parent_id: Option<SceneNodeId>,
    sibling_index: usize,
    node: SceneNode,
}

impl SceneNodePlacement {
    pub fn new(parent_id: Option<SceneNodeId>, sibling_index: usize, node: SceneNode) -> Self {
        Self {
            parent_id,
            sibling_index,
            node,
        }
    }
    pub const fn parent_id(&self) -> Option<SceneNodeId> {
        self.parent_id
    }
    pub const fn sibling_index(&self) -> usize {
        self.sibling_index
    }
    pub fn node(&self) -> &SceneNode {
        &self.node
    }
    pub fn into_node(self) -> SceneNode {
        self.node
    }
    pub const fn node_id(&self) -> SceneNodeId {
        self.node.id()
    }
}

/// Parent and sibling position of a node in the hierarchy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SceneNodeLocation {
    pub parent_id: Option<SceneNodeId>,
    pub sibling_index: usize,
}

/// Hierarchical scene containing visible mesh entities and a shared light.
#[derive(Clone, Debug)]
pub struct Scene {
    roots: Vec<SceneNode>,
    directional_light: DirectionalLight,
    revision: u64,
}

impl Scene {
    pub fn new() -> Self {
        Self {
            roots: Vec::new(),
            directional_light: DirectionalLight::default(),
            revision: 0,
        }
    }

    pub fn roots(&self) -> &[SceneNode] {
        &self.roots
    }

    /// Find a node anywhere in the hierarchy by its stable identifier.
    pub fn node(&self, id: SceneNodeId) -> Option<&SceneNode> {
        find_node(&self.roots, id)
    }

    pub const fn revision(&self) -> u64 {
        self.revision
    }
    pub const fn directional_light(&self) -> DirectionalLight {
        self.directional_light
    }

    pub fn set_directional_light(&mut self, light: DirectionalLight) -> Result<(), SceneError> {
        DirectionalLight::new(light.direction, light.color, light.intensity)?;
        self.directional_light = light;
        self.bump_revision();
        Ok(())
    }

    pub fn add_root(&mut self, node: SceneNode) -> Result<(), SceneError> {
        self.validate_new_subtree(&node)?;
        self.roots.push(node);
        self.bump_revision();
        Ok(())
    }

    pub fn remove_root(&mut self, id: SceneNodeId) -> Option<SceneNode> {
        let removed = self
            .roots
            .iter()
            .position(|node| node.id == id)
            .map(|index| self.roots.remove(index));
        if removed.is_some() {
            self.bump_revision();
        }
        removed
    }

    /// Insert a child below an existing node and advance the scene revision.
    pub fn add_child(
        &mut self,
        parent_id: SceneNodeId,
        child: SceneNode,
    ) -> Result<(), SceneError> {
        self.validate_new_subtree(&child)?;
        let parent = find_node_mut(&mut self.roots, parent_id).ok_or(SceneError::NodeNotFound)?;
        parent.add_child(child);
        self.bump_revision();
        Ok(())
    }

    /// Apply a checked transform update to any node in the hierarchy.
    pub fn set_node_transform(
        &mut self,
        id: SceneNodeId,
        transform: Transform,
    ) -> Result<(), SceneError> {
        let node = find_node_mut(&mut self.roots, id).ok_or(SceneError::NodeNotFound)?;
        node.set_transform(transform)?;
        self.bump_revision();
        Ok(())
    }

    /// Change visibility; hidden nodes also hide their entire subtree.
    pub fn set_node_visible(&mut self, id: SceneNodeId, visible: bool) -> Result<(), SceneError> {
        let node = find_node_mut(&mut self.roots, id).ok_or(SceneError::NodeNotFound)?;
        node.set_visible(visible);
        self.bump_revision();
        Ok(())
    }

    /// Replace a node's material without changing its geometry.
    pub fn set_node_material(
        &mut self,
        id: SceneNodeId,
        material: Material,
    ) -> Result<(), SceneError> {
        let node = find_node_mut(&mut self.roots, id).ok_or(SceneError::NodeNotFound)?;
        node.material = material;
        self.bump_revision();
        Ok(())
    }

    /// Replace a node's mesh and material without exposing mutable scene roots.
    pub fn set_node_mesh(
        &mut self,
        id: SceneNodeId,
        mesh: Option<Arc<Mesh>>,
        material: Material,
    ) -> Result<(), SceneError> {
        let node = find_node_mut(&mut self.roots, id).ok_or(SceneError::NodeNotFound)?;
        node.set_mesh(mesh, material);
        self.bump_revision();
        Ok(())
    }

    /// Return a node's stable parent and sibling index.
    pub fn node_location(&self, id: SceneNodeId) -> Option<SceneNodeLocation> {
        find_node_location(&self.roots, None, id)
    }

    /// Remove a node at any depth, retaining its original parent and sibling
    /// position so it can be restored exactly by an editor undo command.
    pub fn remove_node_with_location(&mut self, id: SceneNodeId) -> Option<SceneNodePlacement> {
        let location = self.node_location(id)?;
        let node = remove_from_location(&mut self.roots, location, id)?;
        self.bump_revision();
        Some(SceneNodePlacement {
            parent_id: location.parent_id,
            sibling_index: location.sibling_index,
            node,
        })
    }

    /// Remove a node at any depth, returning only the removed subtree.
    pub fn remove_node(&mut self, id: SceneNodeId) -> Option<SceneNode> {
        self.remove_node_with_location(id)
            .map(SceneNodePlacement::into_node)
    }

    /// Restore a previously removed node at its original hierarchy position.
    /// If the former parent no longer exists, the operation fails without
    /// changing the scene; callers can choose an explicit root placement.
    pub fn insert_node_placement(
        &mut self,
        placement: SceneNodePlacement,
    ) -> Result<(), SceneError> {
        self.validate_new_subtree(&placement.node)?;
        self.insert_node_placement_unchecked(placement)?;
        self.bump_revision();
        Ok(())
    }

    /// Rename a scene node without changing its stable identity.
    pub fn set_node_name(
        &mut self,
        id: SceneNodeId,
        name: impl Into<String>,
    ) -> Result<(), SceneError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(SceneError::EmptyNodeName);
        }
        let node = find_node_mut(&mut self.roots, id).ok_or(SceneError::NodeNotFound)?;
        if node.name != name {
            node.name = name;
            self.bump_revision();
        }
        Ok(())
    }

    /// Move a node to a new parent/index. Descendant parenting is rejected and
    /// successful moves advance the scene revision exactly once.
    pub fn reparent_node(
        &mut self,
        id: SceneNodeId,
        new_parent: Option<SceneNodeId>,
        sibling_index: usize,
    ) -> Result<(SceneNodeLocation, SceneNodeLocation), SceneError> {
        let before = self.node_location(id).ok_or(SceneError::NodeNotFound)?;
        if let Some(parent_id) = new_parent {
            if self.node(parent_id).is_none() {
                return Err(SceneError::NodeNotFound);
            }
            if parent_id == id
                || subtree_contains(self.node(id).ok_or(SceneError::NodeNotFound)?, parent_id)
            {
                return Err(SceneError::HierarchyCycle);
            }
        }
        let location = SceneNodeLocation {
            parent_id: new_parent,
            sibling_index,
        };
        let mut placement = remove_from_location(&mut self.roots, before, id)
            .map(|node| SceneNodePlacement {
                parent_id: before.parent_id,
                sibling_index: before.sibling_index,
                node,
            })
            .ok_or(SceneError::NodeNotFound)?;
        placement.parent_id = location.parent_id;
        placement.sibling_index = location.sibling_index;
        // Parent existence and cycle checks were performed before removing the node.
        self.insert_node_placement_unchecked(placement)?;
        self.bump_revision();
        let after = self.node_location(id).ok_or(SceneError::NodeNotFound)?;
        Ok((before, after))
    }

    /// Duplicate a node and its complete child hierarchy beside the original.
    /// Every duplicated node receives a fresh process-unique ID.
    pub fn duplicate_node(&mut self, id: SceneNodeId) -> Result<SceneNodePlacement, SceneError> {
        let location = self.node_location(id).ok_or(SceneError::NodeNotFound)?;
        let source = self.node(id).ok_or(SceneError::NodeNotFound)?;
        let duplicate = duplicate_subtree(source, true)?;
        let placement = SceneNodePlacement {
            parent_id: location.parent_id,
            sibling_index: location.sibling_index.saturating_add(1),
            node: duplicate,
        };
        self.validate_new_subtree(&placement.node)?;
        self.insert_node_placement_unchecked(placement.clone())?;
        self.bump_revision();
        Ok(placement)
    }

    fn insert_node_placement_unchecked(
        &mut self,
        placement: SceneNodePlacement,
    ) -> Result<(), SceneError> {
        let SceneNodePlacement {
            parent_id,
            sibling_index,
            node,
        } = placement;
        if let Some(parent_id) = parent_id {
            let parent =
                find_node_mut(&mut self.roots, parent_id).ok_or(SceneError::NodeNotFound)?;
            let index = sibling_index.min(parent.children.len());
            parent.children.insert(index, node);
        } else {
            let index = sibling_index.min(self.roots.len());
            self.roots.insert(index, node);
        }
        Ok(())
    }

    pub fn clear(&mut self) {
        if !self.roots.is_empty() {
            self.roots.clear();
            self.bump_revision();
        }
    }

    /// Flatten visible mesh nodes into world-space draw items. Parent transforms
    /// are composed before child transforms, and invisible parents hide subtrees.
    pub fn render_items(&self) -> Result<Vec<SceneRenderItem>, SceneError> {
        let mut items = Vec::new();
        for root in &self.roots {
            collect_render_items(root, Mat4::IDENTITY, &mut items)?;
        }
        Ok(items)
    }

    fn validate_new_subtree(&self, root: &SceneNode) -> Result<(), SceneError> {
        let mut ids = self
            .roots
            .iter()
            .flat_map(all_node_ids)
            .collect::<HashSet<_>>();
        for id in all_node_ids(root) {
            if !ids.insert(id) {
                return Err(SceneError::DuplicateNodeId);
            }
        }
        Ok(())
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }
}

impl Default for Scene {
    fn default() -> Self {
        Self::new()
    }
}

fn all_node_ids(root: &SceneNode) -> Vec<SceneNodeId> {
    let mut ids = vec![root.id];
    for child in &root.children {
        ids.extend(all_node_ids(child));
    }
    ids
}

fn find_node(nodes: &[SceneNode], id: SceneNodeId) -> Option<&SceneNode> {
    for node in nodes {
        if node.id == id {
            return Some(node);
        }
        if let Some(found) = find_node(&node.children, id) {
            return Some(found);
        }
    }
    None
}

fn find_node_mut(nodes: &mut [SceneNode], id: SceneNodeId) -> Option<&mut SceneNode> {
    for node in nodes {
        if node.id == id {
            return Some(node);
        }
        if let Some(found) = find_node_mut(&mut node.children, id) {
            return Some(found);
        }
    }
    None
}

fn find_node_location(
    nodes: &[SceneNode],
    parent_id: Option<SceneNodeId>,
    target: SceneNodeId,
) -> Option<SceneNodeLocation> {
    for (sibling_index, node) in nodes.iter().enumerate() {
        if node.id == target {
            return Some(SceneNodeLocation {
                parent_id,
                sibling_index,
            });
        }
        if let Some(found) = find_node_location(&node.children, Some(node.id), target) {
            return Some(found);
        }
    }
    None
}

fn remove_from_location(
    roots: &mut Vec<SceneNode>,
    location: SceneNodeLocation,
    target: SceneNodeId,
) -> Option<SceneNode> {
    let siblings = match location.parent_id {
        Some(parent_id) => &mut find_node_mut(roots, parent_id)?.children,
        None => roots,
    };
    let index = siblings
        .get(location.sibling_index)
        .filter(|node| node.id == target)
        .map(|_| location.sibling_index)
        .or_else(|| siblings.iter().position(|node| node.id == target))?;
    Some(siblings.remove(index))
}

fn subtree_contains(root: &SceneNode, target: SceneNodeId) -> bool {
    root.id == target
        || root
            .children
            .iter()
            .any(|child| subtree_contains(child, target))
}

fn duplicate_subtree(source: &SceneNode, is_root: bool) -> Result<SceneNode, SceneError> {
    let name = if is_root {
        format!("{} Copy", source.name)
    } else {
        source.name.clone()
    };
    let mut duplicate = SceneNode::new(name)?;
    duplicate.transform = source.transform;
    duplicate.visible = source.visible;
    duplicate.mesh = source.mesh.as_ref().map(Arc::clone);
    duplicate.material = source.material.clone();
    for child in &source.children {
        duplicate.children.push(duplicate_subtree(child, false)?);
    }
    Ok(duplicate)
}

fn collect_render_items(
    node: &SceneNode,
    parent_transform: Mat4,
    output: &mut Vec<SceneRenderItem>,
) -> Result<(), SceneError> {
    if !node.visible {
        return Ok(());
    }
    let world_transform = parent_transform.multiply(node.transform.matrix()?);
    if world_transform.0.iter().any(|value| !value.is_finite()) {
        return Err(SceneError::InvalidTransform);
    }
    if let Some(mesh) = &node.mesh {
        let world_center = world_transform.transform_point(Vec3::ZERO);
        if !world_center.is_finite() {
            return Err(SceneError::InvalidTransform);
        }
        output.push(SceneRenderItem {
            node_id: node.id,
            mesh: Arc::clone(mesh),
            material: node.material.clone(),
            world_transform,
            world_center,
            world_bounds: BoundingSphere::from_mesh(mesh).transformed(world_transform),
        });
    }
    for child in &node.children {
        collect_render_items(child, world_transform, output)?;
    }
    Ok(())
}

/// Flattened, renderer-facing object description. GPU-specific handles are
/// deliberately absent so a scene can be built and tested without a device.
#[derive(Clone, Debug)]
pub struct SceneRenderItem {
    pub node_id: SceneNodeId,
    pub mesh: Arc<Mesh>,
    pub material: Material,
    pub world_transform: Mat4,
    pub world_center: Vec3,
    pub world_bounds: BoundingSphere,
}

#[cfg(test)]
mod tests {
    use super::{
        AlphaMode, Camera, DirectionalLight, Material, Mesh, MeshVertex, Scene, SceneError,
        SceneNode, Texture2D, Transform, Vec3,
    };
    use std::sync::Arc;

    #[test]
    fn scene_handle_invokes_owned_reset_callback() {
        use super::SceneHandle;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_by_callback = Arc::clone(&calls);
        let scene = SceneHandle::new(move || {
            calls_by_callback.fetch_add(1, Ordering::Relaxed);
        });
        let copied = scene.clone();
        copied.reset_camera();
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        assert_eq!(scene, copied);
    }

    #[test]
    fn mesh_rejects_bad_triangle_data_and_accepts_cube() {
        let invalid = Mesh::new(
            vec![MeshVertex::new([0.0; 3], [0.0; 3], [1.0; 4])],
            vec![0, 1, 2],
        );
        assert_eq!(invalid.err(), Some(SceneError::DegenerateNormal));
        let cube = Mesh::cube([0.3, 0.7, 1.0, 1.0]).expect("valid cube");
        assert_eq!(cube.vertices().len(), 24);
        assert_eq!(cube.indices().len(), 36);
    }

    #[test]
    fn parent_transforms_are_composed_and_invisible_nodes_hide_children() {
        let mesh = Arc::new(Mesh::cube([1.0, 1.0, 1.0, 1.0]).expect("cube"));
        let mut parent = SceneNode::new("parent").expect("parent");
        let parent_id = parent.id();
        parent
            .set_transform(
                Transform::new(Vec3::new(2.0, 0.0, 0.0), Vec3::ZERO, Vec3::ONE).expect("transform"),
            )
            .expect("set");
        let mut child = SceneNode::new("child").expect("child");
        child.set_mesh(Some(mesh), Material::default());
        child
            .set_transform(
                Transform::new(Vec3::new(0.0, 3.0, 0.0), Vec3::ZERO, Vec3::ONE).expect("transform"),
            )
            .expect("set");
        parent.add_child(child);
        let mut scene = Scene::new();
        scene.add_root(parent).expect("add scene root");
        let items = scene.render_items().expect("render items");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].world_center, Vec3::new(2.0, 3.0, 0.0));
        scene
            .set_node_visible(parent_id, false)
            .expect("hide parent");
        assert!(scene.render_items().expect("hidden items").is_empty());
    }

    #[test]
    fn scene_rejects_cloned_node_ids_and_duplicate_subtree_ids() {
        let node = SceneNode::new("identity owner").expect("node");
        let duplicate = node.clone();
        let mut scene = Scene::new();
        scene.add_root(node).expect("first root");
        assert_eq!(scene.add_root(duplicate), Err(SceneError::DuplicateNodeId));

        let mut parent = SceneNode::new("parent").expect("parent");
        let child = SceneNode::new("child").expect("child");
        let duplicate_child = child.clone();
        parent.add_child(child);
        parent.add_child(duplicate_child);
        let mut empty_scene = Scene::new();
        assert_eq!(
            empty_scene.add_root(parent),
            Err(SceneError::DuplicateNodeId)
        );
    }

    #[test]
    fn scene_mutations_update_nested_nodes_and_advance_revision() {
        let mut parent = SceneNode::new("parent").expect("parent");
        let child = SceneNode::new("child").expect("child");
        let child_id = child.id();
        let parent_id = parent.id();
        parent.add_child(child);
        let mut scene = Scene::new();
        scene.add_root(parent).expect("add scene root");
        assert_eq!(scene.node(child_id).map(SceneNode::id), Some(child_id));
        let initial_revision = scene.revision();

        scene
            .set_node_transform(
                child_id,
                Transform::new(Vec3::new(0.0, 2.0, 0.0), Vec3::ZERO, Vec3::ONE).expect("transform"),
            )
            .expect("nested transform");
        assert!(scene.revision() > initial_revision);
        scene
            .set_node_visible(child_id, false)
            .expect("nested visibility");
        assert!(scene.render_items().expect("render items").is_empty());

        let removed = scene.remove_node(child_id).expect("remove nested child");
        assert_eq!(removed.id(), child_id);
        assert_eq!(
            scene.remove_node(parent_id).expect("remove root").id(),
            parent_id
        );
        assert_eq!(
            scene.set_node_visible(child_id, true),
            Err(SceneError::NodeNotFound)
        );
    }

    #[test]
    fn inverse_transpose_normal_matrix_handles_non_uniform_scale() {
        let transform =
            Transform::new(Vec3::ZERO, Vec3::ZERO, Vec3::new(2.0, 1.0, 0.5)).expect("transform");
        let normal = transform.matrix().expect("matrix").normal_matrix();
        let transformed = normal.transform_point(Vec3::new(1.0, 1.0, 1.0));
        assert_eq!(transformed, Vec3::new(0.5, 1.0, 2.0));
    }

    #[test]
    fn cameras_build_perspective_and_orthographic_matrices() {
        let perspective = Camera::default();
        assert!(perspective.view_projection(16.0 / 9.0).is_ok());
        let ortho = Camera::orthographic(
            Vec3::new(0.0, 0.0, 5.0),
            Vec3::ZERO,
            Vec3::Y,
            4.0,
            0.1,
            100.0,
        )
        .expect("camera");
        assert!(ortho.view_projection(1.0).is_ok());
        assert_eq!(
            ortho.view_projection(0.0),
            Err(SceneError::InvalidAspectRatio)
        );
    }

    #[test]
    fn material_and_light_constructors_validate_inputs() {
        assert!(Material::new([1.0, 0.5, 0.2, 1.0], 0.2, 0.8, AlphaMode::Opaque).is_ok());
        assert_eq!(
            Material::new([1.2, 0.0, 0.0, 1.0], 0.2, 0.8, AlphaMode::Opaque).err(),
            Some(SceneError::InvalidMaterial)
        );
        assert!(DirectionalLight::new(Vec3::new(0.0, -1.0, 0.0), [1.0; 3], 1.0).is_ok());
    }

    #[test]
    fn rgba_texture_validates_dimensions_and_exact_pixel_length() {
        assert_eq!(
            Texture2D::new_rgba8(0, 1, vec![0; 4]).err(),
            Some(SceneError::EmptyTexture)
        );
        assert_eq!(
            Texture2D::new_rgba8(2, 2, vec![0; 15]).err(),
            Some(SceneError::TextureDataSizeMismatch)
        );
        let texture = Arc::new(Texture2D::new_rgba8(1, 1, vec![255; 4]).expect("texture"));
        let material = Material::default().with_texture(Arc::clone(&texture));
        assert_eq!(
            material.texture().map(|value| value.id()),
            Some(texture.id())
        );
    }
}
