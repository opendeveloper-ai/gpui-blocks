use super::{NativeInteropAvailability, NativeInteropPlan, NativeInteropStatus};

/// D3D12 shared-resource and fence interop contract.
///
/// Planned import sequence:
/// 1. Producer creates a texture with `D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS`
///    when supported by the required usage and format.
/// 2. Producer creates an NT shared handle with `ID3D12Device::CreateSharedHandle`.
/// 3. The consumer opens the handle on the same physical adapter with
///    `ID3D12Device::OpenSharedHandle`.
/// 4. Wrap the `ID3D12Resource` using `wgpu_hal::dx12::Device::texture_from_raw`
///    and adopt it with `wgpu::Device::create_texture_from_hal::<wgpu::hal::api::Dx12>`.
/// 5. Coordinate both command queues through a shared `ID3D12Fence`.
///
/// Synchronization ordering:
/// producer queue writes resource -> producer queue signals fence value N ->
/// consumer queue waits for N -> wgpu consumer commands execute -> consumer
/// queue signals N+1 -> producer waits for N+1 before reusing the resource.
/// Resource state transitions and queue ownership remain explicit; the
/// simultaneous-access flag does not remove the need for synchronization.
pub const PLAN: NativeInteropPlan = NativeInteropPlan {
    platform: "Windows / Direct3D 12",
    resource: "ID3D12Resource shared through an NT handle",
    import_path: "CreateSharedHandle -> OpenSharedHandle -> unsafe wgpu_hal::dx12::Device::texture_from_raw(resource, format, dimension, size, mip_count, sample_count, drop_callback) -> unsafe wgpu::Device::create_texture_from_hal::<wgpu::hal::api::Dx12>(hal_texture, descriptor, initial_state)",
    producer_to_consumer_sync: "producer ID3D12CommandQueue::Signal(shared_fence, N) then consumer queue Wait(shared_fence, N)",
    consumer_to_producer_sync: "consumer queue Signal(shared_fence, N+1) then producer queue Wait(shared_fence, N+1)",
    unsafe_invariants: &[
        "The ID3D12Resource must be created on the same physical adapter and the HAL device handle must come from the exact wgpu Device that will wrap it.",
        "The imported HAL texture must match the TextureDescriptor and the actual D3D12 resource state at first wgpu use.",
        "The shared handle must be a valid NT handle with access rights sufficient for OpenSharedHandle and must be closed exactly once.",
        "The D3D12 resource dimensions, format, mip count, sample count, and resource flags must agree with the HAL texture descriptor.",
        "The resource must remain alive until wgpu's HAL drop notification and the final shared-fence value have completed.",
        "Queue waits/signals and resource barriers must establish a happens-before edge for every producer/consumer handoff.",
    ],
};

pub const fn availability() -> NativeInteropAvailability {
    NativeInteropAvailability {
        status: NativeInteropStatus::ScaffoldOnly,
        plan: PLAN,
    }
}
