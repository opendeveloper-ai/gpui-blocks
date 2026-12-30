use std::sync::Arc;

/// Configuration used when creating a WGPU instance.
#[derive(Clone, Copy, Debug)]
pub struct WgpuInstanceOptions {
    /// Enabled graphics backends. Defaults to every backend compiled into WGPU.
    pub backends: wgpu::Backends,
    /// Runtime/debug validation flags.
    pub flags: wgpu::InstanceFlags,
}

impl Default for WgpuInstanceOptions {
    fn default() -> Self {
        Self {
            backends: wgpu::Backends::all(),
            flags: wgpu::InstanceFlags::default(),
        }
    }
}

/// Configuration for selecting an adapter and opening its logical device.
#[derive(Clone, Debug)]
pub struct WgpuDeviceOptions {
    pub power_preference: wgpu::PowerPreference,
    pub force_fallback_adapter: bool,
    pub required_features: wgpu::Features,
    pub required_limits: wgpu::Limits,
    pub device_label: String,
}

impl Default for WgpuDeviceOptions {
    fn default() -> Self {
        Self {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            device_label: String::from("GPUI Blocks WGPU Device"),
        }
    }
}

/// Errors raised while creating the instance's adapter/device pair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WgpuInitError {
    AdapterUnavailable(String),
    DeviceRequest(String),
}

impl std::fmt::Display for WgpuInitError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AdapterUnavailable(message) => {
                write!(
                    formatter,
                    "no suitable WGPU adapter is available: {message}"
                )
            }
            Self::DeviceRequest(message) => {
                write!(formatter, "WGPU device request failed: {message}")
            }
        }
    }
}

impl std::error::Error for WgpuInitError {}

/// Shared WGPU instance factory.
///
/// The instance is cheap to clone: clones share the same backend registry and
/// instance lifetime. Adapter/device creation remains asynchronous so callers
/// can schedule it on their own executor rather than blocking a GPUI event loop.
#[derive(Clone)]
pub struct WgpuInstance {
    inner: Arc<wgpu::Instance>,
}

impl WgpuInstance {
    pub fn new(options: WgpuInstanceOptions) -> Self {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = options.backends;
        descriptor.flags = options.flags;

        Self {
            inner: Arc::new(wgpu::Instance::new(descriptor)),
        }
    }

    /// Borrow the underlying instance for surface creation and advanced setup.
    pub fn as_wgpu(&self) -> &wgpu::Instance {
        self.inner.as_ref()
    }

    /// Request a device without binding adapter selection to a presentation surface.
    /// Prefer [`Self::request_device_for_surface`] for a renderer that must present
    /// to a known surface.
    pub async fn request_device(
        &self,
        options: WgpuDeviceOptions,
    ) -> Result<WgpuContext, WgpuInitError> {
        self.request_device_inner(None, options).await
    }

    /// Request an adapter that can present to `surface`, then open its device.
    pub async fn request_device_for_surface<'surface>(
        &self,
        surface: &wgpu::Surface<'surface>,
        options: WgpuDeviceOptions,
    ) -> Result<WgpuContext, WgpuInitError> {
        self.request_device_inner(Some(surface), options).await
    }

    async fn request_device_inner<'surface>(
        &self,
        compatible_surface: Option<&wgpu::Surface<'surface>>,
        options: WgpuDeviceOptions,
    ) -> Result<WgpuContext, WgpuInitError> {
        let adapter = self
            .inner
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: options.power_preference,
                force_fallback_adapter: options.force_fallback_adapter,
                compatible_surface,
                apply_limit_buckets: false,
            })
            .await
            .map_err(|error| WgpuInitError::AdapterUnavailable(error.to_string()))?;

        let adapter = Arc::new(adapter);
        let adapter_info = adapter.get_info();
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some(options.device_label.as_str()),
                required_features: options.required_features,
                required_limits: options.required_limits,
                ..Default::default()
            })
            .await
            .map_err(|error| WgpuInitError::DeviceRequest(error.to_string()))?;

        Ok(WgpuContext {
            instance: Arc::clone(&self.inner),
            adapter,
            adapter_info,
            device: Arc::new(device),
            queue: Arc::new(queue),
        })
    }
}

/// A successfully selected adapter and opened WGPU device/queue pair.
///
/// The context owns all handles required by WGPU resources created from it.
/// It can be cloned and shared between renderer subsystems without creating
/// another logical device.
#[derive(Clone)]
pub struct WgpuContext {
    instance: Arc<wgpu::Instance>,
    adapter: Arc<wgpu::Adapter>,
    adapter_info: wgpu::AdapterInfo,
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
}

impl WgpuContext {
    pub fn instance(&self) -> &wgpu::Instance {
        self.instance.as_ref()
    }

    pub fn adapter(&self) -> &wgpu::Adapter {
        self.adapter.as_ref()
    }

    pub fn adapter_info(&self) -> &wgpu::AdapterInfo {
        &self.adapter_info
    }

    pub fn device(&self) -> &wgpu::Device {
        self.device.as_ref()
    }

    pub fn queue(&self) -> &wgpu::Queue {
        self.queue.as_ref()
    }

    /// Cloneable handles for APIs that retain WGPU objects, such as the
    /// GPU-signal-to-buffer subscription bridge.
    pub fn device_handle(&self) -> Arc<wgpu::Device> {
        Arc::clone(&self.device)
    }

    pub fn queue_handle(&self) -> Arc<wgpu::Queue> {
        Arc::clone(&self.queue)
    }
}

#[cfg(test)]
mod tests {
    use super::{WgpuDeviceOptions, WgpuInstanceOptions};

    #[test]
    fn defaults_enable_compiled_backends_without_requesting_optional_features() {
        let instance = WgpuInstanceOptions::default();
        assert!(!instance.backends.is_empty());

        let device = WgpuDeviceOptions::default();
        assert!(device.required_features.is_empty());
        assert!(!device.force_fallback_adapter);
        assert!(!device.device_label.is_empty());
    }
}
