use super::{NativeInteropAvailability, NativeInteropPlan, NativeInteropStatus};

/// Vulkan external-memory / DMA-BUF interop contract.
///
/// Important distinction: `VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_FD_BIT` and
/// `VK_EXTERNAL_MEMORY_HANDLE_TYPE_DMA_BUF_BIT_EXT` are different handle
/// types. wgpu-hal 30.0.1 exposes `vulkan::Device::texture_from_dmabuf_fd`,
/// which is specifically the DMA-BUF path and requires a valid DRM modifier,
/// stride, and offset. A generic OPAQUE_FD importer needs additional raw Vulkan
/// memory-allocation/import code and is not represented as that DMA-BUF call.
///
/// Planned DMA-BUF import sequence:
/// 1. Query format/tiling support for external DMA-BUF memory and the DRM
///    modifier before allocating or importing the image.
/// 2. Receive an owned DMA-BUF fd plus the exact DRM modifier, stride, and
///    offset; transfer ownership exactly once to `texture_from_dmabuf_fd`.
/// 3. Require `VULKAN_EXTERNAL_MEMORY_DMA_BUF` and the matching Vulkan external
///    memory / image DRM modifier extensions.
/// 4. Perform queue-family ownership transfers to/from
///    `VK_QUEUE_FAMILY_EXTERNAL` (or `VK_QUEUE_FAMILY_FOREIGN_EXT` where the
///    foreign producer requires it).
///
/// Synchronization ordering:
/// producer signals an exportable semaphore -> import/wait before consumer
/// access -> wgpu submits use -> signal completion semaphore -> producer waits
/// before reuse. Use timeline values monotonically; never rely on CPU polling
/// alone to infer GPU completion.
pub const PLAN: NativeInteropPlan = NativeInteropPlan {
    platform: "Linux / Vulkan",
    resource: "DMA-BUF-backed VkImage with explicit DRM modifier metadata",
    import_path: "unsafe wgpu::Device::as_hal::<Vulkan>() -> wgpu_hal::vulkan::Device::texture_from_dmabuf_fd(OwnedFd, TextureDescriptor, drm_modifier, stride, offset) -> unsafe wgpu::Device::create_texture_from_hal::<Vulkan>(hal_texture, descriptor, initial_state)",
    producer_to_consumer_sync: "external semaphore wait plus VK_QUEUE_FAMILY_EXTERNAL/FOREIGN ownership acquire before wgpu use",
    consumer_to_producer_sync: "timeline semaphore signal plus matching queue-family ownership release before producer reuse",
    unsafe_invariants: &[
        "The fd must describe a single-plane DMA-BUF compatible with the imported format and extent.",
        "DRM modifier, stride, offset, and plane layout must match the actual allocation; guesses are invalid.",
        "The OwnedFd must be valid and match the descriptor; on success Vulkan takes ownership and on failure the fd is closed.",
        "The HAL texture must be created through the same wgpu Device's internal Vulkan device before create_texture_from_hal is called.",
        "The wrapped texture descriptor and initial Vulkan image layout must exactly match the allocation and first wgpu usage.",
        "VULKAN_EXTERNAL_MEMORY_DMA_BUF and the exact external-memory/modifier extensions must be enabled on the selected device.",
        "Queue-family ownership and external semaphore ordering must be paired on every handoff; timeline values must be monotonic.",
        "Generic OPAQUE_FD memory imports must use their own Vulkan import path and must not be mislabeled as DMA-BUF.",
    ],
};

pub const fn availability() -> NativeInteropAvailability {
    NativeInteropAvailability {
        status: NativeInteropStatus::ScaffoldOnly,
        plan: PLAN,
    }
}
