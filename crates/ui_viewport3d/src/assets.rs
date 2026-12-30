//! CPU-side asset ingestion and catalog for production viewport workflows.
//!
//! Import is deliberately byte-oriented: applications choose their own file
//! dialogs, sandboxing and worker threads, then pass owned bytes to this API.
//! OBJ mesh parsing and PNG/JPEG texture decoding are supported in this stage.

use crate::{Mesh, MeshVertex, SceneError, Texture2D};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::io::Cursor;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ASSET_ID: AtomicU64 = AtomicU64::new(1);
const MAX_ASSET_BYTES: usize = 256 * 1024 * 1024;
const MAX_IMPORTED_VERTICES: usize = 4_000_000;
const MAX_OBJ_ATTRIBUTES: usize = 4_000_000;
const MAX_OBJ_FACE_VERTICES: usize = 65_536;
const MAX_TEXTURE_DIMENSION: u32 = 16_384;
const MAX_TEXTURE_PIXELS: u64 = 16_777_216;
const MAX_TEXTURE_DECODE_BYTES: u64 = MAX_TEXTURE_PIXELS * 4;

/// Stable identifier assigned to an imported asset in one process.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AssetId(u64);

impl AssetId {
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// High-level asset category exposed by the catalog.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AssetKind {
    Mesh,
    Texture,
}

/// Supported import formats in this stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AssetFormat {
    WavefrontObj,
    /// Application-provided mesh format handled by a [`MeshImporter`].
    CustomMesh,
    Png,
    Jpeg,
    Gltf2,
    Glb2,
}

impl AssetFormat {
    pub fn from_extension(extension: &str) -> Option<Self> {
        match extension
            .trim_start_matches('.')
            .to_ascii_lowercase()
            .as_str()
        {
            "obj" => Some(Self::WavefrontObj),
            "png" => Some(Self::Png),
            "jpg" | "jpeg" => Some(Self::Jpeg),
            "gltf" => Some(Self::Gltf2),
            "glb" => Some(Self::Glb2),
            _ => None,
        }
    }
}

/// Import or catalog failure with enough context for an editor problem panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssetError {
    EmptySource,
    EmptyName,
    EmptyData,
    InputTooLarge {
        actual: usize,
        maximum: usize,
    },
    DuplicateSource(String),
    UnsupportedFormat(String),
    InvalidUtf8,
    MalformedObj {
        line: usize,
        reason: &'static str,
    },
    ObjIndexOutOfRange {
        line: usize,
    },
    TooManyVertices,
    DegenerateFace {
        line: usize,
    },
    ImageDecode(String),
    ImageFormatMismatch {
        expected: AssetFormat,
        actual: AssetFormat,
    },
    ImageDimensionsTooLarge {
        width: u32,
        height: u32,
    },
    Scene(SceneError),
    IdentifierExhausted,
    AssetNotFound,
    Gltf(String),
    GltfBufferNotFound(String),
    DuplicateAssetId,
}

impl fmt::Display for AssetError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptySource => formatter.write_str("asset source identifier cannot be empty"),
            Self::EmptyName => formatter.write_str("asset display name cannot be empty"),
            Self::EmptyData => formatter.write_str("asset input is empty"),
            Self::InputTooLarge { actual, maximum } => write!(
                formatter,
                "asset input is {actual} bytes; maximum is {maximum}"
            ),
            Self::DuplicateSource(source) => {
                write!(formatter, "asset source is already registered: {source}")
            }
            Self::UnsupportedFormat(format) => {
                write!(formatter, "unsupported asset format: {format}")
            }
            Self::InvalidUtf8 => formatter.write_str("OBJ asset is not valid UTF-8"),
            Self::MalformedObj { line, reason } => {
                write!(formatter, "malformed OBJ at line {line}: {reason}")
            }
            Self::ObjIndexOutOfRange { line } => {
                write!(formatter, "OBJ index is out of range at line {line}")
            }
            Self::TooManyVertices => {
                formatter.write_str("imported mesh exceeds the vertex safety limit")
            }
            Self::DegenerateFace { line } => {
                write!(formatter, "OBJ face at line {line} has no valid normal")
            }
            Self::ImageDecode(message) => write!(formatter, "image decode failed: {message}"),
            Self::ImageFormatMismatch { expected, actual } => write!(
                formatter,
                "image data is {actual:?}, but {expected:?} was requested"
            ),
            Self::ImageDimensionsTooLarge { width, height } => write!(
                formatter,
                "image dimensions {width}x{height} exceed the configured import limits"
            ),
            Self::Scene(error) => write!(formatter, "imported scene data is invalid: {error}"),
            Self::IdentifierExhausted => formatter.write_str("asset identifiers are exhausted"),
            Self::AssetNotFound => formatter.write_str("asset identifier was not found"),
            Self::Gltf(message) => write!(formatter, "glTF import failed: {message}"),
            Self::GltfBufferNotFound(uri) => write!(
                formatter,
                "glTF external buffer was not supplied by the host: {uri}"
            ),
            Self::DuplicateAssetId => {
                formatter.write_str("prepared asset identifier is already present in the catalog")
            }
        }
    }
}

impl std::error::Error for AssetError {}

impl From<SceneError> for AssetError {
    fn from(error: SceneError) -> Self {
        Self::Scene(error)
    }
}

/// Imported asset payload. Meshes/textures are immutable and cheaply cloned.
#[derive(Clone, Debug)]
pub enum AssetPayload {
    Mesh(Arc<Mesh>),
    Texture(Arc<Texture2D>),
}

impl AssetPayload {
    pub const fn kind(&self) -> AssetKind {
        match self {
            Self::Mesh(_) => AssetKind::Mesh,
            Self::Texture(_) => AssetKind::Texture,
        }
    }
}

/// Metadata and CPU payload retained by [`AssetCatalog`].
#[derive(Clone, Debug)]
pub struct AssetRecord {
    id: AssetId,
    display_name: String,
    source: String,
    format: AssetFormat,
    byte_len: usize,
    fingerprint: u64,
    payload: AssetPayload,
}

impl AssetRecord {
    pub const fn id(&self) -> AssetId {
        self.id
    }
    pub fn display_name(&self) -> &str {
        &self.display_name
    }
    pub fn source(&self) -> &str {
        &self.source
    }
    pub const fn format(&self) -> AssetFormat {
        self.format
    }
    pub const fn kind(&self) -> AssetKind {
        self.payload.kind()
    }
    pub const fn byte_len(&self) -> usize {
        self.byte_len
    }
    pub const fn fingerprint(&self) -> u64 {
        self.fingerprint
    }
    pub fn payload(&self) -> &AssetPayload {
        &self.payload
    }
    pub fn mesh(&self) -> Option<&Arc<Mesh>> {
        if let AssetPayload::Mesh(mesh) = &self.payload {
            Some(mesh)
        } else {
            None
        }
    }
    pub fn texture(&self) -> Option<&Arc<Texture2D>> {
        if let AssetPayload::Texture(texture) = &self.payload {
            Some(texture)
        } else {
            None
        }
    }
}

/// Import boundary suitable for adding more mesh formats without coupling
/// application code to a specific decoder.
pub trait MeshImporter {
    fn format(&self) -> AssetFormat;
    fn import(&self, name: &str, bytes: &[u8]) -> Result<Mesh, AssetError>;
}

/// Initial production mesh importer: positions, normals, UVs, negative OBJ
/// indices, polygons (fan-triangulated) and generated flat normals.
#[derive(Clone, Copy, Debug, Default)]
pub struct ObjImporter;

impl MeshImporter for ObjImporter {
    fn format(&self) -> AssetFormat {
        AssetFormat::WavefrontObj
    }

    fn import(&self, _name: &str, bytes: &[u8]) -> Result<Mesh, AssetError> {
        validate_input(bytes)?;
        let source = std::str::from_utf8(bytes).map_err(|_| AssetError::InvalidUtf8)?;
        let mut positions: Vec<[f32; 3]> = Vec::new();
        let mut texcoords: Vec<[f32; 2]> = Vec::new();
        let mut normals: Vec<[f32; 3]> = Vec::new();
        let mut vertices = Vec::new();
        let mut indices = Vec::new();

        for (line_index, raw_line) in source.lines().enumerate() {
            let line_number = line_index + 1;
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let mut fields = line.split_whitespace();
            let Some(command) = fields.next() else {
                continue;
            };
            match command {
                "v" => {
                    if positions.len() >= MAX_OBJ_ATTRIBUTES {
                        return Err(AssetError::TooManyVertices);
                    }
                    positions.push(parse_vec3(fields, line_number)?);
                }
                "vt" => {
                    if texcoords.len() >= MAX_OBJ_ATTRIBUTES {
                        return Err(AssetError::TooManyVertices);
                    }
                    let u = parse_f32(fields.next(), line_number)?;
                    let v = parse_f32(fields.next(), line_number)?;
                    texcoords.push([u, v]);
                }
                "vn" => {
                    if normals.len() >= MAX_OBJ_ATTRIBUTES {
                        return Err(AssetError::TooManyVertices);
                    }
                    normals.push(parse_vec3(fields, line_number)?);
                }
                "f" => {
                    let mut face = Vec::new();
                    for token in fields {
                        if face.len() >= MAX_OBJ_FACE_VERTICES {
                            return Err(AssetError::TooManyVertices);
                        }
                        face.push(parse_obj_vertex(
                            token,
                            positions.len(),
                            texcoords.len(),
                            normals.len(),
                            line_number,
                        )?);
                    }
                    if face.len() < 3 {
                        return Err(AssetError::MalformedObj {
                            line: line_number,
                            reason: "face needs at least three vertices",
                        });
                    }
                    for fan_index in 1..(face.len() - 1) {
                        let triangle = [face[0], face[fan_index], face[fan_index + 1]];
                        let p0 = positions[triangle[0].position];
                        let p1 = positions[triangle[1].position];
                        let p2 = positions[triangle[2].position];
                        let face_normal = cross(sub(p1, p0), sub(p2, p0));
                        let normal_length = length(face_normal);
                        if !normal_length.is_finite() || normal_length <= 1.0e-8 {
                            return Err(AssetError::DegenerateFace { line: line_number });
                        }
                        let generated_normal = scale(face_normal, 1.0 / normal_length);
                        for corner in triangle {
                            if vertices.len() >= MAX_IMPORTED_VERTICES {
                                return Err(AssetError::TooManyVertices);
                            }
                            let position = positions[corner.position];
                            let normal = corner
                                .normal
                                .map(|index| normals[index])
                                .unwrap_or(generated_normal);
                            let normal_len = length(normal);
                            if !normal_len.is_finite() || normal_len <= 1.0e-8 {
                                return Err(AssetError::DegenerateFace { line: line_number });
                            }
                            let uv = corner
                                .texcoord
                                .map(|index| texcoords[index])
                                .unwrap_or([0.0, 0.0]);
                            let index = u32::try_from(vertices.len())
                                .map_err(|_| AssetError::TooManyVertices)?;
                            vertices.push(
                                MeshVertex::new(
                                    position,
                                    scale(normal, 1.0 / normal_len),
                                    [1.0; 4],
                                )
                                .with_uv(uv),
                            );
                            indices.push(index);
                        }
                    }
                }
                // Object/group/material metadata does not affect the first flat
                // importer. It is preserved in the original source asset.
                "o" | "g" | "s" | "usemtl" | "mtllib" => {}
                _ => {}
            }
        }
        Mesh::new(vertices, indices).map_err(AssetError::from)
    }
}

#[derive(Clone, Copy, Debug)]
struct ObjVertexRef {
    position: usize,
    texcoord: Option<usize>,
    normal: Option<usize>,
}

fn parse_obj_vertex(
    token: &str,
    positions: usize,
    texcoords: usize,
    normals: usize,
    line: usize,
) -> Result<ObjVertexRef, AssetError> {
    let parts = token.split('/').collect::<Vec<_>>();
    if parts.is_empty() || parts.len() > 3 || parts[0].is_empty() {
        return Err(AssetError::MalformedObj {
            line,
            reason: "invalid face vertex",
        });
    }
    let position = resolve_obj_index(parts[0], positions, line)?;
    let texcoord = if parts.get(1).is_some_and(|part| !part.is_empty()) {
        Some(resolve_obj_index(parts[1], texcoords, line)?)
    } else {
        None
    };
    let normal = if parts.get(2).is_some_and(|part| !part.is_empty()) {
        Some(resolve_obj_index(parts[2], normals, line)?)
    } else {
        None
    };
    Ok(ObjVertexRef {
        position,
        texcoord,
        normal,
    })
}

fn resolve_obj_index(value: &str, length: usize, line: usize) -> Result<usize, AssetError> {
    let parsed = value.parse::<i64>().map_err(|_| AssetError::MalformedObj {
        line,
        reason: "invalid face index",
    })?;
    if parsed == 0 {
        return Err(AssetError::ObjIndexOutOfRange { line });
    }
    let resolved = if parsed > 0 {
        parsed - 1
    } else {
        length as i64 + parsed
    };
    if resolved < 0 || resolved as usize >= length {
        return Err(AssetError::ObjIndexOutOfRange { line });
    }
    Ok(resolved as usize)
}

fn parse_f32(value: Option<&str>, line: usize) -> Result<f32, AssetError> {
    let parsed = value
        .ok_or(AssetError::MalformedObj {
            line,
            reason: "missing numeric component",
        })?
        .parse::<f32>()
        .map_err(|_| AssetError::MalformedObj {
            line,
            reason: "invalid numeric component",
        })?;
    if !parsed.is_finite() {
        return Err(AssetError::MalformedObj {
            line,
            reason: "non-finite numeric component",
        });
    }
    Ok(parsed)
}

fn parse_vec3<'a>(
    mut fields: impl Iterator<Item = &'a str>,
    line: usize,
) -> Result<[f32; 3], AssetError> {
    Ok([
        parse_f32(fields.next(), line)?,
        parse_f32(fields.next(), line)?,
        parse_f32(fields.next(), line)?,
    ])
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn scale(v: [f32; 3], s: f32) -> [f32; 3] {
    [v[0] * s, v[1] * s, v[2] * s]
}
fn length(v: [f32; 3]) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn validate_input(bytes: &[u8]) -> Result<(), AssetError> {
    if bytes.is_empty() {
        return Err(AssetError::EmptyData);
    }
    if bytes.len() > MAX_ASSET_BYTES {
        return Err(AssetError::InputTooLarge {
            actual: bytes.len(),
            maximum: MAX_ASSET_BYTES,
        });
    }
    Ok(())
}

/// In-memory asset catalog. It performs no filesystem access and does not
/// choose a threading model; callers can decode on their own worker pool.
#[derive(Clone, Debug, Default)]
pub struct AssetCatalog {
    records: BTreeMap<AssetId, AssetRecord>,
    sources: HashMap<String, AssetId>,
    revision: u64,
}

impl AssetCatalog {
    pub fn new() -> Self {
        Self::default()
    }
    pub const fn revision(&self) -> u64 {
        self.revision
    }
    pub fn len(&self) -> usize {
        self.records.len()
    }
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }
    pub fn get(&self, id: AssetId) -> Option<&AssetRecord> {
        self.records.get(&id)
    }
    pub fn by_source(&self, source: &str) -> Option<&AssetRecord> {
        self.sources.get(source).and_then(|id| self.records.get(id))
    }
    pub fn iter(&self) -> impl Iterator<Item = &AssetRecord> {
        self.records.values()
    }

    pub fn import_obj(
        &mut self,
        source: impl Into<String>,
        display_name: impl Into<String>,
        bytes: &[u8],
    ) -> Result<AssetId, AssetError> {
        self.import_mesh_with(source, display_name, &ObjImporter, bytes)
    }

    /// Import a mesh with a caller-supplied decoder. This keeps format-specific
    /// parsers behind the `MeshImporter` extension point while storing a
    /// renderer-independent [`Mesh`] payload in the catalog.
    pub fn import_mesh_with<I: MeshImporter>(
        &mut self,
        source: impl Into<String>,
        display_name: impl Into<String>,
        importer: &I,
        bytes: &[u8],
    ) -> Result<AssetId, AssetError> {
        let source = source.into();
        let display_name = display_name.into();
        validate_metadata(&source, &display_name, bytes)?;
        self.ensure_source_available(&source)?;
        let format = importer.format();
        if matches!(format, AssetFormat::Png | AssetFormat::Jpeg) {
            return Err(AssetError::UnsupportedFormat(format!(
                "image format {format:?} cannot be registered as a mesh"
            )));
        }
        let mesh = Arc::new(importer.import(&display_name, bytes)?);
        self.insert(
            source,
            display_name,
            format,
            bytes,
            AssetPayload::Mesh(mesh),
        )
    }

    /// Import a static glTF 2.0 JSON or GLB mesh. External buffer URIs must be
    /// resolved by the host and supplied as an exact URI-to-bytes map.
    pub fn import_gltf(
        &mut self,
        source: impl Into<String>,
        display_name: impl Into<String>,
        format: AssetFormat,
        bytes: &[u8],
        external_buffers: &BTreeMap<String, Vec<u8>>,
    ) -> Result<AssetId, AssetError> {
        let source = source.into();
        let display_name = display_name.into();
        validate_metadata(&source, &display_name, bytes)?;
        self.ensure_source_available(&source)?;
        if !matches!(format, AssetFormat::Gltf2 | AssetFormat::Glb2) {
            return Err(AssetError::UnsupportedFormat(format!("{format:?}")));
        }
        if (format == AssetFormat::Glb2) != bytes.starts_with(b"glTF") {
            return Err(AssetError::Gltf(
                "file signature does not match the requested glTF/GLB format".to_owned(),
            ));
        }
        let input_bytes = external_buffers
            .iter()
            .try_fold(bytes.len(), |total, (uri, data)| {
                total
                    .checked_add(uri.len())
                    .and_then(|value| value.checked_add(data.len()))
                    .filter(|value| *value <= MAX_ASSET_BYTES)
                    .ok_or(AssetError::InputTooLarge {
                        actual: usize::MAX,
                        maximum: MAX_ASSET_BYTES,
                    })
            })?;
        let mut fingerprint_bytes = Vec::with_capacity(input_bytes);
        fingerprint_bytes.extend_from_slice(bytes);
        for (uri, data) in external_buffers {
            fingerprint_bytes.extend_from_slice(uri.as_bytes());
            fingerprint_bytes.push(0);
            fingerprint_bytes.extend_from_slice(data);
        }
        let mesh = Arc::new(crate::gltf::GltfImporter.import(bytes, external_buffers)?);
        self.insert_with_fingerprint(
            source,
            display_name,
            format,
            input_bytes,
            fingerprint(&fingerprint_bytes),
            AssetPayload::Mesh(mesh),
        )
    }

    /// Decode a PNG or JPEG into bounded, immutable RGBA8 texture data.
    /// The decoder receives strict dimension limits and a bounded allocation
    /// budget before allocating the final image buffer.
    pub fn import_image(
        &mut self,
        source: impl Into<String>,
        display_name: impl Into<String>,
        format: AssetFormat,
        bytes: &[u8],
    ) -> Result<AssetId, AssetError> {
        let source = source.into();
        let display_name = display_name.into();
        validate_metadata(&source, &display_name, bytes)?;
        self.ensure_source_available(&source)?;

        let expected_image_format = match format {
            AssetFormat::Png => image::ImageFormat::Png,
            AssetFormat::Jpeg => image::ImageFormat::Jpeg,
            AssetFormat::WavefrontObj
            | AssetFormat::CustomMesh
            | AssetFormat::Gltf2
            | AssetFormat::Glb2 => {
                return Err(AssetError::UnsupportedFormat(format!("{format:?}")));
            }
        };
        let actual_image_format = image::guess_format(bytes)
            .map_err(|error| AssetError::ImageDecode(error.to_string()))?;
        let actual_format = match actual_image_format {
            image::ImageFormat::Png => AssetFormat::Png,
            image::ImageFormat::Jpeg => AssetFormat::Jpeg,
            _ => {
                return Err(AssetError::UnsupportedFormat(format!(
                    "{actual_image_format:?}"
                )));
            }
        };
        if actual_image_format != expected_image_format {
            return Err(AssetError::ImageFormatMismatch {
                expected: format,
                actual: actual_format,
            });
        }

        let (width, height) =
            image::ImageReader::with_format(Cursor::new(bytes), actual_image_format)
                .into_dimensions()
                .map_err(|error| AssetError::ImageDecode(error.to_string()))?;
        validate_image_dimensions(width, height)?;

        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_TEXTURE_DIMENSION);
        limits.max_image_height = Some(MAX_TEXTURE_DIMENSION);
        limits.max_alloc = Some(MAX_TEXTURE_DECODE_BYTES);
        let mut reader = image::ImageReader::with_format(Cursor::new(bytes), actual_image_format);
        reader.limits(limits);
        let decoded = reader
            .decode()
            .map_err(|error| AssetError::ImageDecode(error.to_string()))?
            .to_rgba8();
        let texture = Arc::new(Texture2D::new_rgba8(width, height, decoded.into_raw())?);
        self.insert(
            source,
            display_name,
            format,
            bytes,
            AssetPayload::Texture(texture),
        )
    }

    /// Commit an immutable record produced on a worker thread. The record ID
    /// is process-unique; this method mutates only the catalog's indexes.
    pub fn insert_prepared(&mut self, record: AssetRecord) -> Result<AssetId, AssetError> {
        self.ensure_source_available(record.source())?;
        if self.records.contains_key(&record.id()) {
            return Err(AssetError::DuplicateAssetId);
        }
        let id = record.id();
        self.sources.insert(record.source.clone(), id);
        self.records.insert(id, record);
        self.revision = self.revision.saturating_add(1);
        Ok(id)
    }

    pub fn remove(&mut self, id: AssetId) -> Result<AssetRecord, AssetError> {
        let record = self.records.remove(&id).ok_or(AssetError::AssetNotFound)?;
        self.sources.remove(&record.source);
        self.revision = self.revision.saturating_add(1);
        Ok(record)
    }

    fn ensure_source_available(&self, source: &str) -> Result<(), AssetError> {
        if self.sources.contains_key(source) {
            return Err(AssetError::DuplicateSource(source.to_owned()));
        }
        Ok(())
    }

    fn insert(
        &mut self,
        source: String,
        display_name: String,
        format: AssetFormat,
        bytes: &[u8],
        payload: AssetPayload,
    ) -> Result<AssetId, AssetError> {
        self.insert_with_fingerprint(
            source,
            display_name,
            format,
            bytes.len(),
            fingerprint(bytes),
            payload,
        )
    }

    fn insert_with_fingerprint(
        &mut self,
        source: String,
        display_name: String,
        format: AssetFormat,
        byte_len: usize,
        fingerprint: u64,
        payload: AssetPayload,
    ) -> Result<AssetId, AssetError> {
        self.ensure_source_available(&source)?;
        let id = NEXT_ASSET_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .map(AssetId)
            .map_err(|_| AssetError::IdentifierExhausted)?;
        let record = AssetRecord {
            id,
            display_name,
            source: source.clone(),
            format,
            byte_len,
            fingerprint,
            payload,
        };
        self.records.insert(id, record);
        self.sources.insert(source, id);
        self.revision = self.revision.saturating_add(1);
        Ok(id)
    }
}

fn validate_image_dimensions(width: u32, height: u32) -> Result<(), AssetError> {
    let pixels = u64::from(width).saturating_mul(u64::from(height));
    if width == 0
        || height == 0
        || width > MAX_TEXTURE_DIMENSION
        || height > MAX_TEXTURE_DIMENSION
        || pixels > MAX_TEXTURE_PIXELS
    {
        return Err(AssetError::ImageDimensionsTooLarge { width, height });
    }
    Ok(())
}

fn validate_metadata(source: &str, name: &str, bytes: &[u8]) -> Result<(), AssetError> {
    if source.trim().is_empty() {
        return Err(AssetError::EmptySource);
    }
    if name.trim().is_empty() {
        return Err(AssetError::EmptyName);
    }
    validate_input(bytes)
}

fn fingerprint(bytes: &[u8]) -> u64 {
    // Stable FNV-1a fingerprint for change detection, not a security hash.
    bytes.iter().fold(0xcbf29ce484222325_u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
    })
}

#[cfg(test)]
mod tests {
    use super::{
        AssetCatalog, AssetError, AssetFormat, MeshImporter, ObjImporter, validate_image_dimensions,
    };

    const QUAD_OBJ: &[u8] =
        b"v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nf 1/1 2/2 3/3 4/4\n";

    #[test]
    fn obj_importer_triangulates_polygons_and_keeps_uvs() {
        let mesh = ObjImporter.import("quad", QUAD_OBJ).expect("valid OBJ");
        assert_eq!(mesh.vertices().len(), 6);
        assert_eq!(mesh.indices().len(), 6);
        assert_eq!(mesh.vertices()[0].uv, [0.0, 0.0]);
        assert_eq!(mesh.vertices()[0].normal, [0.0, 0.0, 1.0]);
    }

    #[test]
    fn obj_importer_supports_negative_indices_and_generated_normals() {
        let source = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf -3 -2 -1";
        let mesh = ObjImporter
            .import("triangle", source)
            .expect("negative indices");
        assert_eq!(mesh.indices().len(), 3);
        assert_eq!(mesh.vertices()[0].normal, [0.0, 0.0, 1.0]);
    }

    #[test]
    fn catalog_tracks_sources_and_rejects_duplicates() {
        let mut catalog = AssetCatalog::new();
        let id = catalog
            .import_obj("models/quad.obj", "Quad", QUAD_OBJ)
            .expect("import");
        assert_eq!(catalog.len(), 1);
        assert_eq!(
            catalog.get(id).expect("record").format(),
            AssetFormat::WavefrontObj
        );
        assert!(matches!(
            catalog.import_obj("models/quad.obj", "Quad", QUAD_OBJ),
            Err(AssetError::DuplicateSource(_))
        ));
        catalog.remove(id).expect("remove");
        assert!(catalog.is_empty());
    }

    #[test]
    fn unknown_extension_is_not_silently_guessed() {
        assert_eq!(AssetFormat::from_extension("fbx"), None);
        assert_eq!(
            AssetFormat::from_extension(".OBJ"),
            Some(AssetFormat::WavefrontObj)
        );
        assert_eq!(
            AssetFormat::from_extension("gltf"),
            Some(AssetFormat::Gltf2)
        );
        assert_eq!(AssetFormat::from_extension("GLB"), Some(AssetFormat::Glb2));
    }

    #[test]
    fn catalog_accepts_application_defined_mesh_importers() {
        struct CustomTriangleImporter;
        impl MeshImporter for CustomTriangleImporter {
            fn format(&self) -> AssetFormat {
                AssetFormat::CustomMesh
            }
            fn import(&self, _name: &str, _bytes: &[u8]) -> Result<super::Mesh, AssetError> {
                super::Mesh::triangle([1.0; 4]).map_err(AssetError::from)
            }
        }

        let mut catalog = AssetCatalog::new();
        let id = catalog
            .import_mesh_with(
                "models/custom.mesh",
                "Custom",
                &CustomTriangleImporter,
                b"custom mesh bytes",
            )
            .expect("custom importer");
        let record = catalog.get(id).expect("asset");
        assert_eq!(record.kind(), super::AssetKind::Mesh);
        assert_eq!(record.format(), AssetFormat::CustomMesh);
    }

    #[test]
    fn image_formats_cannot_be_registered_as_mesh_importers() {
        struct InvalidImageImporter;
        impl MeshImporter for InvalidImageImporter {
            fn format(&self) -> AssetFormat {
                AssetFormat::Png
            }
            fn import(&self, _name: &str, _bytes: &[u8]) -> Result<super::Mesh, AssetError> {
                super::Mesh::triangle([1.0; 4]).map_err(AssetError::from)
            }
        }

        let mut catalog = AssetCatalog::new();
        assert!(matches!(
            catalog.import_mesh_with(
                "models/invalid.mesh",
                "Invalid",
                &InvalidImageImporter,
                b"bytes"
            ),
            Err(AssetError::UnsupportedFormat(_))
        ));
    }

    #[test]
    fn catalog_iteration_is_stable_by_asset_id() {
        let mut catalog = AssetCatalog::new();
        let first = catalog
            .import_obj("models/first.obj", "First", QUAD_OBJ)
            .expect("first");
        let second = catalog
            .import_obj("models/second.obj", "Second", QUAD_OBJ)
            .expect("second");
        let ids = catalog.iter().map(|record| record.id()).collect::<Vec<_>>();
        assert_eq!(ids, vec![first, second]);
    }

    #[test]
    fn obj_importer_rejects_out_of_range_indices_and_degenerate_faces() {
        let out_of_range = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 4";
        assert!(matches!(
            ObjImporter.import("bad-index", out_of_range),
            Err(AssetError::ObjIndexOutOfRange { line: 4 })
        ));

        let degenerate = b"v 0 0 0\nv 1 0 0\nv 2 0 0\nf 1 2 3";
        assert!(matches!(
            ObjImporter.import("degenerate", degenerate),
            Err(AssetError::DegenerateFace { line: 4 })
        ));
    }

    #[test]
    fn image_dimension_limits_reject_extreme_allocations() {
        assert!(matches!(
            validate_image_dimensions(16_384, 16_384),
            Err(AssetError::ImageDimensionsTooLarge { .. })
        ));
        assert!(matches!(
            validate_image_dimensions(0, 12),
            Err(AssetError::ImageDimensionsTooLarge { .. })
        ));
        assert!(validate_image_dimensions(4096, 4096).is_ok());
    }

    #[test]
    fn png_import_decodes_rgba_and_rejects_a_mismatched_format_hint() {
        use std::io::Cursor;

        let source_image = image::RgbaImage::from_pixel(2, 2, image::Rgba([12, 34, 56, 255]));
        let mut encoded = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(source_image)
            .write_to(&mut encoded, image::ImageFormat::Png)
            .expect("encode test PNG");
        let bytes = encoded.into_inner();

        let mut catalog = AssetCatalog::new();
        let id = catalog
            .import_image(
                "textures/test.png",
                "Test texture",
                AssetFormat::Png,
                &bytes,
            )
            .expect("PNG import");
        assert_eq!(
            catalog
                .get(id)
                .expect("record")
                .texture()
                .expect("texture")
                .width(),
            2
        );
        assert!(matches!(
            catalog.import_image(
                "textures/wrong.jpg",
                "Wrong format",
                AssetFormat::Jpeg,
                &bytes
            ),
            Err(AssetError::ImageFormatMismatch { .. })
        ));
    }
    #[test]
    fn jpeg_import_decodes_to_rgba8() {
        use std::io::Cursor;

        let source_image = image::RgbImage::from_pixel(3, 2, image::Rgb([80, 120, 160]));
        let mut encoded = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(source_image)
            .write_to(&mut encoded, image::ImageFormat::Jpeg)
            .expect("encode test JPEG");
        let bytes = encoded.into_inner();

        let mut catalog = AssetCatalog::new();
        let id = catalog
            .import_image("textures/test.jpg", "Test JPEG", AssetFormat::Jpeg, &bytes)
            .expect("JPEG import");
        let texture = catalog.get(id).expect("record").texture().expect("texture");
        assert_eq!((texture.width(), texture.height()), (3, 2));
        assert_eq!(texture.pixels().len(), 3 * 2 * 4);
    }
}
