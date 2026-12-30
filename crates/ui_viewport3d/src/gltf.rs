//! Bounded glTF 2.0 / GLB static triangle-mesh importer.
//!
//! Scene/node transforms, materials, skins and animations are deliberately
//! outside this flattened-mesh path. External buffer resolution is supplied
//! by the host; this module never opens files or performs network requests.

use crate::{AssetError, Mesh, MeshVertex, Vec3};
use serde_json::Value;
use std::collections::BTreeMap;

const GLB_MAGIC: &[u8; 4] = b"glTF";
const GLB_JSON_CHUNK: u32 = 0x4E4F_534A;
const GLB_BIN_CHUNK: u32 = 0x004E_4942;
const MAX_BUFFER_BYTES: usize = 256 * 1024 * 1024;
const MAX_VERTICES: usize = 4_000_000;
const MAX_INDICES: usize = 12_000_000;

#[derive(Clone, Copy, Debug, Default)]
pub struct GltfImporter;

impl GltfImporter {
    /// Import all triangle primitives from all meshes into one immutable mesh.
    /// `external_buffers` maps exact glTF buffer URIs to already-read bytes.
    pub fn import(
        &self,
        bytes: &[u8],
        external_buffers: &BTreeMap<String, Vec<u8>>,
    ) -> Result<Mesh, AssetError> {
        if bytes.is_empty() {
            return Err(AssetError::EmptyData);
        }
        if bytes.len() > MAX_BUFFER_BYTES {
            return Err(AssetError::InputTooLarge {
                actual: bytes.len(),
                maximum: MAX_BUFFER_BYTES,
            });
        }
        let (json_bytes, glb_bin) = if bytes.starts_with(GLB_MAGIC) {
            parse_glb(bytes)?
        } else {
            (bytes, None)
        };
        let document: Value = serde_json::from_slice(json_bytes)
            .map_err(|error| AssetError::Gltf(format!("invalid JSON document: {error}")))?;
        let asset_version = document.pointer("/asset/version").and_then(Value::as_str);
        if asset_version != Some("2.0") {
            return Err(AssetError::Gltf(
                "only glTF asset version 2.0 is supported".to_owned(),
            ));
        }
        let buffers_json = array_at(&document, "/buffers")?;
        // Preflight declared aggregate size before decoding or cloning any
        // buffer. This prevents a multi-buffer document from amplifying memory
        // well beyond the per-request bound during construction.
        let declared_total = buffers_json.iter().try_fold(0_usize, |total, descriptor| {
            let length = usize_at(descriptor, "byteLength")?;
            total
                .checked_add(length)
                .filter(|sum| *sum <= MAX_BUFFER_BYTES)
                .ok_or(AssetError::InputTooLarge {
                    actual: usize::MAX,
                    maximum: MAX_BUFFER_BYTES,
                })
        })?;
        let mut buffers: Vec<Vec<u8>> = Vec::with_capacity(buffers_json.len());
        let mut total_buffer_bytes = 0_usize;
        for (index, descriptor) in buffers_json.iter().enumerate() {
            let expected = usize_at(descriptor, "byteLength")?;
            let data = match descriptor.get("uri").and_then(Value::as_str) {
                Some(uri) if uri.starts_with("data:") => decode_data_uri(uri, expected)?,
                Some(uri) => {
                    let supplied = external_buffers
                        .get(uri)
                        .ok_or_else(|| AssetError::GltfBufferNotFound(uri.to_owned()))?;
                    if supplied.len() < expected {
                        return Err(AssetError::Gltf(format!(
                            "buffer {index} is shorter than its declared byteLength"
                        )));
                    }
                    supplied[..expected].to_vec()
                }
                None if index == 0 => {
                    let supplied = glb_bin.as_ref().ok_or_else(|| {
                        AssetError::Gltf("buffer 0 has no URI or GLB BIN chunk".to_owned())
                    })?;
                    if supplied.len() < expected {
                        return Err(AssetError::Gltf(format!(
                            "buffer {index} is shorter than its declared byteLength"
                        )));
                    }
                    supplied[..expected].to_vec()
                }
                None => {
                    return Err(AssetError::Gltf(
                        "non-zero buffer is missing its URI".to_owned(),
                    ));
                }
            };
            if data.len() < expected {
                return Err(AssetError::Gltf(format!(
                    "buffer {index} is shorter than its declared byteLength"
                )));
            }
            // Embedded data can include trailing payload beyond the descriptor;
            // trim it so accessors see exactly the declared range.
            let mut data = data;
            data.truncate(expected);
            total_buffer_bytes = total_buffer_bytes
                .checked_add(data.len())
                .ok_or_else(|| AssetError::Gltf("combined buffer size overflow".to_owned()))?;
            buffers.push(data);
        }
        debug_assert_eq!(total_buffer_bytes, declared_total);

        let views = parse_buffer_views(&document)?;
        let accessors = parse_accessors(&document)?;
        let meshes = array_at(&document, "/meshes")?;
        let mut vertices = Vec::new();
        let mut indices = Vec::new();

        for mesh in meshes {
            let primitives = mesh
                .get("primitives")
                .and_then(Value::as_array)
                .ok_or_else(|| AssetError::Gltf("mesh primitive array is missing".to_owned()))?;
            for primitive in primitives {
                let mode = primitive.get("mode").and_then(Value::as_u64).unwrap_or(4);
                if mode != 4 {
                    return Err(AssetError::Gltf(
                        "only TRIANGLES primitive mode is supported".to_owned(),
                    ));
                }
                let attributes = primitive
                    .get("attributes")
                    .and_then(Value::as_object)
                    .ok_or_else(|| {
                        AssetError::Gltf("primitive attributes are missing".to_owned())
                    })?;
                let position_accessor = attributes
                    .get("POSITION")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| {
                        AssetError::Gltf("primitive POSITION accessor is missing".to_owned())
                    })? as usize;
                let positions = read_float_attribute::<3>(
                    position_accessor,
                    "VEC3",
                    &accessors,
                    &views,
                    &buffers,
                )?;
                let count = positions.len();
                if count == 0
                    || vertices
                        .len()
                        .checked_add(count)
                        .is_none_or(|sum| sum > MAX_VERTICES)
                {
                    return Err(AssetError::TooManyVertices);
                }
                let normals = match attributes.get("NORMAL").and_then(Value::as_u64) {
                    Some(index) => Some(read_float_attribute::<3>(
                        index as usize,
                        "VEC3",
                        &accessors,
                        &views,
                        &buffers,
                    )?),
                    None => None,
                };
                let uvs = match attributes.get("TEXCOORD_0").and_then(Value::as_u64) {
                    Some(index) => Some(read_float_attribute::<2>(
                        index as usize,
                        "VEC2",
                        &accessors,
                        &views,
                        &buffers,
                    )?),
                    None => None,
                };
                if normals.as_ref().is_some_and(|values| values.len() != count)
                    || uvs.as_ref().is_some_and(|values| values.len() != count)
                {
                    return Err(AssetError::Gltf(
                        "attribute accessor counts do not match POSITION".to_owned(),
                    ));
                }
                let mut local_indices = match primitive.get("indices").and_then(Value::as_u64) {
                    Some(index) => read_indices(index as usize, &accessors, &views, &buffers)?,
                    None => (0..u32::try_from(count).map_err(|_| AssetError::TooManyVertices)?)
                        .collect(),
                };
                if local_indices.is_empty()
                    || !local_indices.len().is_multiple_of(3)
                    || local_indices.iter().any(|index| *index as usize >= count)
                {
                    return Err(AssetError::Gltf(
                        "primitive indices must describe in-range triangles".to_owned(),
                    ));
                }
                if indices
                    .len()
                    .checked_add(local_indices.len())
                    .is_none_or(|sum| sum > MAX_INDICES)
                {
                    return Err(AssetError::TooManyVertices);
                }

                let base =
                    u32::try_from(vertices.len()).map_err(|_| AssetError::TooManyVertices)?;
                let generated_normals = if normals.is_none() {
                    Some(generate_normals(&positions, &local_indices)?)
                } else {
                    None
                };
                for vertex_index in 0..count {
                    let position = positions[vertex_index];
                    let normal = normals
                        .as_ref()
                        .map(|values| values[vertex_index])
                        .or_else(|| {
                            generated_normals
                                .as_ref()
                                .map(|values| values[vertex_index])
                        })
                        .ok_or_else(|| AssetError::Gltf("normal generation failed".to_owned()))?;
                    let normal = Vec3::new(normal[0], normal[1], normal[2])
                        .normalized()
                        .ok_or_else(|| {
                            AssetError::Gltf("vertex normal is zero or non-finite".to_owned())
                        })?;
                    let uv = uvs
                        .as_ref()
                        .map_or([0.0, 0.0], |values| values[vertex_index]);
                    vertices
                        .push(MeshVertex::new(position, normal.to_array(), [1.0; 4]).with_uv(uv));
                }
                for index in &mut local_indices {
                    *index = index.checked_add(base).ok_or(AssetError::TooManyVertices)?;
                }
                indices.extend(local_indices);
            }
        }
        Mesh::new(vertices, indices).map_err(AssetError::from)
    }
}

#[derive(Clone, Debug)]
struct BufferView {
    buffer: usize,
    byte_offset: usize,
    byte_length: usize,
    byte_stride: Option<usize>,
}

#[derive(Clone, Debug)]
struct Accessor {
    buffer_view: usize,
    byte_offset: usize,
    count: usize,
    component_type: u32,
    kind: String,
    normalized: bool,
}

fn parse_buffer_views(document: &Value) -> Result<Vec<BufferView>, AssetError> {
    let items = array_at(document, "/bufferViews")?;
    items.iter().map(|item| {
        let byte_length = usize_at(item, "byteLength")?;
        let byte_stride = item.get("byteStride").map(|value| value.as_u64().ok_or_else(|| AssetError::Gltf("bufferView byteStride must be an integer".to_owned()))).transpose()?.map(|value| usize::try_from(value).map_err(|_| AssetError::Gltf("bufferView byteStride is too large".to_owned()))).transpose()?;
        if byte_stride.is_some_and(|stride| !(4..=252).contains(&stride) || !stride.is_multiple_of(4)) {
            return Err(AssetError::Gltf("bufferView byteStride must be a multiple of four between 4 and 252".to_owned()));
        }
        let byte_offset = item.get("byteOffset")
            .map(|v| v.as_u64().ok_or_else(|| AssetError::Gltf("bufferView byteOffset must be an integer".to_owned())))
            .transpose()?
            .map(|v| usize::try_from(v).map_err(|_| AssetError::Gltf("bufferView byteOffset is too large".to_owned())))
            .transpose()?
            .unwrap_or(0);
        if byte_offset % 4 != 0 || byte_length == 0 {
            return Err(AssetError::Gltf("bufferView byteOffset must be four-byte aligned and byteLength must be non-zero".to_owned()));
        }
        Ok(BufferView {
            buffer: usize_at(item, "buffer")?,
            byte_offset,
            byte_length,
            byte_stride,
        })
    }).collect()
}

fn parse_accessors(document: &Value) -> Result<Vec<Accessor>, AssetError> {
    let items = array_at(document, "/accessors")?;
    items
        .iter()
        .map(|item| {
            if item.get("sparse").is_some() {
                return Err(AssetError::Gltf(
                    "sparse accessors are not supported in this importer".to_owned(),
                ));
            }
            let buffer_view = item
                .get("bufferView")
                .and_then(Value::as_u64)
                .ok_or_else(|| {
                    AssetError::Gltf("accessor must reference a bufferView".to_owned())
                })?;
            let component_type = item
                .get("componentType")
                .and_then(Value::as_u64)
                .ok_or_else(|| AssetError::Gltf("accessor componentType is missing".to_owned()))?;
            Ok(Accessor {
                buffer_view: usize::try_from(buffer_view).map_err(|_| {
                    AssetError::Gltf("accessor bufferView index is too large".to_owned())
                })?,
                byte_offset: item
                    .get("byteOffset")
                    .map(|v| {
                        v.as_u64().ok_or_else(|| {
                            AssetError::Gltf("accessor byteOffset must be an integer".to_owned())
                        })
                    })
                    .transpose()?
                    .map(|v| {
                        usize::try_from(v).map_err(|_| {
                            AssetError::Gltf("accessor byteOffset is too large".to_owned())
                        })
                    })
                    .transpose()?
                    .unwrap_or(0),
                count: usize_at(item, "count")?,
                component_type: u32::try_from(component_type).map_err(|_| {
                    AssetError::Gltf("accessor componentType is too large".to_owned())
                })?,
                kind: item
                    .get("type")
                    .and_then(Value::as_str)
                    .ok_or_else(|| AssetError::Gltf("accessor type is missing".to_owned()))?
                    .to_owned(),
                normalized: item
                    .get("normalized")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            })
        })
        .collect()
}

fn read_float_attribute<const COMPONENTS: usize>(
    accessor_index: usize,
    expected_kind: &str,
    accessors: &[Accessor],
    views: &[BufferView],
    buffers: &[Vec<u8>],
) -> Result<Vec<[f32; COMPONENTS]>, AssetError> {
    let accessor = accessors
        .get(accessor_index)
        .ok_or_else(|| AssetError::Gltf("attribute accessor index is out of range".to_owned()))?;
    if accessor.count > MAX_VERTICES {
        return Err(AssetError::TooManyVertices);
    }
    if accessor.kind != expected_kind || accessor.component_type != 5126 || accessor.normalized {
        return Err(AssetError::Gltf(format!(
            "attribute accessor must be non-normalized FLOAT {expected_kind}"
        )));
    }
    if component_count(expected_kind)? != COMPONENTS {
        return Err(AssetError::Gltf(
            "attribute component count does not match the requested vector type".to_owned(),
        ));
    }
    let element_size = COMPONENTS * 4;
    let (bytes, base, stride) = accessor_bytes(accessor, element_size, views, buffers)?;
    let mut output = Vec::with_capacity(accessor.count);
    for item in 0..accessor.count {
        let offset = base
            .checked_add(
                item.checked_mul(stride)
                    .ok_or_else(|| AssetError::Gltf("accessor offset overflow".to_owned()))?,
            )
            .ok_or_else(|| AssetError::Gltf("accessor offset overflow".to_owned()))?;
        let mut values = [0.0; COMPONENTS];
        for (component, value) in values.iter_mut().enumerate() {
            let start = offset + component * 4;
            let raw: [u8; 4] = bytes
                .get(start..start + 4)
                .ok_or_else(|| {
                    AssetError::Gltf("attribute reads beyond its bufferView".to_owned())
                })?
                .try_into()
                .map_err(|_| AssetError::Gltf("invalid float component".to_owned()))?;
            *value = f32::from_le_bytes(raw);
            if !value.is_finite() {
                return Err(AssetError::Gltf(
                    "attribute contains a non-finite float".to_owned(),
                ));
            }
        }
        output.push(values);
    }
    Ok(output)
}

fn read_indices(
    accessor_index: usize,
    accessors: &[Accessor],
    views: &[BufferView],
    buffers: &[Vec<u8>],
) -> Result<Vec<u32>, AssetError> {
    let accessor = accessors
        .get(accessor_index)
        .ok_or_else(|| AssetError::Gltf("index accessor is out of range".to_owned()))?;
    if accessor.count > MAX_INDICES {
        return Err(AssetError::TooManyVertices);
    }
    if accessor.kind != "SCALAR" || accessor.normalized {
        return Err(AssetError::Gltf(
            "indices accessor must be a non-normalized SCALAR".to_owned(),
        ));
    }
    let component_size = match accessor.component_type {
        5121 => 1,
        5123 => 2,
        5125 => 4,
        _ => {
            return Err(AssetError::Gltf(
                "indices must use UNSIGNED_BYTE, UNSIGNED_SHORT or UNSIGNED_INT".to_owned(),
            ));
        }
    };
    let (bytes, base, stride) = accessor_bytes(accessor, component_size, views, buffers)?;
    let mut indices = Vec::with_capacity(accessor.count);
    for item in 0..accessor.count {
        let offset = base
            .checked_add(
                item.checked_mul(stride)
                    .ok_or_else(|| AssetError::Gltf("index offset overflow".to_owned()))?,
            )
            .ok_or_else(|| AssetError::Gltf("index offset overflow".to_owned()))?;
        let chunk = bytes
            .get(offset..offset + component_size)
            .ok_or_else(|| AssetError::Gltf("indices read beyond their bufferView".to_owned()))?;
        let value = match component_size {
            1 => u32::from(chunk[0]),
            2 => u32::from(u16::from_le_bytes([chunk[0], chunk[1]])),
            _ => u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]),
        };
        indices.push(value);
    }
    Ok(indices)
}

fn accessor_bytes<'a>(
    accessor: &Accessor,
    element_size: usize,
    views: &'a [BufferView],
    buffers: &'a [Vec<u8>],
) -> Result<(&'a [u8], usize, usize), AssetError> {
    let view = views
        .get(accessor.buffer_view)
        .ok_or_else(|| AssetError::Gltf("accessor bufferView index is out of range".to_owned()))?;
    let buffer = buffers
        .get(view.buffer)
        .ok_or_else(|| AssetError::Gltf("bufferView buffer index is out of range".to_owned()))?;
    let component_size = match accessor.component_type {
        5121 => 1,
        5123 => 2,
        5125 | 5126 => 4,
        _ => {
            return Err(AssetError::Gltf(
                "unsupported accessor component type".to_owned(),
            ));
        }
    };
    if accessor.count == 0
        || !accessor.byte_offset.is_multiple_of(component_size)
        || !view.byte_offset.is_multiple_of(component_size)
    {
        return Err(AssetError::Gltf(
            "accessor count must be non-zero and component offsets must be aligned".to_owned(),
        ));
    }
    let stride = view.byte_stride.unwrap_or(element_size);
    if stride < element_size || !stride.is_multiple_of(component_size) {
        return Err(AssetError::Gltf(
            "bufferView stride is smaller than the accessor element size or misaligned".to_owned(),
        ));
    }
    let required = if accessor.count == 0 {
        0
    } else {
        (accessor.count - 1)
            .checked_mul(stride)
            .and_then(|value| value.checked_add(element_size))
            .ok_or_else(|| AssetError::Gltf("accessor byte range overflow".to_owned()))?
    };
    let relative_end = accessor
        .byte_offset
        .checked_add(required)
        .ok_or_else(|| AssetError::Gltf("accessor byte range overflow".to_owned()))?;
    if relative_end > view.byte_length {
        return Err(AssetError::Gltf(
            "accessor exceeds its bufferView".to_owned(),
        ));
    }
    let absolute = view
        .byte_offset
        .checked_add(accessor.byte_offset)
        .ok_or_else(|| AssetError::Gltf("accessor offset overflow".to_owned()))?;
    let view_end = view
        .byte_offset
        .checked_add(view.byte_length)
        .ok_or_else(|| AssetError::Gltf("bufferView byte range overflow".to_owned()))?;
    if view_end > buffer.len() || absolute > view_end {
        return Err(AssetError::Gltf("bufferView exceeds its buffer".to_owned()));
    }
    Ok((&buffer[..view_end], absolute, stride))
}

fn generate_normals(positions: &[[f32; 3]], indices: &[u32]) -> Result<Vec<[f32; 3]>, AssetError> {
    let mut normals = vec![Vec3::ZERO; positions.len()];
    for triangle in indices.chunks_exact(3) {
        let a = Vec3::new(
            positions[triangle[0] as usize][0],
            positions[triangle[0] as usize][1],
            positions[triangle[0] as usize][2],
        );
        let b = Vec3::new(
            positions[triangle[1] as usize][0],
            positions[triangle[1] as usize][1],
            positions[triangle[1] as usize][2],
        );
        let c = Vec3::new(
            positions[triangle[2] as usize][0],
            positions[triangle[2] as usize][1],
            positions[triangle[2] as usize][2],
        );
        let normal = (b - a).cross(c - a);
        if normal.normalized().is_none() {
            return Err(AssetError::Gltf(
                "degenerate triangle cannot produce a normal".to_owned(),
            ));
        }
        for index in triangle {
            normals[*index as usize] = normals[*index as usize] + normal;
        }
    }
    normals
        .into_iter()
        .map(|normal| {
            normal
                .normalized()
                .map(Vec3::to_array)
                .ok_or_else(|| AssetError::Gltf("vertex normal generation failed".to_owned()))
        })
        .collect()
}

fn parse_glb(bytes: &[u8]) -> Result<(&[u8], Option<Vec<u8>>), AssetError> {
    if bytes.len() < 12 || bytes.get(0..4) != Some(&GLB_MAGIC[..]) {
        return Err(AssetError::Gltf("invalid GLB header".to_owned()));
    }
    let version = read_u32(bytes, 4)?;
    let declared_length = usize::try_from(read_u32(bytes, 8)?)
        .map_err(|_| AssetError::Gltf("GLB length is too large".to_owned()))?;
    if version != 2 || declared_length != bytes.len() {
        return Err(AssetError::Gltf(
            "GLB must use version 2 and an exact total length".to_owned(),
        ));
    }
    let mut cursor = 12_usize;
    let mut chunk_index = 0_usize;
    let mut json = None;
    let mut binary = None;
    while cursor < bytes.len() {
        if cursor.checked_add(8).is_none_or(|end| end > bytes.len()) {
            return Err(AssetError::Gltf("truncated GLB chunk header".to_owned()));
        }
        let chunk_length = usize::try_from(read_u32(bytes, cursor)?)
            .map_err(|_| AssetError::Gltf("GLB chunk is too large".to_owned()))?;
        let chunk_type = read_u32(bytes, cursor + 4)?;
        cursor += 8;
        if !chunk_length.is_multiple_of(4) {
            return Err(AssetError::Gltf(
                "GLB chunk length must be four-byte aligned".to_owned(),
            ));
        }
        let end = cursor
            .checked_add(chunk_length)
            .ok_or_else(|| AssetError::Gltf("GLB chunk range overflow".to_owned()))?;
        let chunk = bytes
            .get(cursor..end)
            .ok_or_else(|| AssetError::Gltf("truncated GLB chunk".to_owned()))?;
        match chunk_type {
            GLB_JSON_CHUNK if chunk_index == 0 && json.is_none() => json = Some(chunk),
            GLB_BIN_CHUNK if json.is_some() && binary.is_none() => binary = Some(chunk.to_vec()),
            GLB_JSON_CHUNK | GLB_BIN_CHUNK => {
                return Err(AssetError::Gltf(
                    "GLB contains duplicate or out-of-order JSON/BIN chunks".to_owned(),
                ));
            }
            // GLB 2.0 clients must safely skip chunk types they do not know.
            _ => {}
        }
        chunk_index = chunk_index.saturating_add(1);
        cursor = end;
    }
    let json = json.ok_or_else(|| AssetError::Gltf("GLB JSON chunk is missing".to_owned()))?;
    Ok((json, binary))
}

fn decode_data_uri(uri: &str, expected_length: usize) -> Result<Vec<u8>, AssetError> {
    let (metadata, data) = uri
        .split_once(',')
        .ok_or_else(|| AssetError::Gltf("malformed buffer data URI".to_owned()))?;
    if !metadata.ends_with(";base64") {
        return Err(AssetError::Gltf(
            "only base64 data URIs are supported for buffers".to_owned(),
        ));
    }
    let mut output = Vec::with_capacity(expected_length.min(MAX_BUFFER_BYTES));
    let mut accumulator = 0_u32;
    let mut bits = 0_u8;
    for byte in data.bytes() {
        if byte == b'=' {
            break;
        }
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => {
                return Err(AssetError::Gltf(
                    "buffer data URI contains invalid base64".to_owned(),
                ));
            }
        };
        accumulator = (accumulator << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            output.push(((accumulator >> bits) & 0xff) as u8);
            if output.len() > expected_length {
                return Err(AssetError::Gltf(
                    "base64 data URI decodes beyond its declared buffer.byteLength".to_owned(),
                ));
            }
        }
    }
    if output.len() != expected_length {
        return Err(AssetError::Gltf(
            "base64 data URI length does not match its declared buffer.byteLength".to_owned(),
        ));
    }
    Ok(output)
}

fn array_at<'a>(document: &'a Value, pointer: &str) -> Result<&'a Vec<Value>, AssetError> {
    document
        .pointer(pointer)
        .and_then(Value::as_array)
        .ok_or_else(|| AssetError::Gltf(format!("required array {pointer} is missing")))
}

fn usize_at(value: &Value, key: &str) -> Result<usize, AssetError> {
    value
        .get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| AssetError::Gltf(format!("{key} must be a non-negative integer")))?
        .try_into()
        .map_err(|_| AssetError::Gltf(format!("{key} is too large")))
}

fn component_count(kind: &str) -> Result<usize, AssetError> {
    match kind {
        "VEC2" => Ok(2),
        "VEC3" => Ok(3),
        _ => Err(AssetError::Gltf(format!(
            "unsupported attribute accessor type {kind}"
        ))),
    }
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, AssetError> {
    let raw: [u8; 4] = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| AssetError::Gltf("truncated 32-bit field".to_owned()))?
        .try_into()
        .map_err(|_| AssetError::Gltf("invalid 32-bit field".to_owned()))?;
    Ok(u32::from_le_bytes(raw))
}

#[cfg(test)]
mod tests {
    use super::GltfImporter;
    use std::collections::BTreeMap;

    #[test]
    fn imports_gltf_geometry_and_generates_missing_normals() {
        let document = br#"{"asset":{"version":"2.0"},"buffers":[{"uri":"mesh.bin","byteLength":36}],"bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}]}"#;
        let mut buffer = Vec::new();
        for value in [[0.0_f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            for component in value {
                buffer.extend_from_slice(&component.to_le_bytes());
            }
        }
        let external = BTreeMap::from([("mesh.bin".to_owned(), buffer)]);
        let mesh = GltfImporter.import(document, &external).expect("mesh");
        assert_eq!(mesh.vertices().len(), 3);
        assert_eq!(mesh.indices(), &[0, 1, 2]);
        assert_eq!(mesh.vertices()[0].normal, [0.0, 0.0, 1.0]);
    }

    #[test]
    fn imports_embedded_base64_buffer_with_declared_length_bound() {
        let document = br#"{"asset":{"version":"2.0"},"buffers":[{"uri":"data:application/octet-stream;base64,AAAAAAAAAAAAAAAAAACAPwAAAAAAAAAAAAAAAAAAgD8AAAAA","byteLength":36}],"bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}]}"#;
        let mesh = GltfImporter
            .import(document, &BTreeMap::new())
            .expect("embedded mesh");
        assert_eq!(mesh.vertices().len(), 3);
        assert_eq!(mesh.indices(), &[0, 1, 2]);
    }

    #[test]
    fn rejects_non_triangle_primitive_modes() {
        let document = br#"{"asset":{"version":"2.0"},"buffers":[],"bufferViews":[],"accessors":[],"meshes":[{"primitives":[{"mode":1,"attributes":{}}]}]}"#;
        assert!(GltfImporter.import(document, &BTreeMap::new()).is_err());
    }

    #[test]
    fn imports_valid_glb_binary_chunk() {
        let document = br#"{"asset":{"version":"2.0"},"buffers":[{"byteLength":36}],"bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}]}"#;
        let mut json = document.to_vec();
        while !json.len().is_multiple_of(4) {
            json.push(b' ');
        }
        let mut binary = Vec::new();
        for value in [[0.0_f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            for component in value {
                binary.extend_from_slice(&component.to_le_bytes());
            }
        }
        let total_length = 12 + 8 + json.len() + 8 + binary.len();
        let mut glb = Vec::with_capacity(total_length);
        glb.extend_from_slice(b"glTF");
        glb.extend_from_slice(&2_u32.to_le_bytes());
        glb.extend_from_slice(&(total_length as u32).to_le_bytes());
        glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x4E4F_534A_u32.to_le_bytes());
        glb.extend_from_slice(&json);
        glb.extend_from_slice(&(binary.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x004E_4942_u32.to_le_bytes());
        glb.extend_from_slice(&binary);
        let mesh = GltfImporter
            .import(&glb, &BTreeMap::new())
            .expect("GLB mesh");
        assert_eq!(mesh.vertices().len(), 3);
        assert_eq!(mesh.indices(), &[0, 1, 2]);
    }

    #[test]
    fn rejects_glb_with_wrong_total_length() {
        let mut bytes = Vec::from(*b"glTF");
        bytes.extend_from_slice(&2_u32.to_le_bytes());
        bytes.extend_from_slice(&12_u32.to_le_bytes());
        bytes.push(0);
        assert!(GltfImporter.import(&bytes, &BTreeMap::new()).is_err());
    }
}
