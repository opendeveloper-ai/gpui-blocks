//! Typed ownership and lookup for WGPU resources.
//!
//! The registry owns `Arc` handles, not GPU memory independently of WGPU.
//! Removing an entry releases the registry's reference; a resource remains
//! alive while any renderer subsystem still holds a cloned handle.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

static NEXT_RESOURCE_ID: AtomicU64 = AtomicU64::new(1);

/// Process-unique identifier for an entry in a `GpuResourceRegistry`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GpuResourceId(u64);

impl GpuResourceId {
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Runtime category of a registered WGPU object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GpuResourceKind {
    Buffer,
    Texture,
    TextureView,
    Sampler,
    BindGroup,
    BindGroupLayout,
    PipelineLayout,
    ShaderModule,
    RenderPipeline,
    ComputePipeline,
    QuerySet,
}

/// Stable, renderer-neutral metadata for a registered resource.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GpuResourceInfo {
    pub id: GpuResourceId,
    pub label: String,
    pub kind: GpuResourceKind,
    /// Exact size is reported for buffers. Texture allocations vary by format,
    /// mip levels, samples, and backend allocation policy, so no estimate is
    /// presented as an exact byte count here.
    pub byte_size: Option<u64>,
}

/// Registry failures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GpuResourceRegistryError {
    EmptyLabel,
    IdExhausted,
    LockPoisoned,
    NotFound(GpuResourceId),
    WrongType {
        id: GpuResourceId,
        expected: GpuResourceKind,
        actual: GpuResourceKind,
    },
}

impl std::fmt::Display for GpuResourceRegistryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyLabel => write!(formatter, "GPU resource labels must not be empty"),
            Self::IdExhausted => write!(formatter, "GPU resource identifier space exhausted"),
            Self::LockPoisoned => write!(formatter, "GPU resource registry lock was poisoned"),
            Self::NotFound(id) => write!(formatter, "GPU resource {} was not found", id.get()),
            Self::WrongType {
                id,
                expected,
                actual,
            } => write!(
                formatter,
                "GPU resource {} is {actual:?}; {expected:?} was requested",
                id.get()
            ),
        }
    }
}

impl std::error::Error for GpuResourceRegistryError {}

enum ResourceValue {
    Buffer(Arc<wgpu::Buffer>),
    Texture(Arc<wgpu::Texture>),
    TextureView(Arc<wgpu::TextureView>),
    Sampler(Arc<wgpu::Sampler>),
    BindGroup(Arc<wgpu::BindGroup>),
    BindGroupLayout(Arc<wgpu::BindGroupLayout>),
    PipelineLayout(Arc<wgpu::PipelineLayout>),
    ShaderModule(Arc<wgpu::ShaderModule>),
    RenderPipeline(Arc<wgpu::RenderPipeline>),
    ComputePipeline(Arc<wgpu::ComputePipeline>),
    QuerySet(Arc<wgpu::QuerySet>),
}

impl ResourceValue {
    fn kind(&self) -> GpuResourceKind {
        match self {
            Self::Buffer(_) => GpuResourceKind::Buffer,
            Self::Texture(_) => GpuResourceKind::Texture,
            Self::TextureView(_) => GpuResourceKind::TextureView,
            Self::Sampler(_) => GpuResourceKind::Sampler,
            Self::BindGroup(_) => GpuResourceKind::BindGroup,
            Self::BindGroupLayout(_) => GpuResourceKind::BindGroupLayout,
            Self::PipelineLayout(_) => GpuResourceKind::PipelineLayout,
            Self::ShaderModule(_) => GpuResourceKind::ShaderModule,
            Self::RenderPipeline(_) => GpuResourceKind::RenderPipeline,
            Self::ComputePipeline(_) => GpuResourceKind::ComputePipeline,
            Self::QuerySet(_) => GpuResourceKind::QuerySet,
        }
    }
}

struct ResourceEntry {
    info: GpuResourceInfo,
    value: ResourceValue,
}

/// Thread-safe owner and lookup table for resources shared by renderer systems.
///
/// A registry does not force GPU synchronization when entries are removed.
/// WGPU handles and command submissions retain their own internal references;
/// callers must still order destruction/reuse according to normal WGPU rules.
#[derive(Default)]
pub struct GpuResourceRegistry {
    entries: RwLock<HashMap<GpuResourceId, ResourceEntry>>,
}

impl GpuResourceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_buffer(
        &self,
        label: impl Into<String>,
        buffer: Arc<wgpu::Buffer>,
    ) -> Result<GpuResourceId, GpuResourceRegistryError> {
        let byte_size = Some(buffer.size());
        self.insert(label.into(), ResourceValue::Buffer(buffer), byte_size)
    }

    pub fn register_texture(
        &self,
        label: impl Into<String>,
        texture: Arc<wgpu::Texture>,
    ) -> Result<GpuResourceId, GpuResourceRegistryError> {
        self.insert(label.into(), ResourceValue::Texture(texture), None)
    }

    pub fn register_texture_view(
        &self,
        label: impl Into<String>,
        view: Arc<wgpu::TextureView>,
    ) -> Result<GpuResourceId, GpuResourceRegistryError> {
        self.insert(label.into(), ResourceValue::TextureView(view), None)
    }

    pub fn register_sampler(
        &self,
        label: impl Into<String>,
        sampler: Arc<wgpu::Sampler>,
    ) -> Result<GpuResourceId, GpuResourceRegistryError> {
        self.insert(label.into(), ResourceValue::Sampler(sampler), None)
    }

    pub fn register_bind_group(
        &self,
        label: impl Into<String>,
        bind_group: Arc<wgpu::BindGroup>,
    ) -> Result<GpuResourceId, GpuResourceRegistryError> {
        self.insert(label.into(), ResourceValue::BindGroup(bind_group), None)
    }

    pub fn register_bind_group_layout(
        &self,
        label: impl Into<String>,
        layout: Arc<wgpu::BindGroupLayout>,
    ) -> Result<GpuResourceId, GpuResourceRegistryError> {
        self.insert(label.into(), ResourceValue::BindGroupLayout(layout), None)
    }

    pub fn register_pipeline_layout(
        &self,
        label: impl Into<String>,
        layout: Arc<wgpu::PipelineLayout>,
    ) -> Result<GpuResourceId, GpuResourceRegistryError> {
        self.insert(label.into(), ResourceValue::PipelineLayout(layout), None)
    }

    pub fn register_shader_module(
        &self,
        label: impl Into<String>,
        shader: Arc<wgpu::ShaderModule>,
    ) -> Result<GpuResourceId, GpuResourceRegistryError> {
        self.insert(label.into(), ResourceValue::ShaderModule(shader), None)
    }

    pub fn register_render_pipeline(
        &self,
        label: impl Into<String>,
        pipeline: Arc<wgpu::RenderPipeline>,
    ) -> Result<GpuResourceId, GpuResourceRegistryError> {
        self.insert(label.into(), ResourceValue::RenderPipeline(pipeline), None)
    }

    pub fn register_compute_pipeline(
        &self,
        label: impl Into<String>,
        pipeline: Arc<wgpu::ComputePipeline>,
    ) -> Result<GpuResourceId, GpuResourceRegistryError> {
        self.insert(label.into(), ResourceValue::ComputePipeline(pipeline), None)
    }

    pub fn register_query_set(
        &self,
        label: impl Into<String>,
        query_set: Arc<wgpu::QuerySet>,
    ) -> Result<GpuResourceId, GpuResourceRegistryError> {
        self.insert(label.into(), ResourceValue::QuerySet(query_set), None)
    }

    pub fn get_buffer(
        &self,
        id: GpuResourceId,
    ) -> Result<Arc<wgpu::Buffer>, GpuResourceRegistryError> {
        self.get_typed(id, GpuResourceKind::Buffer, |value| match value {
            ResourceValue::Buffer(resource) => Some(Arc::clone(resource)),
            _ => None,
        })
    }

    pub fn get_texture(
        &self,
        id: GpuResourceId,
    ) -> Result<Arc<wgpu::Texture>, GpuResourceRegistryError> {
        self.get_typed(id, GpuResourceKind::Texture, |value| match value {
            ResourceValue::Texture(resource) => Some(Arc::clone(resource)),
            _ => None,
        })
    }

    pub fn get_texture_view(
        &self,
        id: GpuResourceId,
    ) -> Result<Arc<wgpu::TextureView>, GpuResourceRegistryError> {
        self.get_typed(id, GpuResourceKind::TextureView, |value| match value {
            ResourceValue::TextureView(resource) => Some(Arc::clone(resource)),
            _ => None,
        })
    }

    pub fn get_sampler(
        &self,
        id: GpuResourceId,
    ) -> Result<Arc<wgpu::Sampler>, GpuResourceRegistryError> {
        self.get_typed(id, GpuResourceKind::Sampler, |value| match value {
            ResourceValue::Sampler(resource) => Some(Arc::clone(resource)),
            _ => None,
        })
    }

    pub fn get_bind_group(
        &self,
        id: GpuResourceId,
    ) -> Result<Arc<wgpu::BindGroup>, GpuResourceRegistryError> {
        self.get_typed(id, GpuResourceKind::BindGroup, |value| match value {
            ResourceValue::BindGroup(resource) => Some(Arc::clone(resource)),
            _ => None,
        })
    }

    pub fn get_bind_group_layout(
        &self,
        id: GpuResourceId,
    ) -> Result<Arc<wgpu::BindGroupLayout>, GpuResourceRegistryError> {
        self.get_typed(id, GpuResourceKind::BindGroupLayout, |value| match value {
            ResourceValue::BindGroupLayout(resource) => Some(Arc::clone(resource)),
            _ => None,
        })
    }

    pub fn get_pipeline_layout(
        &self,
        id: GpuResourceId,
    ) -> Result<Arc<wgpu::PipelineLayout>, GpuResourceRegistryError> {
        self.get_typed(id, GpuResourceKind::PipelineLayout, |value| match value {
            ResourceValue::PipelineLayout(resource) => Some(Arc::clone(resource)),
            _ => None,
        })
    }

    pub fn get_shader_module(
        &self,
        id: GpuResourceId,
    ) -> Result<Arc<wgpu::ShaderModule>, GpuResourceRegistryError> {
        self.get_typed(id, GpuResourceKind::ShaderModule, |value| match value {
            ResourceValue::ShaderModule(resource) => Some(Arc::clone(resource)),
            _ => None,
        })
    }

    pub fn get_render_pipeline(
        &self,
        id: GpuResourceId,
    ) -> Result<Arc<wgpu::RenderPipeline>, GpuResourceRegistryError> {
        self.get_typed(id, GpuResourceKind::RenderPipeline, |value| match value {
            ResourceValue::RenderPipeline(resource) => Some(Arc::clone(resource)),
            _ => None,
        })
    }

    pub fn get_compute_pipeline(
        &self,
        id: GpuResourceId,
    ) -> Result<Arc<wgpu::ComputePipeline>, GpuResourceRegistryError> {
        self.get_typed(id, GpuResourceKind::ComputePipeline, |value| match value {
            ResourceValue::ComputePipeline(resource) => Some(Arc::clone(resource)),
            _ => None,
        })
    }

    pub fn get_query_set(
        &self,
        id: GpuResourceId,
    ) -> Result<Arc<wgpu::QuerySet>, GpuResourceRegistryError> {
        self.get_typed(id, GpuResourceKind::QuerySet, |value| match value {
            ResourceValue::QuerySet(resource) => Some(Arc::clone(resource)),
            _ => None,
        })
    }

    pub fn info(&self, id: GpuResourceId) -> Result<GpuResourceInfo, GpuResourceRegistryError> {
        let entries = self
            .entries
            .read()
            .map_err(|_| GpuResourceRegistryError::LockPoisoned)?;
        entries
            .get(&id)
            .map(|entry| entry.info.clone())
            .ok_or(GpuResourceRegistryError::NotFound(id))
    }

    /// Return deterministic metadata sorted by resource identifier.
    pub fn snapshot(&self) -> Result<Vec<GpuResourceInfo>, GpuResourceRegistryError> {
        let entries = self
            .entries
            .read()
            .map_err(|_| GpuResourceRegistryError::LockPoisoned)?;
        let mut snapshot = entries
            .values()
            .map(|entry| entry.info.clone())
            .collect::<Vec<_>>();
        snapshot.sort_by_key(|info| info.id);
        Ok(snapshot)
    }

    /// Remove the registry's strong reference. Existing external `Arc` handles
    /// remain valid and keep the WGPU object alive until their own drop.
    pub fn remove(
        &self,
        id: GpuResourceId,
    ) -> Result<Option<GpuResourceInfo>, GpuResourceRegistryError> {
        let mut entries = self
            .entries
            .write()
            .map_err(|_| GpuResourceRegistryError::LockPoisoned)?;
        Ok(entries.remove(&id).map(|entry| entry.info))
    }

    pub fn clear(&self) -> Result<usize, GpuResourceRegistryError> {
        let mut entries = self
            .entries
            .write()
            .map_err(|_| GpuResourceRegistryError::LockPoisoned)?;
        let removed = entries.len();
        entries.clear();
        Ok(removed)
    }

    pub fn len(&self) -> Result<usize, GpuResourceRegistryError> {
        self.entries
            .read()
            .map(|entries| entries.len())
            .map_err(|_| GpuResourceRegistryError::LockPoisoned)
    }

    pub fn is_empty(&self) -> Result<bool, GpuResourceRegistryError> {
        self.len().map(|length| length == 0)
    }

    fn insert(
        &self,
        label: String,
        value: ResourceValue,
        byte_size: Option<u64>,
    ) -> Result<GpuResourceId, GpuResourceRegistryError> {
        let label = validate_label(label)?;
        let id = NEXT_RESOURCE_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .map(GpuResourceId)
            .map_err(|_| GpuResourceRegistryError::IdExhausted)?;
        let kind = value.kind();
        let info = GpuResourceInfo {
            id,
            label,
            kind,
            byte_size,
        };
        let mut entries = self
            .entries
            .write()
            .map_err(|_| GpuResourceRegistryError::LockPoisoned)?;
        entries.insert(id, ResourceEntry { info, value });
        Ok(id)
    }

    fn get_typed<T>(
        &self,
        id: GpuResourceId,
        expected: GpuResourceKind,
        extract: impl FnOnce(&ResourceValue) -> Option<T>,
    ) -> Result<T, GpuResourceRegistryError> {
        let entries = self
            .entries
            .read()
            .map_err(|_| GpuResourceRegistryError::LockPoisoned)?;
        let entry = entries
            .get(&id)
            .ok_or(GpuResourceRegistryError::NotFound(id))?;
        extract(&entry.value).ok_or(GpuResourceRegistryError::WrongType {
            id,
            expected,
            actual: entry.info.kind,
        })
    }
}

fn validate_label(label: String) -> Result<String, GpuResourceRegistryError> {
    if label.trim().is_empty() {
        Err(GpuResourceRegistryError::EmptyLabel)
    } else {
        Ok(label)
    }
}

#[cfg(test)]
mod tests {
    use super::{GpuResourceRegistry, GpuResourceRegistryError, validate_label};

    #[test]
    fn new_registry_is_empty_and_can_be_snapshotted() {
        let registry = GpuResourceRegistry::new();
        assert!(
            registry
                .is_empty()
                .expect("registry lock should be healthy")
        );
        assert!(
            registry
                .snapshot()
                .expect("snapshot should succeed")
                .is_empty()
        );
        assert_eq!(registry.clear().expect("clear should succeed"), 0);
    }

    #[test]
    fn empty_labels_are_rejected_before_registration() {
        assert_eq!(
            validate_label(String::from("  ")),
            Err(GpuResourceRegistryError::EmptyLabel)
        );
        assert_eq!(
            validate_label(String::from("viewport color")),
            Ok(String::from("viewport color"))
        );
    }
}
