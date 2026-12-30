//! Headless GPU acceptance test for the Stage 7 offscreen rendering path.
//!
//! Run with:
//! `cargo run -p ui_viewport3d --example gpu-smoke --release --locked`

use std::error::Error;
use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread;
use std::time::Duration;
use ui_viewport3d::{
    Extent2D, FrameFormat, GpuClearColor, GpuFrameRenderer, GpuOffscreenTarget, WgpuDeviceOptions,
    WgpuInstance, WgpuInstanceOptions,
};

struct ThreadWake(thread::Thread);

impl Wake for ThreadWake {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

fn block_on<F: Future>(future: F) -> F::Output {
    let waker = Waker::from(Arc::new(ThreadWake(thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = Box::pin(future);

    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => thread::park(),
        }
    }
}

fn main() {
    if let Err(error) = block_on(run_smoke()) {
        eprintln!("GPUI Blocks GPU smoke test FAILED: {error}");
        std::process::exit(1);
    }
}

async fn run_smoke() -> Result<(), Box<dyn Error>> {
    let instance = WgpuInstance::new(WgpuInstanceOptions::default());
    let context = instance
        .request_device(WgpuDeviceOptions::default())
        .await?;

    println!("WGPU adapter: {}", context.adapter_info().name);
    println!("Backend: {:?}", context.adapter_info().backend);
    println!("Device type: {:?}", context.adapter_info().device_type);

    let mut target =
        GpuOffscreenTarget::new(&context, Extent2D::new(16, 16), FrameFormat::Rgba8Unorm)?;
    let renderer = GpuFrameRenderer::new(&context);
    let clear = GpuClearColor::new(0.2, 0.4, 0.6, 1.0)?;

    let submission = renderer.clear_offscreen(&target, clear)?;
    let frame = target.readback(&context, Duration::from_secs(10))?;
    let actual = frame
        .bytes
        .get(0..4)
        .ok_or("readback did not contain one pixel")?;
    let expected = [51_u8, 102_u8, 153_u8, 255_u8];

    for (channel, (actual, expected)) in actual.iter().zip(expected.iter()).enumerate() {
        if actual.abs_diff(*expected) > 2 {
            return Err(format!(
                "GPU clear/readback mismatch on channel {channel}: got {actual}, expected {expected}"
            )
            .into());
        }
    }

    println!("Submission serial: {}", submission.serial());
    println!(
        "Rendered and read back {}x{} {:?} frame; first pixel = {:?}",
        frame.metadata.extent.width, frame.metadata.extent.height, frame.metadata.format, actual
    );
    println!("GPUI Blocks Stage 7 GPU smoke test PASSED.");
    Ok(())
}
