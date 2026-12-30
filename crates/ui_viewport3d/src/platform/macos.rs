use super::{NativeInteropAvailability, NativeInteropPlan, NativeInteropStatus};

/// IOSurface-backed Metal texture interop contract.
///
/// Planned import sequence:
/// 1. Allocate or receive an IOSurface with a fixed pixel format, dimensions,
///    plane index, and row stride.
/// 2. Create an `MTLTexture` from that IOSurface and plane using the same
///    `MTLDevice` that backs the selected wgpu adapter.
/// 3. Wrap the Metal texture with `wgpu_hal::metal::Device::texture_from_raw`.
/// 4. Adopt it with `wgpu::Device::create_texture_from_hal::<wgpu::hal::api::Metal>`.
/// 5. Keep the IOSurface and MTLTexture alive until wgpu drops its wrapper and
///    the producer has observed the completion fence for the last consumer use.
///
/// Synchronization ordering:
/// producer writes -> producer signals shared event -> wgpu queue waits ->
/// wgpu submits sampling/rendering -> command-buffer completion signals event ->
/// producer may reuse the IOSurface. If a shared event cannot be used, retain
/// the producer resource until the wgpu submission-completion callback fires.
pub const PLAN: NativeInteropPlan = NativeInteropPlan {
    platform: "macOS / Metal",
    resource: "IOSurface-backed MTLTexture",
    import_path: "IOSurface -> MTLDevice::newTextureWithDescriptor_iosurface_plane -> unsafe wgpu_hal::metal::Device::texture_from_raw -> unsafe wgpu::Device::create_texture_from_hal::<wgpu::hal::api::Metal>(hal_texture, descriptor, initial_state)",
    producer_to_consumer_sync: "producer completion/shared-event signal before wgpu queue access",
    consumer_to_producer_sync: "MTLSharedEvent value or wgpu command-buffer completion before IOSurface reuse",
    unsafe_invariants: &[
        "The MTLTexture must belong to the same MTLDevice as the wgpu Metal adapter, and the HAL device handle must come from that exact wgpu Device.",
        "The imported HAL texture must be created respecting the exact wgpu TextureDescriptor and initialized in the declared initial state.",
        "Pixel format, texture type, dimensions, array length, mip count, and plane must match the wgpu TextureDescriptor.",
        "The IOSurface and MTLTexture must outlive every wgpu use; the HAL drop callback is a lifetime notification, not permission to reuse early.",
        "No producer may write while a wgpu command buffer samples or renders to the IOSurface plane.",
        "Every cross-API ownership transfer must be ordered by an event or completion callback; CPU timing assumptions are insufficient.",
    ],
};

pub const fn availability() -> NativeInteropAvailability {
    NativeInteropAvailability {
        status: NativeInteropStatus::ScaffoldOnly,
        plan: PLAN,
    }
}
