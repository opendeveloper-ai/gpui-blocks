use crate::BridgeError;

/// Pixel extent of a 2D viewport surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Extent2D {
    pub width: u32,
    pub height: u32,
}

impl Extent2D {
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    pub fn validate(self) -> Result<Self, BridgeError> {
        if self.width == 0 || self.height == 0 {
            return Err(BridgeError::ZeroSizedExtent);
        }
        Ok(self)
    }
}

/// Supported 8-bit, four-channel staging formats.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FrameFormat {
    Rgba8Unorm,
    Bgra8Unorm,
}

impl FrameFormat {
    pub const fn bytes_per_pixel(self) -> usize {
        4
    }
}

/// How a bridge transfers viewport frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BridgeKind {
    /// CPU-visible double-buffered staging. This path is implemented and
    /// available for headless CI, virtual machines, and unsupported drivers.
    CpuStaging,
    /// Native resource sharing. The platform adapters remain scaffolds until
    /// native fence and resource-lifetime tests pass on the target OS.
    NativeSharedTexture,
}

/// Metadata for one successfully published frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameMetadata {
    pub sequence: u64,
    pub extent: Extent2D,
    pub format: FrameFormat,
    /// The row stride of the CPU snapshot returned by this crate. It is tightly
    /// packed (`width * 4`), not the padded stride used by GPU readback buffers.
    pub bytes_per_row: usize,
}

/// Renderer-independent contract for a surface transport implementation.
///
/// Native bridges can implement the same lifecycle and metadata contract while
/// keeping platform handles and synchronization primitives private. The
/// CPU-visible method is intentionally explicit: it is a fallback operation,
/// not a promise that native shared-texture transport copies pixels.
pub trait SurfaceBridge: Send + Sync {
    fn kind(&self) -> BridgeKind;
    fn extent(&self) -> Extent2D;
    fn format(&self) -> FrameFormat;
    fn latest_sequence(&self) -> Result<Option<u64>, BridgeError>;

    /// Copy the latest frame into caller-owned, tightly packed memory.
    /// Returns `Ok(None)` when the bridge has not published a frame yet.
    fn copy_latest_frame(
        &self,
        destination: &mut [u8],
    ) -> Result<Option<FrameMetadata>, BridgeError>;
}
