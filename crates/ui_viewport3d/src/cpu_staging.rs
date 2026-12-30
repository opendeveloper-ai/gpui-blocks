use crate::{BridgeError, BridgeKind, Extent2D, FrameFormat, FrameMetadata, SurfaceBridge};
use std::sync::Mutex;

/// A borrowed frame submitted to the CPU staging bridge.
#[derive(Clone, Copy, Debug)]
pub struct PixelFrame<'a> {
    pub extent: Extent2D,
    pub format: FrameFormat,
    /// Number of bytes between the first byte of consecutive source rows.
    pub bytes_per_row: usize,
    pub bytes: &'a [u8],
}

/// Owned, tightly-packed snapshot copied out of the staging ring.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CpuFrameSnapshot {
    pub metadata: FrameMetadata,
    pub bytes: Vec<u8>,
}

struct StagingState {
    buffers: [Vec<u8>; 2],
    front: usize,
    has_frame: bool,
    sequence: u64,
}

/// Thread-safe double-buffered CPU frame staging.
///
/// Producers write into the non-front slot, then atomically publish its index
/// and sequence number under the mutex. Readers copy the most recently
/// published slot while holding the same lock, so they never observe a
/// partially written frame. A producer may overwrite an unread older frame;
/// this is a latest-frame transport rather than a lossless video queue.
pub struct CpuStagingBridge {
    extent: Extent2D,
    format: FrameFormat,
    tight_bytes_per_row: usize,
    frame_len: usize,
    state: Mutex<StagingState>,
}

impl CpuStagingBridge {
    pub fn new(extent: Extent2D, format: FrameFormat) -> Result<Self, BridgeError> {
        let extent = extent.validate()?;
        let tight_bytes_per_row = (extent.width as usize)
            .checked_mul(format.bytes_per_pixel())
            .ok_or(BridgeError::DimensionOverflow)?;
        let frame_len = tight_bytes_per_row
            .checked_mul(extent.height as usize)
            .ok_or(BridgeError::DimensionOverflow)?;

        Ok(Self {
            extent,
            format,
            tight_bytes_per_row,
            frame_len,
            state: Mutex::new(StagingState {
                buffers: [vec![0; frame_len], vec![0; frame_len]],
                front: 0,
                has_frame: false,
                sequence: 0,
            }),
        })
    }

    pub fn publish(&self, frame: PixelFrame<'_>) -> Result<FrameMetadata, BridgeError> {
        if frame.extent != self.extent {
            return Err(BridgeError::TextureExtentMismatch {
                expected: self.extent,
                actual: frame.extent,
            });
        }
        if frame.format != self.format {
            return Err(BridgeError::TextureFormatMismatch {
                expected: self.format,
                actual: frame.format,
            });
        }
        if frame.bytes_per_row < self.tight_bytes_per_row {
            return Err(BridgeError::InvalidRowStride {
                minimum: self.tight_bytes_per_row,
                actual: frame.bytes_per_row,
            });
        }
        let required_source = frame
            .bytes_per_row
            .checked_mul(self.extent.height as usize)
            .ok_or(BridgeError::DimensionOverflow)?;
        if frame.bytes.len() < required_source {
            return Err(BridgeError::SourceFrameTooShort {
                minimum: required_source,
                actual: frame.bytes.len(),
            });
        }

        let mut state = self.state.lock().map_err(|_| BridgeError::LockPoisoned)?;
        let back = if state.has_frame { 1 - state.front } else { 0 };
        for row in 0..self.extent.height as usize {
            let src_start = row * frame.bytes_per_row;
            let dst_start = row * self.tight_bytes_per_row;
            state.buffers[back][dst_start..dst_start + self.tight_bytes_per_row]
                .copy_from_slice(&frame.bytes[src_start..src_start + self.tight_bytes_per_row]);
        }

        state.sequence = state
            .sequence
            .checked_add(1)
            .ok_or(BridgeError::SequenceExhausted)?;
        state.front = back;
        state.has_frame = true;

        Ok(self.metadata(state.sequence))
    }

    pub fn snapshot_latest(&self) -> Result<Option<CpuFrameSnapshot>, BridgeError> {
        let state = self.state.lock().map_err(|_| BridgeError::LockPoisoned)?;
        if !state.has_frame {
            return Ok(None);
        }

        Ok(Some(CpuFrameSnapshot {
            metadata: self.metadata(state.sequence),
            bytes: state.buffers[state.front].clone(),
        }))
    }

    fn metadata(&self, sequence: u64) -> FrameMetadata {
        FrameMetadata {
            sequence,
            extent: self.extent,
            format: self.format,
            bytes_per_row: self.tight_bytes_per_row,
        }
    }
}

impl SurfaceBridge for CpuStagingBridge {
    fn kind(&self) -> BridgeKind {
        BridgeKind::CpuStaging
    }

    fn extent(&self) -> Extent2D {
        self.extent
    }

    fn format(&self) -> FrameFormat {
        self.format
    }

    fn latest_sequence(&self) -> Result<Option<u64>, BridgeError> {
        let state = self.state.lock().map_err(|_| BridgeError::LockPoisoned)?;
        Ok(state.has_frame.then_some(state.sequence))
    }

    fn copy_latest_frame(
        &self,
        destination: &mut [u8],
    ) -> Result<Option<FrameMetadata>, BridgeError> {
        if destination.len() < self.frame_len {
            return Err(BridgeError::DestinationTooShort {
                minimum: self.frame_len,
                actual: destination.len(),
            });
        }

        let state = self.state.lock().map_err(|_| BridgeError::LockPoisoned)?;
        if !state.has_frame {
            return Ok(None);
        }

        destination[..self.frame_len].copy_from_slice(&state.buffers[state.front]);
        Ok(Some(self.metadata(state.sequence)))
    }
}

#[cfg(test)]
mod tests {
    use super::{CpuStagingBridge, PixelFrame};
    use crate::{BridgeError, BridgeKind, Extent2D, FrameFormat, SurfaceBridge};

    #[test]
    fn double_buffer_publishes_latest_tightly_packed_frame() {
        let bridge = CpuStagingBridge::new(Extent2D::new(2, 2), FrameFormat::Rgba8Unorm).unwrap();
        assert_eq!(bridge.kind(), BridgeKind::CpuStaging);
        assert_eq!(bridge.latest_sequence().unwrap(), None);

        // Each source row has four padding bytes. The bridge strips them.
        let padded = [
            1, 2, 3, 4, 5, 6, 7, 8, 90, 91, 92, 93, 9, 10, 11, 12, 13, 14, 15, 16, 94, 95, 96, 97,
        ];
        let metadata = bridge
            .publish(PixelFrame {
                extent: Extent2D::new(2, 2),
                format: FrameFormat::Rgba8Unorm,
                bytes_per_row: 12,
                bytes: &padded,
            })
            .unwrap();

        assert_eq!(metadata.sequence, 1);
        assert_eq!(metadata.bytes_per_row, 8);

        let mut output = [0; 16];
        let copied = bridge.copy_latest_frame(&mut output).unwrap().unwrap();
        assert_eq!(copied.sequence, 1);
        assert_eq!(
            output,
            [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]
        );

        let second = [21; 16];
        bridge
            .publish(PixelFrame {
                extent: Extent2D::new(2, 2),
                format: FrameFormat::Rgba8Unorm,
                bytes_per_row: 8,
                bytes: &second,
            })
            .unwrap();
        let snapshot = bridge.snapshot_latest().unwrap().unwrap();
        assert_eq!(snapshot.metadata.sequence, 2);
        assert_eq!(snapshot.bytes, second);
    }

    #[test]
    fn rejects_bad_row_stride_and_short_source() {
        let bridge = CpuStagingBridge::new(Extent2D::new(2, 1), FrameFormat::Bgra8Unorm).unwrap();

        let bad_stride = bridge.publish(PixelFrame {
            extent: Extent2D::new(2, 1),
            format: FrameFormat::Bgra8Unorm,
            bytes_per_row: 7,
            bytes: &[0; 8],
        });
        assert!(matches!(
            bad_stride,
            Err(BridgeError::InvalidRowStride { .. })
        ));

        let short = bridge.publish(PixelFrame {
            extent: Extent2D::new(2, 1),
            format: FrameFormat::Bgra8Unorm,
            bytes_per_row: 8,
            bytes: &[0; 7],
        });
        assert!(matches!(
            short,
            Err(BridgeError::SourceFrameTooShort { .. })
        ));
    }

    #[test]
    fn rejects_zero_extent() {
        assert!(matches!(
            CpuStagingBridge::new(Extent2D::new(0, 10), FrameFormat::Rgba8Unorm),
            Err(BridgeError::ZeroSizedExtent)
        ));
    }
}
