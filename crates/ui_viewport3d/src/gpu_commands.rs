//! Validated WGPU command encoding, submission, and completion tracking.

use crate::WgpuContext;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Monotonic identifier and WGPU submission token for one successful submit.
#[derive(Clone, Debug)]
pub struct GpuSubmission {
    serial: u64,
    index: wgpu::SubmissionIndex,
}

impl GpuSubmission {
    pub const fn serial(&self) -> u64 {
        self.serial
    }
}

/// Errors detected before or while managing GPU command submission.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GpuCommandError {
    EmptySubmission,
    SubmissionSerialExhausted,
    BufferMissingCopyDst,
    BufferWriteMisaligned {
        offset: u64,
        size: u64,
    },
    BufferWriteOutOfBounds {
        offset: u64,
        size: u64,
        buffer_size: u64,
    },
    BufferWriteSizeOverflow,
    Poll(String),
}

impl std::fmt::Display for GpuCommandError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptySubmission => {
                write!(formatter, "cannot submit an empty command buffer batch")
            }
            Self::SubmissionSerialExhausted => {
                write!(formatter, "GPU submission serial counter exhausted")
            }
            Self::BufferMissingCopyDst => write!(formatter, "buffer writes require COPY_DST usage"),
            Self::BufferWriteMisaligned { offset, size } => write!(
                formatter,
                "buffer write offset {offset} and size {size} must be aligned to 4 bytes"
            ),
            Self::BufferWriteOutOfBounds {
                offset,
                size,
                buffer_size,
            } => write!(
                formatter,
                "buffer write range {offset}..{} exceeds buffer size {buffer_size}",
                offset.saturating_add(*size)
            ),
            Self::BufferWriteSizeOverflow => write!(
                formatter,
                "buffer write size does not fit in a WGPU address"
            ),
            Self::Poll(message) => write!(formatter, "WGPU device polling failed: {message}"),
        }
    }
}

impl std::error::Error for GpuCommandError {}

/// Cloneable manager for command encoders and a single device queue.
///
/// This manager deliberately does not hide WGPU's render/compute pass APIs.
/// It centralizes command-buffer submission, serials, safe queue writes, and
/// optional completion waits while leaving encoder construction explicit.
pub struct GpuCommandManager {
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    next_submission_serial: AtomicU64,
}

impl GpuCommandManager {
    pub fn new(context: &WgpuContext) -> Self {
        Self {
            device: context.device_handle(),
            queue: context.queue_handle(),
            next_submission_serial: AtomicU64::new(1),
        }
    }

    pub fn device(&self) -> &wgpu::Device {
        self.device.as_ref()
    }

    pub fn queue(&self) -> &wgpu::Queue {
        self.queue.as_ref()
    }

    pub fn create_encoder(&self, label: Option<&str>) -> wgpu::CommandEncoder {
        self.device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label })
    }

    /// Submit one or more finished command buffers and return a serial token.
    pub fn submit(
        &self,
        command_buffers: impl IntoIterator<Item = wgpu::CommandBuffer>,
    ) -> Result<GpuSubmission, GpuCommandError> {
        let command_buffers = command_buffers.into_iter().collect::<Vec<_>>();
        if command_buffers.is_empty() {
            return Err(GpuCommandError::EmptySubmission);
        }

        let serial = self
            .next_submission_serial
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .map_err(|_| GpuCommandError::SubmissionSerialExhausted)?;
        let index = self.queue.submit(command_buffers);
        Ok(GpuSubmission { serial, index })
    }

    /// Queue a checked buffer write. Empty writes are accepted as no-ops.
    pub fn write_buffer(
        &self,
        buffer: &wgpu::Buffer,
        offset: wgpu::BufferAddress,
        bytes: &[u8],
    ) -> Result<(), GpuCommandError> {
        if !buffer.usage().contains(wgpu::BufferUsages::COPY_DST) {
            return Err(GpuCommandError::BufferMissingCopyDst);
        }
        validate_buffer_write(offset, bytes.len(), buffer.size())?;
        if !bytes.is_empty() {
            self.queue.write_buffer(buffer, offset, bytes);
        }
        Ok(())
    }

    /// Perform a non-blocking device poll. The host event loop should schedule
    /// this as appropriate for its platform rather than busy-polling.
    pub fn poll(&self) -> Result<wgpu::PollStatus, GpuCommandError> {
        self.device
            .poll(wgpu::PollType::Poll)
            .map_err(|error| GpuCommandError::Poll(error.to_string()))
    }

    /// Wait for a submission to complete, intended for tests, readback, and
    /// controlled teardown—not for an interactive frame's hot path.
    pub fn wait_for(
        &self,
        submission: &GpuSubmission,
        timeout: Duration,
    ) -> Result<wgpu::PollStatus, GpuCommandError> {
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(submission.index.clone()),
                timeout: Some(timeout),
            })
            .map_err(|error| GpuCommandError::Poll(error.to_string()))
    }

    /// Register a short completion callback for work submitted before this call.
    /// The callback runs when WGPU next processes the completed submission.
    pub fn on_submitted_work_done(&self, callback: impl FnOnce() + Send + 'static) {
        self.queue.on_submitted_work_done(callback);
    }
}

fn validate_buffer_write(
    offset: u64,
    byte_length: usize,
    buffer_size: u64,
) -> Result<(), GpuCommandError> {
    let size = u64::try_from(byte_length).map_err(|_| GpuCommandError::BufferWriteSizeOverflow)?;
    if size == 0 {
        return Ok(());
    }
    let end = offset
        .checked_add(size)
        .ok_or(GpuCommandError::BufferWriteSizeOverflow)?;
    if !offset.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
        || !size.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
    {
        return Err(GpuCommandError::BufferWriteMisaligned { offset, size });
    }
    if end > buffer_size {
        return Err(GpuCommandError::BufferWriteOutOfBounds {
            offset,
            size,
            buffer_size,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{GpuCommandError, validate_buffer_write};

    #[test]
    fn aligned_buffer_write_ranges_are_accepted() {
        assert_eq!(validate_buffer_write(0, 16, 64), Ok(()));
        assert_eq!(validate_buffer_write(8, 8, 64), Ok(()));
        assert_eq!(validate_buffer_write(64, 0, 64), Ok(()));
    }

    #[test]
    fn misaligned_buffer_write_ranges_are_rejected() {
        assert_eq!(
            validate_buffer_write(2, 8, 64),
            Err(GpuCommandError::BufferWriteMisaligned { offset: 2, size: 8 })
        );
        assert_eq!(
            validate_buffer_write(0, 6, 64),
            Err(GpuCommandError::BufferWriteMisaligned { offset: 0, size: 6 })
        );
    }

    #[test]
    fn out_of_bounds_and_overflowing_writes_are_rejected() {
        assert_eq!(
            validate_buffer_write(60, 8, 64),
            Err(GpuCommandError::BufferWriteOutOfBounds {
                offset: 60,
                size: 8,
                buffer_size: 64,
            })
        );
        assert_eq!(
            validate_buffer_write(u64::MAX - 3, 8, u64::MAX),
            Err(GpuCommandError::BufferWriteSizeOverflow)
        );
    }
}
