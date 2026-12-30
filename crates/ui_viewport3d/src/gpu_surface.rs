//! WGPU surface configuration and lifecycle management.
//!
//! This module deliberately accepts an already-created `wgpu::Surface`.
//! Creating a surface from a GPUI window is a separate native-window adapter
//! concern: the surface must not outlive the native handle it references. The
//! lifecycle manager does not manufacture a `'static` surface from borrowed
//! GPUI handles or use an unsafe lifetime extension.

use crate::{Extent2D, WgpuContext};
use std::marker::PhantomData;

/// Logical viewport size, before applying the display scale factor.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LogicalExtent2D {
    pub width: f64,
    pub height: f64,
}

impl LogicalExtent2D {
    pub const fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }
}

/// Preferred WGPU surface configuration choices.
#[derive(Clone, Debug)]
pub struct WgpuSurfaceOptions {
    /// Formats are considered in order; the first supported choice wins.
    pub format_preference: Vec<wgpu::TextureFormat>,
    /// Present modes are considered in order; the first supported choice wins.
    pub present_mode_preference: Vec<wgpu::PresentMode>,
    /// Alpha modes are considered in order; the first supported choice wins.
    pub alpha_mode_preference: Vec<wgpu::CompositeAlphaMode>,
    /// Desired number of frames in flight. WGPU may clamp this to its supported range.
    pub desired_maximum_frame_latency: u32,
}

impl Default for WgpuSurfaceOptions {
    fn default() -> Self {
        Self {
            format_preference: vec![
                wgpu::TextureFormat::Bgra8UnormSrgb,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                wgpu::TextureFormat::Bgra8Unorm,
                wgpu::TextureFormat::Rgba8Unorm,
            ],
            present_mode_preference: vec![
                wgpu::PresentMode::Fifo,
                wgpu::PresentMode::AutoVsync,
                wgpu::PresentMode::Mailbox,
                wgpu::PresentMode::Immediate,
            ],
            alpha_mode_preference: vec![
                wgpu::CompositeAlphaMode::Opaque,
                wgpu::CompositeAlphaMode::PreMultiplied,
                wgpu::CompositeAlphaMode::PostMultiplied,
                wgpu::CompositeAlphaMode::Inherit,
            ],
            desired_maximum_frame_latency: 2,
        }
    }
}

/// Surface lifecycle state exposed to the host viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WgpuSurfaceSnapshot {
    pub logical_extent: LogicalExtent2D,
    pub scale_factor: f64,
    /// `None` means the surface is suspended because either dimension is zero.
    pub physical_extent: Option<Extent2D>,
    /// Increments whenever the swapchain configuration is created or recreated.
    pub configuration_generation: u64,
    pub needs_reconfigure: bool,
    /// A lost surface must be recreated by the native-window owner.
    pub needs_recreate: bool,
}

/// Result of a resize or display-scale update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceResizeResult {
    Suspended {
        generation: u64,
    },
    Unchanged {
        physical_extent: Extent2D,
        generation: u64,
    },
    Reconfigured {
        physical_extent: Extent2D,
        generation: u64,
    },
}

/// Configuration and lifecycle failures that can be checked before calling WGPU.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SurfaceLifecycleError {
    InvalidScaleFactor,
    InvalidLogicalExtent,
    PhysicalExtentOverflow,
    SurfaceUnsupportedByAdapter,
    MissingRenderAttachmentUsage,
    NoSupportedFormat,
    NoSupportedPresentMode,
    NoSupportedAlphaMode,
    InvalidFrameLatency,
    GenerationExhausted,
    SurfaceSuspended,
    SurfaceMustBeRecreated,
}

impl std::fmt::Display for SurfaceLifecycleError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidScaleFactor => write!(
                formatter,
                "display scale factor must be finite and greater than zero"
            ),
            Self::InvalidLogicalExtent => write!(
                formatter,
                "logical surface dimensions must be finite and non-negative"
            ),
            Self::PhysicalExtentOverflow => write!(
                formatter,
                "logical surface size exceeds the supported physical pixel extent"
            ),
            Self::SurfaceUnsupportedByAdapter => write!(
                formatter,
                "selected WGPU adapter cannot configure this surface"
            ),
            Self::MissingRenderAttachmentUsage => write!(
                formatter,
                "surface does not support RENDER_ATTACHMENT usage"
            ),
            Self::NoSupportedFormat => {
                write!(formatter, "surface exposes no supported texture format")
            }
            Self::NoSupportedPresentMode => {
                write!(formatter, "surface exposes no supported present mode")
            }
            Self::NoSupportedAlphaMode => {
                write!(formatter, "surface exposes no supported alpha mode")
            }
            Self::InvalidFrameLatency => {
                write!(formatter, "maximum frame latency must be at least one")
            }
            Self::GenerationExhausted => write!(
                formatter,
                "surface configuration generation counter exhausted"
            ),
            Self::SurfaceSuspended => write!(
                formatter,
                "surface is suspended because its physical extent is zero"
            ),
            Self::SurfaceMustBeRecreated => write!(
                formatter,
                "surface was lost and must be recreated by its native-window owner"
            ),
        }
    }
}

impl std::error::Error for SurfaceLifecycleError {}

/// Non-fatal or recoverable result from `Surface::get_current_texture`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceAcquireError {
    Suspended,
    Timeout,
    Occluded,
    Outdated,
    Lost,
    Validation,
}

impl std::fmt::Display for SurfaceAcquireError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Suspended => write!(formatter, "surface is suspended"),
            Self::Timeout => write!(
                formatter,
                "surface frame acquisition timed out; skip this frame"
            ),
            Self::Occluded => write!(
                formatter,
                "surface is occluded; skip rendering until visible"
            ),
            Self::Outdated => write!(
                formatter,
                "surface configuration is outdated and must be reapplied"
            ),
            Self::Lost => write!(formatter, "surface is lost and must be recreated"),
            Self::Validation => write!(formatter, "WGPU reported a surface validation error"),
        }
    }
}

impl std::error::Error for SurfaceAcquireError {}

#[derive(Clone, Copy)]
struct SurfaceSelection {
    format: wgpu::TextureFormat,
    present_mode: wgpu::PresentMode,
    alpha_mode: wgpu::CompositeAlphaMode,
    desired_maximum_frame_latency: u32,
}

/// Owns the configuration lifecycle of an already-created WGPU surface.
///
/// The manager handles logical-to-physical size conversion, DPI changes,
/// minimized/zero-sized suspension, configuration generations and acquisition
/// status. The caller remains responsible for creating/recreating the native
/// surface and for dropping this manager before its native window is destroyed.
pub struct WgpuSurfaceLifecycle<'surface> {
    surface: wgpu::Surface<'surface>,
    selection: SurfaceSelection,
    configuration: Option<wgpu::SurfaceConfiguration>,
    logical_extent: LogicalExtent2D,
    scale_factor: f64,
    physical_extent: Option<Extent2D>,
    configuration_generation: u64,
    needs_reconfigure: bool,
    needs_recreate: bool,
}

impl<'surface> WgpuSurfaceLifecycle<'surface> {
    /// Select a supported configuration and configure the surface when its
    /// initial logical extent resolves to non-zero physical pixels.
    pub fn new(
        surface: wgpu::Surface<'surface>,
        context: &WgpuContext,
        logical_extent: LogicalExtent2D,
        scale_factor: f64,
        options: WgpuSurfaceOptions,
    ) -> Result<Self, SurfaceLifecycleError> {
        if options.desired_maximum_frame_latency == 0 {
            return Err(SurfaceLifecycleError::InvalidFrameLatency);
        }
        let physical_extent = logical_to_physical(logical_extent, scale_factor)?;
        let capabilities = surface.get_capabilities(context.adapter());
        if capabilities.formats.is_empty()
            || capabilities.present_modes.is_empty()
            || capabilities.alpha_modes.is_empty()
        {
            return Err(SurfaceLifecycleError::SurfaceUnsupportedByAdapter);
        }
        if !capabilities
            .usages
            .contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
        {
            return Err(SurfaceLifecycleError::MissingRenderAttachmentUsage);
        }

        let format = choose_supported(&options.format_preference, &capabilities.formats)
            .ok_or(SurfaceLifecycleError::NoSupportedFormat)?;
        let present_mode = choose_supported(
            &options.present_mode_preference,
            &capabilities.present_modes,
        )
        .ok_or(SurfaceLifecycleError::NoSupportedPresentMode)?;
        let alpha_mode =
            choose_supported(&options.alpha_mode_preference, &capabilities.alpha_modes)
                .ok_or(SurfaceLifecycleError::NoSupportedAlphaMode)?;

        let selection = SurfaceSelection {
            format,
            present_mode,
            alpha_mode,
            desired_maximum_frame_latency: options.desired_maximum_frame_latency,
        };

        let mut manager = Self {
            surface,
            selection,
            configuration: None,
            logical_extent,
            scale_factor,
            physical_extent: None,
            configuration_generation: 0,
            needs_reconfigure: false,
            needs_recreate: false,
        };

        if let Some(extent) = physical_extent {
            manager.configure_for_extent(context, extent)?;
        }

        Ok(manager)
    }

    pub fn snapshot(&self) -> WgpuSurfaceSnapshot {
        WgpuSurfaceSnapshot {
            logical_extent: self.logical_extent,
            scale_factor: self.scale_factor,
            physical_extent: self.physical_extent,
            configuration_generation: self.configuration_generation,
            needs_reconfigure: self.needs_reconfigure,
            needs_recreate: self.needs_recreate,
        }
    }

    pub fn configuration(&self) -> Option<&wgpu::SurfaceConfiguration> {
        self.configuration.as_ref()
    }

    pub fn format(&self) -> wgpu::TextureFormat {
        self.selection.format
    }

    /// Apply a logical-size and/or DPI change. Zero dimensions suspend the
    /// surface without calling `Surface::configure` with an invalid zero size.
    ///
    /// Any previously acquired `WgpuSurfaceFrame` must be dropped before this
    /// method can be called; the frame's mutable borrow enforces that rule.
    pub fn resize(
        &mut self,
        context: &WgpuContext,
        logical_extent: LogicalExtent2D,
        scale_factor: f64,
    ) -> Result<SurfaceResizeResult, SurfaceLifecycleError> {
        let next_physical = logical_to_physical(logical_extent, scale_factor)?;

        let Some(extent) = next_physical else {
            self.logical_extent = logical_extent;
            self.scale_factor = scale_factor;
            self.physical_extent = None;
            self.configuration = None;
            self.needs_reconfigure = false;
            return Ok(SurfaceResizeResult::Suspended {
                generation: self.configuration_generation,
            });
        };

        if self.needs_recreate {
            return Err(SurfaceLifecycleError::SurfaceMustBeRecreated);
        }
        if self.physical_extent == Some(extent)
            && self.configuration.is_some()
            && !self.needs_reconfigure
        {
            self.logical_extent = logical_extent;
            self.scale_factor = scale_factor;
            return Ok(SurfaceResizeResult::Unchanged {
                physical_extent: extent,
                generation: self.configuration_generation,
            });
        }

        self.logical_extent = logical_extent;
        self.scale_factor = scale_factor;
        self.configure_for_extent(context, extent)?;
        Ok(SurfaceResizeResult::Reconfigured {
            physical_extent: extent,
            generation: self.configuration_generation,
        })
    }

    /// Reapply the current configuration after `Suboptimal` or `Outdated`.
    /// A `Lost` surface cannot be repaired in place and must be recreated by
    /// the owner that still controls the native window handle.
    pub fn reconfigure(
        &mut self,
        context: &WgpuContext,
    ) -> Result<SurfaceResizeResult, SurfaceLifecycleError> {
        if self.needs_recreate {
            return Err(SurfaceLifecycleError::SurfaceMustBeRecreated);
        }
        let Some(extent) = self.physical_extent else {
            return Err(SurfaceLifecycleError::SurfaceSuspended);
        };
        self.configure_for_extent(context, extent)?;
        Ok(SurfaceResizeResult::Reconfigured {
            physical_extent: extent,
            generation: self.configuration_generation,
        })
    }

    /// Acquire one surface frame. The returned frame holds an exclusive borrow
    /// of this manager, preventing resize/reconfigure while its texture lives.
    pub fn acquire(&mut self) -> Result<WgpuSurfaceFrame<'_>, SurfaceAcquireError> {
        if self.physical_extent.is_none() {
            return Err(SurfaceAcquireError::Suspended);
        }
        if self.needs_recreate {
            return Err(SurfaceAcquireError::Lost);
        }
        if self.needs_reconfigure {
            return Err(SurfaceAcquireError::Outdated);
        }

        match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(texture) => {
                Ok(WgpuSurfaceFrame::new(texture, false))
            }
            wgpu::CurrentSurfaceTexture::Suboptimal(texture) => {
                self.needs_reconfigure = true;
                Ok(WgpuSurfaceFrame::new(texture, true))
            }
            wgpu::CurrentSurfaceTexture::Timeout => Err(SurfaceAcquireError::Timeout),
            wgpu::CurrentSurfaceTexture::Occluded => Err(SurfaceAcquireError::Occluded),
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.needs_reconfigure = true;
                Err(SurfaceAcquireError::Outdated)
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                self.needs_recreate = true;
                Err(SurfaceAcquireError::Lost)
            }
            wgpu::CurrentSurfaceTexture::Validation => Err(SurfaceAcquireError::Validation),
        }
    }

    fn configure_for_extent(
        &mut self,
        context: &WgpuContext,
        extent: Extent2D,
    ) -> Result<(), SurfaceLifecycleError> {
        let next_generation = self
            .configuration_generation
            .checked_add(1)
            .ok_or(SurfaceLifecycleError::GenerationExhausted)?;
        let mut configuration = self
            .surface
            .get_default_config(context.adapter(), extent.width, extent.height)
            .ok_or(SurfaceLifecycleError::SurfaceUnsupportedByAdapter)?;
        configuration.usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        configuration.format = self.selection.format;
        configuration.present_mode = self.selection.present_mode;
        configuration.alpha_mode = self.selection.alpha_mode;
        configuration.desired_maximum_frame_latency = self.selection.desired_maximum_frame_latency;

        self.surface.configure(context.device(), &configuration);
        self.configuration = Some(configuration);
        self.physical_extent = Some(extent);
        self.configuration_generation = next_generation;
        self.needs_reconfigure = false;
        self.needs_recreate = false;
        Ok(())
    }
}

/// A successfully acquired surface texture which prevents its surface manager
/// from being resized or reconfigured until this value is presented or dropped.
pub struct WgpuSurfaceFrame<'frame> {
    texture: Option<wgpu::SurfaceTexture>,
    suboptimal: bool,
    _surface_borrow: PhantomData<&'frame mut ()>,
}

impl<'frame> WgpuSurfaceFrame<'frame> {
    fn new(texture: wgpu::SurfaceTexture, suboptimal: bool) -> Self {
        Self {
            texture: Some(texture),
            suboptimal,
            _surface_borrow: PhantomData,
        }
    }

    pub fn texture(&self) -> &wgpu::Texture {
        &self
            .texture
            .as_ref()
            .expect("surface frame texture is present until presentation")
            .texture
    }

    pub fn is_suboptimal(&self) -> bool {
        self.suboptimal
    }

    /// Present after the command buffers referencing this frame have been
    /// submitted. Dropping the frame without presenting discards the image.
    pub fn present(mut self, queue: &wgpu::Queue) {
        if let Some(texture) = self.texture.take() {
            queue.present(texture);
        }
    }
}

fn choose_supported<T: Copy + PartialEq>(preferred: &[T], supported: &[T]) -> Option<T> {
    preferred
        .iter()
        .find(|candidate| supported.contains(candidate))
        .copied()
        .or_else(|| supported.first().copied())
}

fn logical_to_physical(
    logical: LogicalExtent2D,
    scale_factor: f64,
) -> Result<Option<Extent2D>, SurfaceLifecycleError> {
    if !scale_factor.is_finite() || scale_factor <= 0.0 {
        return Err(SurfaceLifecycleError::InvalidScaleFactor);
    }
    if !logical.width.is_finite()
        || !logical.height.is_finite()
        || logical.width < 0.0
        || logical.height < 0.0
    {
        return Err(SurfaceLifecycleError::InvalidLogicalExtent);
    }
    if logical.width == 0.0 || logical.height == 0.0 {
        return Ok(None);
    }

    let width = (logical.width * scale_factor).round();
    let height = (logical.height * scale_factor).round();
    if !width.is_finite()
        || !height.is_finite()
        || width > u32::MAX as f64
        || height > u32::MAX as f64
    {
        return Err(SurfaceLifecycleError::PhysicalExtentOverflow);
    }

    Ok(Some(Extent2D::new(
        width.max(1.0) as u32,
        height.max(1.0) as u32,
    )))
}

#[cfg(test)]
mod tests {
    use super::{LogicalExtent2D, SurfaceLifecycleError, choose_supported, logical_to_physical};
    use crate::Extent2D;

    #[test]
    fn logical_extent_scales_and_rounds_to_physical_pixels() {
        assert_eq!(
            logical_to_physical(LogicalExtent2D::new(1280.0, 721.0), 1.25),
            Ok(Some(Extent2D::new(1600, 901)))
        );
    }

    #[test]
    fn zero_logical_dimension_suspends_surface() {
        assert_eq!(
            logical_to_physical(LogicalExtent2D::new(0.0, 720.0), 2.0),
            Ok(None)
        );
    }

    #[test]
    fn tiny_positive_dimensions_never_round_to_zero() {
        assert_eq!(
            logical_to_physical(LogicalExtent2D::new(0.1, 0.1), 0.5),
            Ok(Some(Extent2D::new(1, 1)))
        );
    }

    #[test]
    fn invalid_scale_factors_are_rejected() {
        for scale in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                logical_to_physical(LogicalExtent2D::new(10.0, 10.0), scale),
                Err(SurfaceLifecycleError::InvalidScaleFactor)
            );
        }
    }

    #[test]
    fn negative_or_non_finite_logical_dimensions_are_rejected() {
        for logical in [
            LogicalExtent2D::new(-1.0, 2.0),
            LogicalExtent2D::new(2.0, f64::NAN),
            LogicalExtent2D::new(f64::INFINITY, 2.0),
        ] {
            assert_eq!(
                logical_to_physical(logical, 1.0),
                Err(SurfaceLifecycleError::InvalidLogicalExtent)
            );
        }
    }

    #[test]
    fn scaled_dimensions_that_exceed_u32_are_rejected() {
        assert_eq!(
            logical_to_physical(LogicalExtent2D::new(u32::MAX as f64, 1.0), 2.0),
            Err(SurfaceLifecycleError::PhysicalExtentOverflow)
        );
    }

    #[test]
    fn preference_order_is_respected_and_falls_back_to_first_supported() {
        assert_eq!(choose_supported(&[3, 2, 1], &[1, 2]), Some(2));
        assert_eq!(choose_supported(&[7, 8], &[4, 5]), Some(4));
        assert_eq!(choose_supported::<u8>(&[7, 8], &[]), None);
    }
}
