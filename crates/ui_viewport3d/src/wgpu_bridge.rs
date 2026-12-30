use crate::{
    BridgeError, CpuFrameSnapshot, CpuStagingBridge, Extent2D, FrameFormat, PixelFrame,
    SurfaceBridge,
};
use std::marker::PhantomData;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;
use ui_core::{GpuSignal, GpuSignalSubscription};

/// Keeps a GPU signal subscription alive for as long as the GPU buffer binding
/// is mounted. Dropping this value unsubscribes the write callback.
pub struct GpuBufferBinding<T>
where
    T: bytemuck::Pod + Send + Sync + 'static,
{
    _subscription: GpuSignalSubscription<T>,
    active: Arc<AtomicBool>,
    write_order: Arc<Mutex<()>>,
    _marker: PhantomData<fn() -> T>,
}

impl<T> Drop for GpuBufferBinding<T>
where
    T: bytemuck::Pod + Send + Sync + 'static,
{
    fn drop(&mut self) {
        // Wait for any callback already writing to finish, then prevent a
        // callback that was snapshotted before unsubscribe from writing after
        // this binding has been dropped.
        let _order = self
            .write_order
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.active.store(false, Ordering::Release);
    }
}

/// Failure to bind a POD signal to a wgpu buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GpuSignalBindingError {
    SignalAlreadyDead,
    ZeroSizedPayload,
    OffsetOverflow,
    BufferTooSmall { required: u64, actual: u64 },
    BufferMissingCopyDst,
    WgpuWriteAlignment,
}

impl std::fmt::Display for GpuSignalBindingError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SignalAlreadyDead => write!(formatter, "GPU signal is no longer alive"),
            Self::ZeroSizedPayload => write!(
                formatter,
                "zero-sized POD values cannot be written to a GPU buffer"
            ),
            Self::OffsetOverflow => write!(formatter, "GPU buffer offset overflowed"),
            Self::BufferTooSmall { required, actual } => write!(
                formatter,
                "GPU buffer is {actual} bytes; {required} bytes are required"
            ),
            Self::BufferMissingCopyDst => {
                write!(formatter, "GPU buffer must include COPY_DST usage")
            }
            Self::WgpuWriteAlignment => write!(
                formatter,
                "wgpu queue writes require a 4-byte-aligned offset and payload size"
            ),
        }
    }
}

impl std::error::Error for GpuSignalBindingError {}

/// Bind a `GpuSignal<T>` directly to a GPU buffer using `Queue::write_buffer`.
///
/// No UI `Signal` is created and no UI invalidation/layout notification is
/// emitted. The callback is serialized with the initial snapshot so a racing
/// write cannot be overwritten by a stale initial value. Keep the returned
/// binding alive for the lifetime of the rendered resource.
pub fn bind_gpu_signal_to_buffer<T>(
    signal: GpuSignal<T>,
    queue: Arc<wgpu::Queue>,
    buffer: Arc<wgpu::Buffer>,
    offset: wgpu::BufferAddress,
) -> Result<GpuBufferBinding<T>, GpuSignalBindingError>
where
    T: bytemuck::Pod + Send + Sync + 'static,
{
    let payload_size = std::mem::size_of::<T>() as u64;
    if payload_size == 0 {
        return Err(GpuSignalBindingError::ZeroSizedPayload);
    }
    let required = offset
        .checked_add(payload_size)
        .ok_or(GpuSignalBindingError::OffsetOverflow)?;

    if required > buffer.size() {
        return Err(GpuSignalBindingError::BufferTooSmall {
            required,
            actual: buffer.size(),
        });
    }
    if !buffer.usage().contains(wgpu::BufferUsages::COPY_DST) {
        return Err(GpuSignalBindingError::BufferMissingCopyDst);
    }
    if !offset.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
        || !payload_size.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
    {
        return Err(GpuSignalBindingError::WgpuWriteAlignment);
    }

    let write_order = Arc::new(Mutex::new(()));
    let active = Arc::new(AtomicBool::new(true));
    let callback_order = Arc::clone(&write_order);
    let callback_active = Arc::clone(&active);
    let callback_queue = Arc::clone(&queue);
    let callback_buffer = Arc::clone(&buffer);
    let callback_signal = signal;

    let subscription = signal
        .subscribe(move |_notified_value| {
            let _order = callback_order
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !callback_active.load(Ordering::Acquire) {
                return;
            }

            // Re-read the latest value under the write-order lock. GpuSignal
            // invokes callbacks after releasing its arena lock, so concurrent
            // setters can otherwise enter these callbacks out of commit order.
            // Reading here makes every serialized write publish the newest
            // committed value rather than a stale callback argument.
            if let Some(value) = callback_signal.try_get() {
                callback_queue.write_buffer(&callback_buffer, offset, bytemuck::bytes_of(&value));
            }
        })
        .ok_or(GpuSignalBindingError::SignalAlreadyDead)?;

    // Serialize the initial write with all callbacks. If a signal update races
    // this snapshot, its callback either runs before the snapshot (which then
    // observes the new value) or after the snapshot (and overwrites it).
    {
        let _order = write_order
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let value = signal
            .try_get()
            .ok_or(GpuSignalBindingError::SignalAlreadyDead)?;
        queue.write_buffer(&buffer, offset, bytemuck::bytes_of(&value));
    }

    Ok(GpuBufferBinding {
        _subscription: subscription,
        active,
        write_order,
        _marker: PhantomData,
    })
}

/// Two-buffer GPU-to-CPU readback ring.
///
/// Each read submits a texture-to-buffer copy into the next MAP_READ slot,
/// waits for that submission, strips the required 256-byte row padding, and
/// returns a tightly-packed CPU snapshot. This is intentionally a blocking
/// fallback for headless/unsupported-driver paths; the interactive desktop
/// renderer should later use non-blocking readback scheduling.
pub struct WgpuTextureReadback {
    extent: Extent2D,
    format: FrameFormat,
    tight_bytes_per_row: u32,
    padded_bytes_per_row: u32,
    buffers: [wgpu::Buffer; 2],
    next_buffer: usize,
    next_sequence: u64,
}

impl WgpuTextureReadback {
    pub fn new(
        device: &wgpu::Device,
        extent: Extent2D,
        format: FrameFormat,
    ) -> Result<Self, BridgeError> {
        let extent = extent.validate()?;
        let tight = extent
            .width
            .checked_mul(format.bytes_per_pixel() as u32)
            .ok_or(BridgeError::DimensionOverflow)?;
        let padded = align_up(tight, wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            .ok_or(BridgeError::DimensionOverflow)?;
        let buffer_size = (padded as u64)
            .checked_mul(extent.height as u64)
            .ok_or(BridgeError::DimensionOverflow)?;

        let descriptor = wgpu::BufferDescriptor {
            label: Some("gpui-blocks CPU readback slot"),
            size: buffer_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        };

        Ok(Self {
            extent,
            format,
            tight_bytes_per_row: tight,
            padded_bytes_per_row: padded,
            buffers: [
                device.create_buffer(&descriptor),
                device.create_buffer(&descriptor),
            ],
            next_buffer: 0,
            next_sequence: 1,
        })
    }

    pub fn read_texture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        texture: &wgpu::Texture,
        timeout: Duration,
    ) -> Result<CpuFrameSnapshot, BridgeError> {
        let actual_extent = Extent2D::new(texture.width(), texture.height());
        if actual_extent != self.extent {
            return Err(BridgeError::TextureExtentMismatch {
                expected: self.extent,
                actual: actual_extent,
            });
        }

        let actual_format = match texture.format() {
            wgpu::TextureFormat::Rgba8Unorm => FrameFormat::Rgba8Unorm,
            wgpu::TextureFormat::Bgra8Unorm => FrameFormat::Bgra8Unorm,
            _ => return Err(BridgeError::UnsupportedBytesPerPixel),
        };
        if actual_format != self.format {
            return Err(BridgeError::TextureFormatMismatch {
                expected: self.format,
                actual: actual_format,
            });
        }
        if !texture.usage().contains(wgpu::TextureUsages::COPY_SRC) {
            return Err(BridgeError::TextureUsageMissing("COPY_SRC"));
        }

        let buffer_index = self.next_buffer;
        let readback_buffer = &self.buffers[buffer_index];
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("gpui-blocks texture readback encoder"),
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: readback_buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.padded_bytes_per_row),
                    rows_per_image: Some(self.extent.height),
                },
            },
            wgpu::Extent3d {
                width: self.extent.width,
                height: self.extent.height,
                depth_or_array_layers: 1,
            },
        );

        let submission = queue.submit(std::iter::once(encoder.finish()));
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        readback_buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = sender.send(result);
            });

        if let Err(error) = device.poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(timeout),
        }) {
            // Cancel a mapping that may still be pending so this ring slot can
            // be reused after the caller handles the timeout/device error.
            readback_buffer.unmap();
            return Err(BridgeError::ReadbackPoll(error.to_string()));
        }

        let map_result = match receiver.recv_timeout(timeout) {
            Ok(result) => result,
            Err(_) => {
                readback_buffer.unmap();
                return Err(BridgeError::ReadbackCallbackDisconnected);
            }
        };
        if let Err(error) = map_result {
            readback_buffer.unmap();
            return Err(BridgeError::ReadbackMap(format!("{error:?}")));
        }

        let mapped = match readback_buffer.slice(..).get_mapped_range() {
            Ok(mapped) => mapped,
            Err(error) => {
                readback_buffer.unmap();
                return Err(BridgeError::ReadbackMap(error.to_string()));
            }
        };
        let copy_result = (|| {
            let output_len = (self.tight_bytes_per_row as usize)
                .checked_mul(self.extent.height as usize)
                .ok_or(BridgeError::DimensionOverflow)?;
            let mut output = vec![0_u8; output_len];
            for row in 0..self.extent.height as usize {
                let src_start = row * self.padded_bytes_per_row as usize;
                let dst_start = row * self.tight_bytes_per_row as usize;
                let row_len = self.tight_bytes_per_row as usize;
                output[dst_start..dst_start + row_len]
                    .copy_from_slice(&mapped[src_start..src_start + row_len]);
            }
            Ok::<Vec<u8>, BridgeError>(output)
        })();
        drop(mapped);
        readback_buffer.unmap();
        let output = copy_result?;

        let sequence = self.next_sequence;
        self.next_sequence = self
            .next_sequence
            .checked_add(1)
            .ok_or(BridgeError::SequenceExhausted)?;
        self.next_buffer = 1 - self.next_buffer;

        Ok(CpuFrameSnapshot {
            metadata: crate::FrameMetadata {
                sequence,
                extent: self.extent,
                format: self.format,
                bytes_per_row: self.tight_bytes_per_row as usize,
            },
            bytes: output,
        })
    }

    pub fn read_texture_into_staging(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        texture: &wgpu::Texture,
        staging: &CpuStagingBridge,
        timeout: Duration,
    ) -> Result<crate::FrameMetadata, BridgeError> {
        if staging.extent() != self.extent {
            return Err(BridgeError::TextureExtentMismatch {
                expected: staging.extent(),
                actual: self.extent,
            });
        }
        if staging.format() != self.format {
            return Err(BridgeError::TextureFormatMismatch {
                expected: staging.format(),
                actual: self.format,
            });
        }
        let snapshot = self.read_texture(device, queue, texture, timeout)?;
        staging.publish(PixelFrame {
            extent: snapshot.metadata.extent,
            format: snapshot.metadata.format,
            bytes_per_row: snapshot.metadata.bytes_per_row,
            bytes: &snapshot.bytes,
        })
    }
}

/// Upload the latest staged CPU frame to a wgpu texture with `Queue::write_texture`.
///
/// The destination must have `COPY_DST` usage and match the bridge's exact
/// extent and linear 8-bit format. `Queue::write_texture` permits tightly
/// packed rows; unlike encoder buffer copies, this path does not require
/// 256-byte row alignment.
pub fn upload_latest_to_wgpu(
    staging: &CpuStagingBridge,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
) -> Result<Option<crate::FrameMetadata>, BridgeError> {
    let snapshot = match staging.snapshot_latest()? {
        Some(snapshot) => snapshot,
        None => return Ok(None),
    };

    let actual_extent = Extent2D::new(texture.width(), texture.height());
    if actual_extent != snapshot.metadata.extent {
        return Err(BridgeError::TextureExtentMismatch {
            expected: snapshot.metadata.extent,
            actual: actual_extent,
        });
    }
    let expected_format = match snapshot.metadata.format {
        FrameFormat::Rgba8Unorm => wgpu::TextureFormat::Rgba8Unorm,
        FrameFormat::Bgra8Unorm => wgpu::TextureFormat::Bgra8Unorm,
    };
    if texture.format() != expected_format {
        let actual = match texture.format() {
            wgpu::TextureFormat::Rgba8Unorm => FrameFormat::Rgba8Unorm,
            wgpu::TextureFormat::Bgra8Unorm => FrameFormat::Bgra8Unorm,
            _ => return Err(BridgeError::UnsupportedBytesPerPixel),
        };
        return Err(BridgeError::TextureFormatMismatch {
            expected: snapshot.metadata.format,
            actual,
        });
    }
    if !texture.usage().contains(wgpu::TextureUsages::COPY_DST) {
        return Err(BridgeError::TextureUsageMissing("COPY_DST"));
    }

    let bytes_per_row = u32::try_from(snapshot.metadata.bytes_per_row)
        .map_err(|_| BridgeError::DimensionOverflow)?;

    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &snapshot.bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(bytes_per_row),
            rows_per_image: Some(snapshot.metadata.extent.height),
        },
        wgpu::Extent3d {
            width: snapshot.metadata.extent.width,
            height: snapshot.metadata.extent.height,
            depth_or_array_layers: 1,
        },
    );

    Ok(Some(snapshot.metadata))
}

fn align_up(value: u32, alignment: u32) -> Option<u32> {
    let mask = alignment.checked_sub(1)?;
    value.checked_add(mask).map(|value| value & !mask)
}

#[cfg(test)]
mod tests {
    use super::align_up;

    #[test]
    fn readback_row_pitch_uses_copy_alignment() {
        assert_eq!(align_up(4, 256), Some(256));
        assert_eq!(align_up(256, 256), Some(256));
        assert_eq!(align_up(257, 256), Some(512));
    }

    #[test]
    fn readback_row_pitch_detects_overflow() {
        assert_eq!(align_up(u32::MAX, 256), None);
    }
}
