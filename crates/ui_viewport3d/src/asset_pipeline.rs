//! Bounded host-integrated asset import worker pool.
//!
//! The service accepts owned bytes only. File dialogs, filesystem permissions,
//! URI resolution, network transfers, GPU upload and catalog publication remain
//! in the host application. A completed record is committed with
//! `AssetCatalog::insert_prepared` on the application's chosen thread.

use crate::{AssetCatalog, AssetError, AssetFormat, AssetRecord};
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

const MAX_IMPORT_BYTES: usize = 256 * 1024 * 1024;
const MAX_WORKERS: usize = 8;
const MAX_QUEUE_CAPACITY: usize = 4096;
const MAX_PENDING_IMPORT_BYTES: usize = 512 * 1024 * 1024;
static NEXT_IMPORT_JOB_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AssetImportJobId(u64);

impl AssetImportJobId {
    pub const fn get(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetImportStage {
    Validating,
    Decoding,
    ReadyToCommit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssetImportProgress {
    pub stage: AssetImportStage,
    pub completed_bytes: usize,
    pub total_bytes: usize,
}

#[derive(Clone, Debug)]
pub enum AssetImportEvent {
    Started {
        job_id: AssetImportJobId,
        total_bytes: usize,
    },
    Progress {
        job_id: AssetImportJobId,
        progress: AssetImportProgress,
    },
    Completed {
        job_id: AssetImportJobId,
        record: AssetRecord,
    },
    Failed {
        job_id: AssetImportJobId,
        error: AssetError,
    },
    Cancelled {
        job_id: AssetImportJobId,
    },
}

impl AssetImportEvent {
    pub const fn job_id(&self) -> AssetImportJobId {
        match self {
            Self::Started { job_id, .. }
            | Self::Progress { job_id, .. }
            | Self::Completed { job_id, .. }
            | Self::Failed { job_id, .. }
            | Self::Cancelled { job_id } => *job_id,
        }
    }

    pub const fn is_terminal(&self) -> bool {
        matches!(
            self,
            Self::Completed { .. } | Self::Failed { .. } | Self::Cancelled { .. }
        )
    }
}

#[derive(Clone, Debug)]
pub enum AssetImportInput {
    Obj,
    Image {
        format: AssetFormat,
    },
    Gltf {
        format: AssetFormat,
        external_buffers: BTreeMap<String, Vec<u8>>,
    },
}

#[derive(Clone, Debug)]
pub struct AssetImportRequest {
    pub source: String,
    pub display_name: String,
    pub input: AssetImportInput,
    pub bytes: Vec<u8>,
}

impl AssetImportRequest {
    pub fn obj(source: impl Into<String>, display_name: impl Into<String>, bytes: Vec<u8>) -> Self {
        Self {
            source: source.into(),
            display_name: display_name.into(),
            input: AssetImportInput::Obj,
            bytes,
        }
    }

    pub fn image(
        source: impl Into<String>,
        display_name: impl Into<String>,
        format: AssetFormat,
        bytes: Vec<u8>,
    ) -> Self {
        Self {
            source: source.into(),
            display_name: display_name.into(),
            input: AssetImportInput::Image { format },
            bytes,
        }
    }

    pub fn gltf(
        source: impl Into<String>,
        display_name: impl Into<String>,
        format: AssetFormat,
        bytes: Vec<u8>,
        external_buffers: BTreeMap<String, Vec<u8>>,
    ) -> Self {
        Self {
            source: source.into(),
            display_name: display_name.into(),
            input: AssetImportInput::Gltf {
                format,
                external_buffers,
            },
            bytes,
        }
    }

    pub fn total_bytes(&self) -> Result<usize, AssetPipelineError> {
        let mut total = self.bytes.len();
        if let AssetImportInput::Gltf {
            external_buffers, ..
        } = &self.input
        {
            for (uri, buffer) in external_buffers {
                total = total
                    .checked_add(uri.len())
                    .and_then(|value| value.checked_add(buffer.len()))
                    .ok_or(AssetPipelineError::RequestTooLarge)?;
            }
        }
        if total > MAX_IMPORT_BYTES {
            return Err(AssetPipelineError::RequestTooLarge);
        }
        Ok(total)
    }

    fn validate(&self) -> Result<usize, AssetPipelineError> {
        if self.source.trim().is_empty()
            || self.display_name.trim().is_empty()
            || self.bytes.is_empty()
        {
            return Err(AssetPipelineError::InvalidRequest);
        }
        match &self.input {
            AssetImportInput::Obj => {}
            AssetImportInput::Image {
                format: AssetFormat::Png | AssetFormat::Jpeg,
            } => {}
            AssetImportInput::Gltf {
                format: AssetFormat::Gltf2 | AssetFormat::Glb2,
                ..
            } => {}
            _ => return Err(AssetPipelineError::InvalidRequest),
        }
        self.total_bytes()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssetPipelineError {
    InvalidWorkerCount,
    InvalidQueueCapacity,
    InvalidRequest,
    RequestTooLarge,
    PendingBudgetExceeded,
    QueueFull,
    ServiceClosed,
    JobIdExhausted,
    StatePoisoned,
    WorkerSpawn(String),
}

impl fmt::Display for AssetPipelineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidWorkerCount => formatter.write_str("asset import worker count must be between 1 and 8"),
            Self::InvalidQueueCapacity => formatter.write_str("asset import queue capacity must be between 1 and 4096"),
            Self::InvalidRequest => formatter.write_str("asset import request metadata or format is invalid"),
            Self::RequestTooLarge => formatter.write_str("asset import request exceeds the 256 MiB combined byte limit"),
            Self::PendingBudgetExceeded => formatter.write_str("pending imports exceed the 512 MiB aggregate byte budget; drain events or wait for workers"),
            Self::QueueFull => formatter.write_str("asset import queue is full; retry after draining completed events"),
            Self::ServiceClosed => formatter.write_str("asset import service is shutting down"),
            Self::JobIdExhausted => formatter.write_str("asset import job identifier space is exhausted"),
            Self::StatePoisoned => formatter.write_str("asset import service state lock was poisoned"),
            Self::WorkerSpawn(message) => write!(formatter, "could not start asset import worker: {message}"),
        }
    }
}

impl std::error::Error for AssetPipelineError {}

struct AssetImportTask {
    job_id: AssetImportJobId,
    request: AssetImportRequest,
    total_bytes: usize,
}

type ImportJobMap = Arc<Mutex<std::collections::HashMap<AssetImportJobId, (usize, bool)>>>;

/// Bounded import pool. `submit` never blocks when the queue is full, and
/// `poll_events` is non-blocking so it can be called from a GPUI application loop.
pub struct AssetImportService {
    sender: Option<SyncSender<AssetImportTask>>,
    receiver: Option<Receiver<AssetImportEvent>>,
    workers: Vec<JoinHandle<()>>,
    cancellations: Arc<Mutex<HashSet<AssetImportJobId>>>,
    jobs: ImportJobMap,
    pending_bytes: Arc<std::sync::atomic::AtomicUsize>,
    shutdown: Arc<AtomicBool>,
}

impl AssetImportService {
    pub fn new(worker_count: usize, queue_capacity: usize) -> Result<Self, AssetPipelineError> {
        if !(1..=MAX_WORKERS).contains(&worker_count) {
            return Err(AssetPipelineError::InvalidWorkerCount);
        }
        if !(1..=MAX_QUEUE_CAPACITY).contains(&queue_capacity) {
            return Err(AssetPipelineError::InvalidQueueCapacity);
        }
        let (task_sender, task_receiver) = mpsc::sync_channel::<AssetImportTask>(queue_capacity);
        // Each accepted request can emit five lifecycle records. Reserve room
        // for the queued backlog plus every active worker so a completed task
        // can always publish its terminal event before the host's next poll.
        let event_capacity = queue_capacity
            .saturating_add(worker_count)
            .saturating_mul(5)
            .max(1);
        let (event_sender, event_receiver) = mpsc::sync_channel::<AssetImportEvent>(event_capacity);
        let shared_receiver = Arc::new(Mutex::new(task_receiver));
        let cancellations = Arc::new(Mutex::new(HashSet::new()));
        let jobs = Arc::new(Mutex::new(std::collections::HashMap::new()));
        let pending_bytes = Arc::new(AtomicUsize::new(0));
        let shutdown = Arc::new(AtomicBool::new(false));
        let mut workers = Vec::with_capacity(worker_count);

        for worker_index in 0..worker_count {
            let receiver = Arc::clone(&shared_receiver);
            let events = event_sender.clone();
            let cancelled = Arc::clone(&cancellations);
            let job_states = Arc::clone(&jobs);
            let stopping = Arc::clone(&shutdown);
            match thread::Builder::new()
                .name(format!("gpui-asset-import-{worker_index}"))
                .spawn(move || {
                    worker_loop(receiver, events, cancelled, job_states, stopping);
                }) {
                Ok(worker) => workers.push(worker),
                Err(error) => {
                    shutdown.store(true, Ordering::Release);
                    drop(task_sender);
                    drop(event_receiver);
                    for worker in workers {
                        let _ = worker.join();
                    }
                    return Err(AssetPipelineError::WorkerSpawn(error.to_string()));
                }
            }
        }
        drop(event_sender);
        Ok(Self {
            sender: Some(task_sender),
            receiver: Some(event_receiver),
            workers,
            cancellations,
            jobs,
            pending_bytes,
            shutdown,
        })
    }

    pub fn submit(
        &self,
        request: AssetImportRequest,
    ) -> Result<AssetImportJobId, AssetPipelineError> {
        let total_bytes = request.validate()?;
        if self.shutdown.load(Ordering::Acquire) {
            return Err(AssetPipelineError::ServiceClosed);
        }
        let job_id = NEXT_IMPORT_JOB_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                value.checked_add(1)
            })
            .map(AssetImportJobId)
            .map_err(|_| AssetPipelineError::JobIdExhausted)?;
        self.pending_bytes
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(total_bytes)
                    .filter(|next| *next <= MAX_PENDING_IMPORT_BYTES)
            })
            .map_err(|_| AssetPipelineError::PendingBudgetExceeded)?;
        let mut jobs = self.jobs.lock().map_err(|_| {
            self.pending_bytes.fetch_sub(total_bytes, Ordering::AcqRel);
            AssetPipelineError::StatePoisoned
        })?;
        jobs.insert(job_id, (total_bytes, false));
        drop(jobs);
        let task = AssetImportTask {
            job_id,
            request,
            total_bytes,
        };
        let Some(sender) = self.sender.as_ref() else {
            self.remove_job_reservation(job_id);
            return Err(AssetPipelineError::ServiceClosed);
        };
        match sender.try_send(task) {
            Ok(()) => Ok(job_id),
            Err(TrySendError::Full(_)) => {
                self.remove_job_reservation(job_id);
                Err(AssetPipelineError::QueueFull)
            }
            Err(TrySendError::Disconnected(_)) => {
                self.remove_job_reservation(job_id);
                Err(AssetPipelineError::ServiceClosed)
            }
        }
    }

    /// Mark a queued or running job as cancelled. A job already completed by a
    /// worker returns `false`. Decoders are not forcefully interrupted.
    pub fn cancel(&self, job_id: AssetImportJobId) -> Result<bool, AssetPipelineError> {
        let jobs = self
            .jobs
            .lock()
            .map_err(|_| AssetPipelineError::StatePoisoned)?;
        match jobs.get(&job_id) {
            Some((_, false)) => {
                self.cancellations
                    .lock()
                    .map_err(|_| AssetPipelineError::StatePoisoned)?
                    .insert(job_id);
                Ok(true)
            }
            Some((_, true)) | None => Ok(false),
        }
    }

    /// Drain all currently available events without blocking.
    pub fn poll_events(&mut self) -> Result<Vec<AssetImportEvent>, AssetPipelineError> {
        let receiver = self
            .receiver
            .as_ref()
            .ok_or(AssetPipelineError::ServiceClosed)?;
        let mut events = Vec::new();
        while let Ok(event) = receiver.try_recv() {
            if event.is_terminal() {
                self.remove_job_reservation(event.job_id());
                self.cancellations
                    .lock()
                    .map_err(|_| AssetPipelineError::StatePoisoned)?
                    .remove(&event.job_id());
            }
            events.push(event);
        }
        Ok(events)
    }

    /// Includes completed records that have not yet been drained by `poll_events`.
    pub fn queued_or_running_count(&self) -> Result<usize, AssetPipelineError> {
        Ok(self
            .jobs
            .lock()
            .map_err(|_| AssetPipelineError::StatePoisoned)?
            .len())
    }

    /// Encoded bytes reserved by queued, running and uncollected completed jobs.
    pub fn pending_bytes(&self) -> usize {
        self.pending_bytes.load(Ordering::Acquire)
    }

    fn remove_job_reservation(&self, job_id: AssetImportJobId) {
        if let Ok(mut jobs) = self.jobs.lock()
            && let Some((bytes, _)) = jobs.remove(&job_id)
        {
            self.pending_bytes.fetch_sub(bytes, Ordering::AcqRel);
        }
    }
}

impl Drop for AssetImportService {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        drop(self.sender.take());
        drop(self.receiver.take());
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

fn worker_loop(
    receiver: Arc<Mutex<Receiver<AssetImportTask>>>,
    events: SyncSender<AssetImportEvent>,
    cancellations: Arc<Mutex<HashSet<AssetImportJobId>>>,
    jobs: ImportJobMap,
    shutdown: Arc<AtomicBool>,
) {
    loop {
        let task = {
            let Ok(receiver) = receiver.lock() else {
                return;
            };
            match receiver.recv() {
                Ok(task) => task,
                Err(_) => return,
            }
        };
        if shutdown.load(Ordering::Acquire) {
            return;
        }
        if is_cancelled(task.job_id, &cancellations) {
            finish_job(task.job_id, &jobs);
            if events
                .send(AssetImportEvent::Cancelled {
                    job_id: task.job_id,
                })
                .is_err()
            {
                return;
            }
            continue;
        }
        if events
            .send(AssetImportEvent::Started {
                job_id: task.job_id,
                total_bytes: task.total_bytes,
            })
            .is_err()
        {
            return;
        }
        if events
            .send(AssetImportEvent::Progress {
                job_id: task.job_id,
                progress: AssetImportProgress {
                    stage: AssetImportStage::Validating,
                    completed_bytes: 0,
                    total_bytes: task.total_bytes,
                },
            })
            .is_err()
        {
            return;
        }
        if events
            .send(AssetImportEvent::Progress {
                job_id: task.job_id,
                progress: AssetImportProgress {
                    stage: AssetImportStage::Decoding,
                    completed_bytes: 0,
                    total_bytes: task.total_bytes,
                },
            })
            .is_err()
        {
            return;
        }
        let result = import_request(task.request);
        if shutdown.load(Ordering::Acquire) {
            return;
        }
        if is_cancelled(task.job_id, &cancellations) {
            finish_job(task.job_id, &jobs);
            if events
                .send(AssetImportEvent::Cancelled {
                    job_id: task.job_id,
                })
                .is_err()
            {
                return;
            }
            continue;
        }
        finish_job(task.job_id, &jobs);
        let terminal = match result {
            Ok(record) => AssetImportEvent::Completed {
                job_id: task.job_id,
                record,
            },
            Err(error) => AssetImportEvent::Failed {
                job_id: task.job_id,
                error,
            },
        };
        if events
            .send(AssetImportEvent::Progress {
                job_id: task.job_id,
                progress: AssetImportProgress {
                    stage: AssetImportStage::ReadyToCommit,
                    completed_bytes: task.total_bytes,
                    total_bytes: task.total_bytes,
                },
            })
            .is_err()
        {
            return;
        }
        if events.send(terminal).is_err() {
            return;
        }
    }
}

fn is_cancelled(
    job_id: AssetImportJobId,
    cancellations: &Arc<Mutex<HashSet<AssetImportJobId>>>,
) -> bool {
    match cancellations.lock() {
        Ok(set) => set.contains(&job_id),
        Err(_) => true,
    }
}

fn finish_job(job_id: AssetImportJobId, jobs: &ImportJobMap) {
    if let Ok(mut jobs) = jobs.lock()
        && let Some((_, finished)) = jobs.get_mut(&job_id)
    {
        *finished = true;
    }
}

fn import_request(request: AssetImportRequest) -> Result<AssetRecord, AssetError> {
    let mut catalog = AssetCatalog::new();
    let id = match request.input {
        AssetImportInput::Obj => {
            catalog.import_obj(request.source, request.display_name, &request.bytes)?
        }
        AssetImportInput::Image { format } => {
            catalog.import_image(request.source, request.display_name, format, &request.bytes)?
        }
        AssetImportInput::Gltf {
            format,
            external_buffers,
        } => catalog.import_gltf(
            request.source,
            request.display_name,
            format,
            &request.bytes,
            &external_buffers,
        )?,
    };
    catalog.get(id).cloned().ok_or(AssetError::AssetNotFound)
}

#[cfg(test)]
mod tests {
    use super::{AssetImportEvent, AssetImportRequest, AssetImportService, AssetPipelineError};
    use crate::{AssetCatalog, AssetFormat};
    use std::thread;
    use std::time::{Duration, Instant};

    const TRIANGLE_OBJ: &[u8] = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";

    #[test]
    fn imports_on_worker_and_host_commits_prepared_record() {
        let mut service = AssetImportService::new(1, 2).expect("service");
        let request =
            AssetImportRequest::obj("assets/triangle.obj", "Triangle", TRIANGLE_OBJ.to_vec());
        let job = service.submit(request).expect("submit");
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut completed = None;
        while completed.is_none() {
            for event in service.poll_events().expect("events") {
                match event {
                    AssetImportEvent::Completed { job_id, record } if job_id == job => {
                        completed = Some(record)
                    }
                    AssetImportEvent::Failed { error, .. } => panic!("import failed: {error}"),
                    _ => {}
                }
            }
            assert!(Instant::now() < deadline, "worker did not finish");
            if completed.is_none() {
                thread::sleep(Duration::from_millis(5));
            }
        }
        let mut catalog = AssetCatalog::new();
        let id = catalog
            .insert_prepared(completed.expect("completed record"))
            .expect("commit");
        assert_eq!(
            catalog.get(id).expect("catalog record").format(),
            AssetFormat::WavefrontObj
        );
        assert_eq!(service.pending_bytes(), 0);
    }

    #[test]
    fn rejects_invalid_worker_and_queue_limits() {
        assert_eq!(
            AssetImportService::new(0, 1).err(),
            Some(AssetPipelineError::InvalidWorkerCount)
        );
        assert_eq!(
            AssetImportService::new(1, 0).err(),
            Some(AssetPipelineError::InvalidQueueCapacity)
        );
    }

    #[test]
    fn rejects_requests_with_empty_metadata_or_incompatible_format() {
        let service = AssetImportService::new(1, 1).expect("service");
        assert_eq!(
            service
                .submit(AssetImportRequest::obj(
                    "",
                    "Triangle",
                    TRIANGLE_OBJ.to_vec()
                ))
                .err(),
            Some(AssetPipelineError::InvalidRequest)
        );
        assert_eq!(
            service
                .submit(AssetImportRequest::image(
                    "a.png",
                    "A",
                    AssetFormat::Gltf2,
                    vec![1]
                ))
                .err(),
            Some(AssetPipelineError::InvalidRequest)
        );
        assert_eq!(service.pending_bytes(), 0);
    }
}
