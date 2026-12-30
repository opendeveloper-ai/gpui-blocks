//! Render-pass orchestration and frame presentation for the WGPU viewport.
//!
//! Stage 7 provides a clear-pass baseline and callback-based render-pass seam.
//! The Stage 8 scene renderer builds indexed geometry, materials, depth buffers
//! and camera transforms on top of these shared targets and command helpers.
//! The offscreen target can be read back into the existing CPU frame bridge when
//! the host uses GPUI's image compositor; editor picking remains a later stage.

use crate::{
    BridgeError, CpuFrameSnapshot, Extent2D, FrameFormat, GpuCommandError, GpuCommandManager,
    GpuResourceId, GpuResourceRegistry, GpuResourceRegistryError, GpuSubmission,
    SurfaceAcquireError, WgpuContext, WgpuSurfaceLifecycle, WgpuTextureReadback,
};
use std::sync::Arc;
use std::time::Duration;

/// A validated linear RGBA clear color with components in the inclusive range
/// 0.0..=1.0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuClearColor {
    red: f64,
    green: f64,
    blue: f64,
    alpha: f64,
}

impl GpuClearColor {
    pub fn new(red: f64, green: f64, blue: f64, alpha: f64) -> Result<Self, GpuFrameError> {
        let components = [red, green, blue, alpha];
        if components
            .iter()
            .any(|component| !component.is_finite() || !(0.0..=1.0).contains(component))
        {
            return Err(GpuFrameError::InvalidClearColor);
        }
        Ok(Self {
            red,
            green,
            blue,
            alpha,
        })
    }

    pub(crate) fn as_wgpu(self) -> wgpu::Color {
        wgpu::Color {
            r: self.red,
            g: self.green,
            b: self.blue,
            a: self.alpha,
        }
    }
}

impl Default for GpuClearColor {
    fn default() -> Self {
        Self {
            red: 0.035,
            green: 0.047,
            blue: 0.067,
            alpha: 1.0,
        }
    }
}

/// Errors detected while encoding or submitting a viewport frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GpuFrameError {
    InvalidClearColor,
    Command(GpuCommandError),
}

impl std::fmt::Display for GpuFrameError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidClearColor => write!(
                formatter,
                "clear color components must be finite values between zero and one"
            ),
            Self::Command(error) => write!(formatter, "GPU frame command failed: {error}"),
        }
    }
}

impl std::error::Error for GpuFrameError {}

impl From<GpuCommandError> for GpuFrameError {
    fn from(error: GpuCommandError) -> Self {
        Self::Command(error)
    }
}

/// Result of attempting to present a surface frame.
#[derive(Clone, Debug)]
pub enum GpuFrameOutcome {
    Presented {
        submission: GpuSubmission,
        configuration_generation: u64,
        suboptimal: bool,
    },
    /// Non-fatal acquisition state. `Outdated` should be reconfigured;
    /// `Lost` requires the native-window owner to recreate its surface.
    Skipped(SurfaceAcquireError),
}

/// High-level render-pass coordinator backed by the Stage 7.4 command manager
/// and resource registry.
#[derive(Clone)]
pub struct GpuFrameRenderer {
    commands: Arc<GpuCommandManager>,
    resources: Arc<GpuResourceRegistry>,
}

impl GpuFrameRenderer {
    pub fn new(context: &WgpuContext) -> Self {
        Self {
            commands: Arc::new(GpuCommandManager::new(context)),
            resources: Arc::new(GpuResourceRegistry::new()),
        }
    }

    pub fn commands(&self) -> &GpuCommandManager {
        self.commands.as_ref()
    }

    pub fn resources(&self) -> &GpuResourceRegistry {
        self.resources.as_ref()
    }

    /// Encode a color render pass into an acquired surface texture, submit it,
    /// and present only after queue submission succeeds.
    ///
    /// The closure is the extension point for later geometry/material passes.
    /// It must encode commands only; it must not submit the command buffer.
    pub fn render_surface_with(
        &self,
        surface: &mut WgpuSurfaceLifecycle<'_>,
        clear_color: GpuClearColor,
        encode: impl FnOnce(&mut wgpu::RenderPass<'_>),
    ) -> Result<GpuFrameOutcome, GpuFrameError> {
        let configuration_generation = surface.snapshot().configuration_generation;
        let frame = match surface.acquire() {
            Ok(frame) => frame,
            Err(error) => return Ok(GpuFrameOutcome::Skipped(error)),
        };
        let suboptimal = frame.is_suboptimal();
        let view = frame
            .texture()
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .commands
            .create_encoder(Some("gpui-blocks surface frame"));
        encode_color_pass(
            &mut encoder,
            &view,
            clear_color,
            "gpui-blocks surface render pass",
            encode,
        );

        let submission = self.commands.submit([encoder.finish()])?;
        frame.present(self.commands.queue());

        Ok(GpuFrameOutcome::Presented {
            submission,
            configuration_generation,
            suboptimal,
        })
    }

    /// Clear and present a surface with the default empty draw callback.
    pub fn clear_surface(
        &self,
        surface: &mut WgpuSurfaceLifecycle<'_>,
        clear_color: GpuClearColor,
    ) -> Result<GpuFrameOutcome, GpuFrameError> {
        self.render_surface_with(surface, clear_color, |_| {})
    }

    /// Encode a color render pass into an offscreen target and submit it.
    /// Call [`GpuOffscreenTarget::readback`] when a CPU snapshot is required by
    /// the GPUI `ViewportFrameStream` presentation bridge.
    pub fn render_offscreen_with(
        &self,
        target: &GpuOffscreenTarget,
        clear_color: GpuClearColor,
        encode: impl FnOnce(&mut wgpu::RenderPass<'_>),
    ) -> Result<GpuSubmission, GpuFrameError> {
        let mut encoder = self
            .commands
            .create_encoder(Some("gpui-blocks offscreen frame"));
        encode_color_pass(
            &mut encoder,
            target.view(),
            clear_color,
            "gpui-blocks offscreen render pass",
            encode,
        );
        Ok(self.commands.submit([encoder.finish()])?)
    }

    pub fn clear_offscreen(
        &self,
        target: &GpuOffscreenTarget,
        clear_color: GpuClearColor,
    ) -> Result<GpuSubmission, GpuFrameError> {
        self.render_offscreen_with(target, clear_color, |_| {})
    }
}

fn encode_color_pass(
    encoder: &mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    clear_color: GpuClearColor,
    label: &'static str,
    encode: impl FnOnce(&mut wgpu::RenderPass<'_>),
) {
    let color_attachments = [Some(wgpu::RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target: None,
        ops: wgpu::Operations {
            load: wgpu::LoadOp::Clear(clear_color.as_wgpu()),
            store: wgpu::StoreOp::Store,
        },
    })];

    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &color_attachments,
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    encode(&mut pass);
}

/// Stable identifiers for the color texture and view registered for an
/// offscreen target in the Stage 7.4 resource registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuOffscreenResourceIds {
    pub texture: GpuResourceId,
    pub view: GpuResourceId,
}

/// An offscreen RGBA8/BGRA8 target suitable for GPU rendering and CPU readback.
pub struct GpuOffscreenTarget {
    texture: Arc<wgpu::Texture>,
    view: Arc<wgpu::TextureView>,
    extent: Extent2D,
    format: FrameFormat,
    readback: WgpuTextureReadback,
}

impl GpuOffscreenTarget {
    pub fn new(
        context: &WgpuContext,
        extent: Extent2D,
        format: FrameFormat,
    ) -> Result<Self, BridgeError> {
        let extent = extent.validate()?;
        let texture = Arc::new(context.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("gpui-blocks offscreen color target"),
            size: wgpu::Extent3d {
                width: extent.width,
                height: extent.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: texture_format(format),
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        }));
        let view = Arc::new(texture.create_view(&wgpu::TextureViewDescriptor::default()));
        let readback = WgpuTextureReadback::new(context.device(), extent, format)?;

        Ok(Self {
            texture,
            view,
            extent,
            format,
            readback,
        })
    }

    pub fn extent(&self) -> Extent2D {
        self.extent
    }

    pub fn format(&self) -> FrameFormat {
        self.format
    }

    pub fn texture(&self) -> &wgpu::Texture {
        self.texture.as_ref()
    }

    pub fn view(&self) -> &wgpu::TextureView {
        self.view.as_ref()
    }

    /// Replace the target atomically after the new texture and readback ring
    /// have both been created successfully.
    pub fn resize(&mut self, context: &WgpuContext, extent: Extent2D) -> Result<(), BridgeError> {
        let replacement = Self::new(context, extent, self.format)?;
        *self = replacement;
        Ok(())
    }

    /// Copy the latest offscreen GPU image into a tightly packed CPU snapshot.
    /// This operation waits for the GPU and belongs on a worker, not a UI frame
    /// callback. It is the explicit CPU fallback for the pinned GPUI compositor.
    pub fn readback(
        &mut self,
        context: &WgpuContext,
        timeout: Duration,
    ) -> Result<CpuFrameSnapshot, BridgeError> {
        self.readback.read_texture(
            context.device(),
            context.queue(),
            self.texture.as_ref(),
            timeout,
        )
    }

    /// Register strong references to this target's texture and view in the
    /// Stage 7.4 registry. The target itself remains the owner of its readback
    /// ring; unregister the returned IDs when this target is retired.
    pub fn register_resources(
        &self,
        registry: &GpuResourceRegistry,
        label: &str,
    ) -> Result<GpuOffscreenResourceIds, GpuResourceRegistryError> {
        let texture_id = registry
            .register_texture(format!("{label} color texture"), Arc::clone(&self.texture))?;
        match registry.register_texture_view(format!("{label} color view"), Arc::clone(&self.view))
        {
            Ok(view_id) => Ok(GpuOffscreenResourceIds {
                texture: texture_id,
                view: view_id,
            }),
            Err(error) => {
                let _ = registry.remove(texture_id);
                Err(error)
            }
        }
    }
}

pub(crate) fn texture_format(format: FrameFormat) -> wgpu::TextureFormat {
    match format {
        FrameFormat::Rgba8Unorm => wgpu::TextureFormat::Rgba8Unorm,
        FrameFormat::Bgra8Unorm => wgpu::TextureFormat::Bgra8Unorm,
    }
}

#[cfg(test)]
mod tests {
    use super::{GpuClearColor, texture_format};
    use crate::FrameFormat;

    #[test]
    fn clear_color_accepts_finite_normalized_components() {
        assert!(GpuClearColor::new(0.0, 0.25, 0.75, 1.0).is_ok());
        assert!(GpuClearColor::new(0.0, 0.0, 0.0, 0.0).is_ok());
    }

    #[test]
    fn clear_color_rejects_nan_infinity_and_out_of_range_components() {
        assert!(GpuClearColor::new(f64::NAN, 0.0, 0.0, 1.0).is_err());
        assert!(GpuClearColor::new(0.0, f64::INFINITY, 0.0, 1.0).is_err());
        assert!(GpuClearColor::new(1.01, 0.0, 0.0, 1.0).is_err());
        assert!(GpuClearColor::new(0.0, 0.0, -0.01, 1.0).is_err());
    }

    #[test]
    fn readback_formats_map_to_linear_wgpu_color_formats() {
        assert_eq!(
            texture_format(FrameFormat::Rgba8Unorm),
            wgpu::TextureFormat::Rgba8Unorm
        );
        assert_eq!(
            texture_format(FrameFormat::Bgra8Unorm),
            wgpu::TextureFormat::Bgra8Unorm
        );
    }
}
