use gpui_kit::RenderImage;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use ui_viewport3d::{CpuFrameSnapshot, FrameFormat};

static NEXT_LISTENER_ID: AtomicU64 = AtomicU64::new(1);

type FrameListener = Arc<dyn Fn() + Send + Sync + 'static>;

#[derive(Default)]
struct FrameStreamState {
    sequence: u64,
    latest: Option<Arc<RenderImage>>,
    listeners: HashMap<u64, FrameListener>,
}

#[derive(Default)]
struct FrameStreamInner {
    state: Mutex<FrameStreamState>,
}

/// A thread-safe latest-frame channel that presents WGPU readback frames
/// through GPUI's own image compositor.
///
/// The current pinned GPUI renderer does not expose a portable public API for
/// importing an externally-owned WGPU texture into its compositor. This
/// bridge therefore converts a completed CPU readback snapshot into a GPUI
/// `RenderImage`. It is a correct integration/fallback path, not a zero-copy
/// or 60-FPS transport guarantee.
#[derive(Clone, Default)]
pub struct ViewportFrameStream {
    inner: Arc<FrameStreamInner>,
}

impl std::fmt::Debug for ViewportFrameStream {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ViewportFrameStream")
            .field("latest_sequence", &self.latest_sequence())
            .finish()
    }
}

/// A failure to convert a CPU readback snapshot into a GPUI image frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ViewportFrameError {
    ZeroSizedExtent,
    DimensionOverflow,
    InvalidRowStride { expected: usize, actual: usize },
    PixelBufferTooShort { expected: usize, actual: usize },
    SequenceExhausted,
}

impl std::fmt::Display for ViewportFrameError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ZeroSizedExtent => write!(formatter, "viewport frame extent must be non-zero"),
            Self::DimensionOverflow => write!(formatter, "viewport frame size overflowed"),
            Self::InvalidRowStride { expected, actual } => write!(
                formatter,
                "viewport frame row stride is {actual}; tightly packed rows require {expected} bytes"
            ),
            Self::PixelBufferTooShort { expected, actual } => write!(
                formatter,
                "viewport frame buffer has {actual} bytes; at least {expected} are required"
            ),
            Self::SequenceExhausted => write!(formatter, "viewport frame sequence exhausted"),
        }
    }
}

impl std::error::Error for ViewportFrameError {}

/// Retained subscription to frame publication notifications.
/// Dropping it disconnects the listener from its source stream.
pub struct ViewportFrameSubscription {
    inner: Weak<FrameStreamInner>,
    listener_id: u64,
}

impl Drop for ViewportFrameSubscription {
    fn drop(&mut self) {
        let Some(inner) = self.inner.upgrade() else {
            return;
        };
        let mut state = inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.listeners.remove(&self.listener_id);
    }
}

impl ViewportFrameStream {
    pub fn new() -> Self {
        Self::default()
    }

    /// Convert and publish one tightly-packed `CpuFrameSnapshot`.
    ///
    /// BGRA snapshots are normalized to RGBA before constructing the GPUI
    /// image frame. The latest frame replaces any older frame; subscribers
    /// are notified after the stream lock has been released.
    pub fn publish(&self, snapshot: &CpuFrameSnapshot) -> Result<u64, ViewportFrameError> {
        let width = snapshot.metadata.extent.width;
        let height = snapshot.metadata.extent.height;
        if width == 0 || height == 0 {
            return Err(ViewportFrameError::ZeroSizedExtent);
        }

        let tight_bytes_per_row = (width as usize)
            .checked_mul(4)
            .ok_or(ViewportFrameError::DimensionOverflow)?;
        if snapshot.metadata.bytes_per_row != tight_bytes_per_row {
            return Err(ViewportFrameError::InvalidRowStride {
                expected: tight_bytes_per_row,
                actual: snapshot.metadata.bytes_per_row,
            });
        }
        let expected_len = tight_bytes_per_row
            .checked_mul(height as usize)
            .ok_or(ViewportFrameError::DimensionOverflow)?;
        if snapshot.bytes.len() < expected_len {
            return Err(ViewportFrameError::PixelBufferTooShort {
                expected: expected_len,
                actual: snapshot.bytes.len(),
            });
        }

        let mut rgba_bytes = snapshot.bytes[..expected_len].to_vec();
        if snapshot.metadata.format == FrameFormat::Bgra8Unorm {
            for pixel in rgba_bytes.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
        }

        let rgba_image = image::RgbaImage::from_raw(width, height, rgba_bytes)
            .ok_or(ViewportFrameError::DimensionOverflow)?;
        let frame = image::Frame::new(rgba_image);
        let render_image = Arc::new(RenderImage::new(vec![frame]));

        let (sequence, listeners) = {
            let mut state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let sequence = state
                .sequence
                .checked_add(1)
                .ok_or(ViewportFrameError::SequenceExhausted)?;
            state.sequence = sequence;
            state.latest = Some(render_image);
            let listeners = state.listeners.values().cloned().collect::<Vec<_>>();
            (sequence, listeners)
        };

        for listener in listeners {
            listener();
        }

        Ok(sequence)
    }

    pub fn latest_sequence(&self) -> Option<u64> {
        let state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (state.sequence != 0).then_some(state.sequence)
    }

    pub(crate) fn latest_render_image(&self) -> Option<(u64, Arc<RenderImage>)> {
        let state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state
            .latest
            .as_ref()
            .map(|image| (state.sequence, Arc::clone(image)))
    }

    pub(crate) fn subscribe(
        &self,
        listener: Arc<dyn Fn() + Send + Sync + 'static>,
    ) -> ViewportFrameSubscription {
        let listener_id = NEXT_LISTENER_ID.fetch_add(1, Ordering::Relaxed);
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.listeners.insert(listener_id, listener);
        ViewportFrameSubscription {
            inner: Arc::downgrade(&self.inner),
            listener_id,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ViewportFrameError, ViewportFrameStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use ui_viewport3d::{CpuFrameSnapshot, Extent2D, FrameFormat, FrameMetadata};

    fn snapshot(format: FrameFormat, bytes: Vec<u8>) -> CpuFrameSnapshot {
        CpuFrameSnapshot {
            metadata: FrameMetadata {
                sequence: 1,
                extent: Extent2D::new(1, 1),
                format,
                bytes_per_row: 4,
            },
            bytes,
        }
    }

    #[test]
    fn publish_advances_sequence_and_notifies_subscribers() {
        let stream = ViewportFrameStream::new();
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_in_listener = Arc::clone(&calls);
        let _subscription = stream.subscribe(Arc::new(move || {
            calls_in_listener.fetch_add(1, Ordering::Relaxed);
        }));

        assert_eq!(
            stream.publish(&snapshot(FrameFormat::Rgba8Unorm, vec![1, 2, 3, 4])),
            Ok(1)
        );
        assert_eq!(stream.latest_sequence(), Some(1));
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        assert!(stream.latest_render_image().is_some());
    }

    #[test]
    fn bgra_input_is_accepted_and_normalized_into_a_gpui_frame() {
        let stream = ViewportFrameStream::new();
        assert_eq!(
            stream.publish(&snapshot(FrameFormat::Bgra8Unorm, vec![3, 2, 1, 255])),
            Ok(1)
        );
        let (_, image) = stream.latest_render_image().expect("published image");
        assert_eq!(image.frame_count(), 1);
    }

    #[test]
    fn dropping_subscription_stops_future_notifications() {
        let stream = ViewportFrameStream::new();
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_in_listener = Arc::clone(&calls);
        let subscription = stream.subscribe(Arc::new(move || {
            calls_in_listener.fetch_add(1, Ordering::Relaxed);
        }));

        drop(subscription);
        stream
            .publish(&snapshot(FrameFormat::Rgba8Unorm, vec![1, 2, 3, 4]))
            .expect("frame should publish");

        assert_eq!(calls.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn invalid_row_stride_is_rejected_without_publishing() {
        let stream = ViewportFrameStream::new();
        let mut frame = snapshot(FrameFormat::Rgba8Unorm, vec![1, 2, 3, 4]);
        frame.metadata.bytes_per_row = 8;

        assert_eq!(
            stream.publish(&frame),
            Err(ViewportFrameError::InvalidRowStride {
                expected: 4,
                actual: 8,
            })
        );
        assert_eq!(stream.latest_sequence(), None);
    }

    #[test]
    fn short_pixel_buffers_are_rejected_without_publishing() {
        let stream = ViewportFrameStream::new();
        let error = stream
            .publish(&snapshot(FrameFormat::Rgba8Unorm, vec![1, 2, 3]))
            .expect_err("short frame must fail");
        assert_eq!(
            error,
            ViewportFrameError::PixelBufferTooShort {
                expected: 4,
                actual: 3,
            }
        );
        assert_eq!(stream.latest_sequence(), None);
    }
}
