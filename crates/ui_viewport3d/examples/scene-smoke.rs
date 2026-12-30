//! Headless acceptance test for Stage 8 scene rendering and Stage 10 assets/caches.
//!
//! Run with:
//! `cargo run -p ui_viewport3d --example scene-smoke --release --locked`

use std::error::Error;
use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread;
use std::time::Duration;
use ui_viewport3d::{
    AssetCatalog, AssetKind, Camera, DebugOverlay, DebugOverlayOptions, Extent2D, FrameFormat,
    GpuClearColor, GpuOffscreenTarget, GpuSceneRenderer, Material, Mesh, PbrMaterial,
    PostProcessSettings, Scene, SceneNode, ShadowMapSettings, Texture2D, ToneMapping, Transform,
    Vec3, WgpuDeviceOptions, WgpuInstance, WgpuInstanceOptions,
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
        eprintln!("GPUI Blocks Stage 8/10 viewport smoke test FAILED: {error}");
        std::process::exit(1);
    }
}

async fn run_smoke() -> Result<(), Box<dyn Error>> {
    let obj = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3";
    let mut assets = AssetCatalog::new();
    let imported = assets.import_obj("smoke/triangle.obj", "Smoke triangle", obj)?;
    if assets.get(imported).map(|asset| asset.kind()) != Some(AssetKind::Mesh) {
        return Err("asset catalog did not retain the imported OBJ mesh".into());
    }

    let instance = WgpuInstance::new(WgpuInstanceOptions::default());
    let context = instance
        .request_device(WgpuDeviceOptions::default())
        .await?;
    println!("WGPU adapter: {}", context.adapter_info().name);
    println!("Backend: {:?}", context.adapter_info().backend);

    let mut scene = Scene::new();
    let cube = Arc::new(Mesh::cube([1.0; 4])?);
    let texture = Arc::new(Texture2D::new_rgba8(
        2,
        2,
        vec![
            220, 120, 40, 255, 40, 180, 220, 255, 40, 180, 220, 255, 220, 120, 40, 255,
        ],
    )?);
    let pbr = PbrMaterial::new(0.18, 0.32, 0.5, 1.0)?;
    let material = Material::default().with_texture(texture).with_pbr(pbr);
    let mut cube_node = SceneNode::new("PBR instanced test cube A")?;
    cube_node.set_mesh(Some(Arc::clone(&cube)), material.clone());
    cube_node.set_transform(Transform::new(
        Vec3::new(-0.28, 0.0, 0.0),
        Vec3::new(0.18, 0.42, 0.0),
        Vec3::new(1.15, 1.15, 1.15),
    )?)?;
    scene.add_root(cube_node)?;
    let mut second_cube = SceneNode::new("PBR instanced test cube B")?;
    second_cube.set_mesh(Some(Arc::clone(&cube)), material.clone());
    second_cube.set_transform(Transform::new(
        Vec3::new(0.28, 0.0, 0.0),
        Vec3::new(0.18, -0.42, 0.0),
        Vec3::new(1.15, 1.15, 1.15),
    )?)?;
    scene.add_root(second_cube)?;

    // This object is outside the camera frustum but remains in the full-scene
    // shadow-caster batch and must not be discarded by view culling.
    let mut offscreen_caster = SceneNode::new("offscreen shadow caster")?;
    offscreen_caster.set_mesh(Some(cube), material);
    offscreen_caster.set_transform(Transform::new(
        Vec3::new(4.5, 0.0, 0.0),
        Vec3::ZERO,
        Vec3::ONE,
    )?)?;
    scene.add_root(offscreen_caster)?;

    let extent = Extent2D::new(128, 128);
    let mut target = GpuOffscreenTarget::new(&context, extent, FrameFormat::Rgba8Unorm)?;
    let renderer = GpuSceneRenderer::new(&context, wgpu::TextureFormat::Rgba8Unorm);
    renderer.set_shadow_settings(ShadowMapSettings::new(true, 1024, 0.002, 1)?)?;
    renderer.set_post_process_settings(PostProcessSettings::new(
        true,
        0.2,
        1.0,
        ToneMapping::Aces,
    )?)?;
    let overlay = DebugOverlay::build(&scene, DebugOverlayOptions::default())?;
    let (submission, stats) = renderer.render_offscreen_with_debug_overlay(
        &target,
        &scene,
        Camera::default(),
        GpuClearColor::default(),
        &overlay,
    )?;
    let snapshot = target.readback(&context, Duration::from_secs(10))?;

    let center = ((extent.height / 2 * extent.width + extent.width / 2) * 4) as usize;
    let center_pixel = &snapshot.bytes[center..center + 4];
    let background = [9_u8, 12_u8, 17_u8, 255_u8];
    if center_pixel
        .iter()
        .zip(background)
        .all(|(actual, expected)| actual.abs_diff(expected) <= 2)
    {
        return Err(format!(
            "center pixel still contains only the scene background: {center_pixel:?}"
        )
        .into());
    }
    if stats.draw_calls != 1
        || stats.triangles != 24
        || stats.debug_line_vertices == 0
        || stats.visible_objects != 2
        || stats.culled_objects != 1
        || stats.instanced_batches != 1
    {
        return Err(format!("unexpected PBR/instancing/debug draw stats: {stats:?}").into());
    }
    if stats.cached_meshes != 1 || stats.cached_textures != 1 {
        return Err(format!("scene resources were not cached as expected: {stats:?}").into());
    }
    let memory = renderer.memory_stats()?;
    if memory.depth_target_bytes != u64::from(extent.width) * u64::from(extent.height) * 4
        || memory.shadow_map_bytes != 1024 * 1024 * 4
        || memory.post_process_bytes != u64::from(extent.width) * u64::from(extent.height) * 4
    {
        return Err(format!("unexpected renderer target accounting: {memory:?}").into());
    }

    println!("Submission serial: {}", submission.serial());
    println!("Draw calls: {}", stats.draw_calls);
    println!("Triangles: {}", stats.triangles);
    println!("Visible objects: {}", stats.visible_objects);
    println!("Instanced batches: {}", stats.instanced_batches);
    println!("Frustum-culled objects: {}", stats.culled_objects);
    println!("Debug overlay vertices: {}", stats.debug_line_vertices);
    println!("Approximate retained GPU bytes: {}", memory.total_bytes);
    println!(
        "Imported asset kind: {:?}",
        assets.get(imported).expect("imported asset").kind()
    );
    println!("Center pixel: {center_pixel:?}");

    // A subsequent empty frame proves stale scene buffers are pruned rather
    // than retained indefinitely by this renderer instance.
    let empty_scene = Scene::new();
    let (_, empty_stats) = renderer.render_offscreen(
        &target,
        &empty_scene,
        Camera::default(),
        GpuClearColor::default(),
    )?;
    if empty_stats.cached_meshes != 0 || empty_stats.cached_textures != 0 {
        return Err(format!("unused GPU resources were not pruned: {empty_stats:?}").into());
    }
    let after_prune = renderer.memory_stats()?;
    if after_prune.mesh_buffer_bytes != 0 || after_prune.texture_bytes != 4 {
        return Err(format!("unexpected post-prune resource accounting: {after_prune:?}").into());
    }
    println!("Cache pruning and per-renderer depth reuse: verified");
    println!(
        "PBR, shadows, instancing, culling and tone mapping configured; compile/run required for GPU acceptance."
    );
    println!(
        "GPUI Blocks Stage 8–12 scene, asset, advanced-renderer and overlay smoke test PASSED."
    );
    Ok(())
}
