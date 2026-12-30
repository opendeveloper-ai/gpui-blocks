use crate::surface::{Extent2D, FrameFormat};
use std::fmt;

/// Errors returned by surface bridge and CPU staging operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeError {
    ZeroSizedExtent,
    DimensionOverflow,
    UnsupportedBytesPerPixel,
    InvalidRowStride {
        minimum: usize,
        actual: usize,
    },
    SourceFrameTooShort {
        minimum: usize,
        actual: usize,
    },
    DestinationTooShort {
        minimum: usize,
        actual: usize,
    },
    NoFrameAvailable,
    SequenceExhausted,
    LockPoisoned,
    TextureExtentMismatch {
        expected: Extent2D,
        actual: Extent2D,
    },
    TextureFormatMismatch {
        expected: FrameFormat,
        actual: FrameFormat,
    },
    TextureUsageMissing(&'static str),
    ReadbackPoll(String),
    ReadbackMap(String),
    ReadbackCallbackDisconnected,
}

impl fmt::Display for BridgeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroSizedExtent => write!(formatter, "surface extent must be non-zero"),
            Self::DimensionOverflow => {
                write!(formatter, "surface byte-size calculation overflowed")
            }
            Self::UnsupportedBytesPerPixel => write!(formatter, "unsupported frame pixel format"),
            Self::InvalidRowStride { minimum, actual } => write!(
                formatter,
                "row stride {actual} is smaller than the minimum {minimum}"
            ),
            Self::SourceFrameTooShort { minimum, actual } => write!(
                formatter,
                "source frame has {actual} bytes; at least {minimum} are required"
            ),
            Self::DestinationTooShort { minimum, actual } => write!(
                formatter,
                "destination has {actual} bytes; at least {minimum} are required"
            ),
            Self::NoFrameAvailable => write!(formatter, "no CPU staging frame is available"),
            Self::SequenceExhausted => write!(formatter, "frame sequence counter exhausted"),
            Self::LockPoisoned => write!(formatter, "CPU staging lock was poisoned"),
            Self::TextureExtentMismatch { expected, actual } => write!(
                formatter,
                "texture extent is {}x{}, expected {}x{}",
                actual.width, actual.height, expected.width, expected.height
            ),
            Self::TextureFormatMismatch { expected, actual } => write!(
                formatter,
                "texture format is {actual:?}, expected {expected:?}"
            ),
            Self::TextureUsageMissing(usage) => {
                write!(formatter, "texture is missing required usage {usage}")
            }
            Self::ReadbackPoll(message) => {
                write!(formatter, "wgpu readback poll failed: {message}")
            }
            Self::ReadbackMap(message) => {
                write!(formatter, "wgpu buffer mapping failed: {message}")
            }
            Self::ReadbackCallbackDisconnected => {
                write!(formatter, "wgpu readback map callback disconnected")
            }
        }
    }
}

impl std::error::Error for BridgeError {}
