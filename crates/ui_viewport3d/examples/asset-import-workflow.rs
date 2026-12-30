use std::thread;
use std::time::{Duration, Instant};
use ui_viewport3d::{AssetCatalog, AssetImportEvent, AssetImportRequest, AssetImportService};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut service = AssetImportService::new(2, 16)?;
    let mut catalog = AssetCatalog::new();
    let request = AssetImportRequest::obj(
        "assets/triangle.obj",
        "Triangle",
        b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n".to_vec(),
    );
    let job_id = service.submit(request)?;
    let deadline = Instant::now() + Duration::from_secs(3);

    loop {
        for event in service.poll_events()? {
            match event {
                AssetImportEvent::Completed {
                    job_id: completed,
                    record,
                } if completed == job_id => {
                    let id = catalog.insert_prepared(record)?;
                    println!(
                        "Committed imported asset {} (catalog size {})",
                        id.get(),
                        catalog.len()
                    );
                    return Ok(());
                }
                AssetImportEvent::Failed {
                    job_id: failed,
                    error,
                } if failed == job_id => {
                    return Err(error.into());
                }
                AssetImportEvent::Cancelled { job_id: cancelled } if cancelled == job_id => {
                    return Err("asset import was cancelled".into());
                }
                _ => {}
            }
        }
        if Instant::now() >= deadline {
            return Err("asset import timed out".into());
        }
        thread::sleep(Duration::from_millis(5));
    }
}
