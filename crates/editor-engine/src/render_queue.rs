//! Persistent sequential background Render Queue for `editor-engine`.
//!
//! Stores queue state atomically in `render-queue.json` (temp file + sync + rename) so queued,
//! completed, failed, and cancelled jobs survive application restarts. Runs one export job at a
//! time on a dedicated worker thread without blocking active editing, emitting structured status
//! and progress events and tearing down cleanly with zero leaked threads or GPU handles.

use crate::export::{
    ExportAudioCodec, ExportCodec, ExportHdr, ExportHooks, ExportOptions, ExportProgress,
    ExportSummary, export_project_with_alpha_hooks,
};
use editor_core::project::RenderProject;
use editor_gpu::device::Gpu;
use editor_types::{AlphaMode, RenderQueueJobStatus};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

pub const RENDER_QUEUE_SCHEMA_VERSION: u32 = 1;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RenderQueueJobSpec {
    pub name: String,
    #[serde(default)]
    pub project_id: Option<String>,
    pub project_json: String,
    #[serde(default)]
    pub media_files: HashMap<String, PathBuf>,
    pub out_path: PathBuf,
    pub codec: String,
    pub audio_codec: String,
    #[serde(default = "default_alpha_str")]
    pub alpha_mode: String,
    #[serde(default)]
    pub hdr: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default = "default_bpp")]
    pub bits_per_pixel: f64,
    #[serde(default)]
    pub bit_rate: Option<i64>,
    #[serde(default = "default_audio_bitrate")]
    pub audio_bit_rate: i64,
    #[serde(default)]
    pub from_frame: Option<i64>,
    #[serde(default)]
    pub to_frame: Option<i64>,
    #[serde(default = "default_overwrite")]
    pub overwrite: bool,
}

fn default_alpha_str() -> String {
    AlphaMode::None.as_str().to_string()
}

fn default_bpp() -> f64 {
    0.25
}

fn default_audio_bitrate() -> i64 {
    192_000
}

fn default_overwrite() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RenderQueueJob {
    pub id: String,
    pub spec: RenderQueueJobSpec,
    pub status: String,
    #[serde(default)]
    pub done_frames: usize,
    #[serde(default)]
    pub total_frames: usize,
    #[serde(default)]
    pub progress: f64,
    #[serde(default)]
    pub fps: f64,
    #[serde(default)]
    pub elapsed_ms: u64,
    #[serde(default)]
    pub eta_ms: Option<u64>,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub error: Option<String>,
    pub created_at_ms: u64,
    #[serde(default)]
    pub started_at_ms: Option<u64>,
    #[serde(default)]
    pub finished_at_ms: Option<u64>,
}

impl RenderQueueJob {
    pub fn status_enum(&self) -> RenderQueueJobStatus {
        RenderQueueJobStatus::parse(&self.status).unwrap_or(RenderQueueJobStatus::Failed)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RenderQueueSnapshot {
    pub version: u32,
    pub paused: bool,
    pub active_job_id: Option<String>,
    pub jobs: Vec<RenderQueueJob>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RenderQueueEvent {
    JobAdded {
        job_id: String,
    },
    JobStarted {
        job_id: String,
    },
    JobProgress {
        job_id: String,
        done_frames: usize,
        total_frames: usize,
        progress: f64,
        fps: f64,
        elapsed_ms: u64,
        eta_ms: Option<u64>,
    },
    JobCompleted {
        job_id: String,
        out_path: PathBuf,
        bytes: u64,
        frames: usize,
        elapsed_ms: u64,
    },
    JobFailed {
        job_id: String,
        error: String,
    },
    JobCancelled {
        job_id: String,
    },
    QueuePausedChanged {
        paused: bool,
    },
    QueueUpdated,
}

#[derive(Clone, Debug)]
pub struct ExecutedJobOutput {
    pub path: PathBuf,
    pub frames: usize,
    pub bytes: u64,
    pub elapsed_ms: u64,
}

pub trait RenderJobExecutor: Send + Sync + 'static {
    fn execute(
        &self,
        spec: &RenderQueueJobSpec,
        cancel: &AtomicBool,
        on_progress: &mut dyn FnMut(ExportProgress),
    ) -> Result<ExecutedJobOutput, String>;
}

#[derive(Default)]
pub struct DefaultExportExecutor {
    hooks: ExportHooks,
}

impl DefaultExportExecutor {
    pub fn new(hooks: ExportHooks) -> Self {
        Self { hooks }
    }
}

impl RenderJobExecutor for DefaultExportExecutor {
    fn execute(
        &self,
        spec: &RenderQueueJobSpec,
        cancel: &AtomicBool,
        on_progress: &mut dyn FnMut(ExportProgress),
    ) -> Result<ExecutedJobOutput, String> {
        let project = RenderProject::parse(&spec.project_json).map_err(|e| e.0)?;
        let codec = ExportCodec::from_str_id(&spec.codec)
            .ok_or_else(|| format!("unsupported export codec: {}", spec.codec))?;
        let audio_codec = ExportAudioCodec::from_str_id(&spec.audio_codec)
            .ok_or_else(|| format!("unsupported audio codec: {}", spec.audio_codec))?;
        let alpha_mode = AlphaMode::parse(&spec.alpha_mode)
            .ok_or_else(|| format!("unsupported alpha mode: {}", spec.alpha_mode))?;
        let hdr = spec
            .hdr
            .as_deref()
            .map(|h| ExportHdr::from_str_id(h).ok_or_else(|| format!("unknown HDR transfer: {h}")))
            .transpose()?;
        let from = spec.from_frame.unwrap_or(0).max(0);
        let to = spec
            .to_frame
            .unwrap_or_else(|| project.length_in_frames())
            .max(from);
        if to <= from {
            return Err(format!("empty export frame range {from}..{to}"));
        }
        let size = match (spec.width, spec.height) {
            (Some(w), Some(h)) => Some((w, h)),
            (None, None) => None,
            _ => return Err("width and height must both be set or both omitted".into()),
        };
        if let Some(parent) = spec.out_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("create output parent directory: {e}"))?;
        }
        if spec.overwrite && !codec.is_image_sequence() && spec.out_path.is_file() {
            std::fs::remove_file(&spec.out_path)
                .map_err(|e| format!("remove existing output {}: {e}", spec.out_path.display()))?;
        }
        let mut media_files: HashMap<String, PathBuf> = project
            .media
            .iter()
            .map(|(k, v)| (k.clone(), PathBuf::from(v)))
            .collect();
        media_files.extend(spec.media_files.clone());

        let options = ExportOptions {
            codec,
            audio_codec,
            bits_per_pixel: spec.bits_per_pixel,
            bit_rate: spec.bit_rate,
            audio_bit_rate: spec.audio_bit_rate,
            size,
            hdr,
        };
        // Dedicated GPU instance dropped on exit so background queue never leaks GPU handles.
        let gpu = Gpu::new(false)?;
        let summary: ExportSummary = export_project_with_alpha_hooks(
            &gpu,
            &project,
            media_files,
            from..to,
            &spec.out_path,
            &options,
            alpha_mode,
            &self.hooks,
            cancel,
            on_progress,
        )?;
        Ok(ExecutedJobOutput {
            path: summary.path,
            frames: summary.frames,
            bytes: summary.bytes,
            elapsed_ms: summary.elapsed_ms,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedRenderQueue {
    version: u32,
    paused: bool,
    jobs: Vec<RenderQueueJob>,
}

type Listener = Arc<dyn Fn(RenderQueueEvent) + Send + Sync>;

struct QueueState {
    paused: bool,
    shutdown: bool,
    active_job_id: Option<String>,
    active_cancel: Option<Arc<AtomicBool>>,
    jobs: Vec<RenderQueueJob>,
    listeners: Vec<Listener>,
}

struct RenderQueueInner {
    store_path: PathBuf,
    state: Mutex<QueueState>,
    wake: Condvar,
    next_id: AtomicU64,
    write_seq: AtomicU64,
}

impl RenderQueueInner {
    fn snapshot_locked(&self, st: &QueueState) -> RenderQueueSnapshot {
        RenderQueueSnapshot {
            version: RENDER_QUEUE_SCHEMA_VERSION,
            paused: st.paused,
            active_job_id: st.active_job_id.clone(),
            jobs: st.jobs.clone(),
        }
    }

    fn persist_snapshot(&self, snapshot: &PersistedRenderQueue) -> Result<(), String> {
        if let Some(parent) = self.store_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("create render queue dir {}: {e}", parent.display()))?;
        }
        let seq = self.write_seq.fetch_add(1, Ordering::Relaxed);
        let file_name = self
            .store_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("render-queue.json");
        let tmp_path = self
            .store_path
            .with_file_name(format!("{file_name}.tmp.{}.{seq}", std::process::id()));
        let json = serde_json::to_vec_pretty(snapshot)
            .map_err(|e| format!("serialize render queue: {e}"))?;
        {
            let mut file = std::fs::File::create(&tmp_path)
                .map_err(|e| format!("create render queue temp {}: {e}", tmp_path.display()))?;
            file.write_all(&json)
                .map_err(|e| format!("write render queue temp: {e}"))?;
            file.sync_all()
                .map_err(|e| format!("sync render queue temp: {e}"))?;
        }
        if let Err(first_err) = std::fs::rename(&tmp_path, &self.store_path) {
            // Windows rename may fail when replacing an existing destination file.
            if self.store_path.exists() {
                let _ = std::fs::remove_file(&self.store_path);
                if let Err(second_err) = std::fs::rename(&tmp_path, &self.store_path) {
                    let _ = std::fs::remove_file(&tmp_path);
                    return Err(format!(
                        "replace render queue {}: {first_err} / {second_err}",
                        self.store_path.display()
                    ));
                }
            } else {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(format!(
                    "rename render queue {}: {first_err}",
                    self.store_path.display()
                ));
            }
        }
        Ok(())
    }

    fn persist_from_locked(&self, st: &QueueState) -> Result<(), String> {
        let data = PersistedRenderQueue {
            version: RENDER_QUEUE_SCHEMA_VERSION,
            paused: st.paused,
            jobs: st.jobs.clone(),
        };
        self.persist_snapshot(&data)
    }

    fn emit(&self, event: RenderQueueEvent) {
        let listeners: Vec<Listener> = self
            .state
            .lock()
            .map(|st| st.listeners.clone())
            .unwrap_or_default();
        for l in listeners {
            l(event.clone());
        }
    }
}

pub struct RenderQueue {
    inner: Arc<RenderQueueInner>,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl RenderQueue {
    /// Opens (or creates) a persistent render queue backed by `store_path` and starts its
    /// sequential background worker thread.
    pub fn open(store_path: impl Into<PathBuf>) -> Result<Self, String> {
        Self::open_with_executor(store_path, Arc::new(DefaultExportExecutor::default()), true)
    }

    /// Opens a persistent render queue with custom `ExportHooks` (extension color spaces, stages, etc.).
    pub fn open_with_hooks(
        store_path: impl Into<PathBuf>,
        hooks: ExportHooks,
    ) -> Result<Self, String> {
        Self::open_with_executor(
            store_path,
            Arc::new(DefaultExportExecutor::new(hooks)),
            true,
        )
    }

    /// Opens a persistent render queue with a custom job executor (used by tests and custom hosts).
    pub fn open_with_executor(
        store_path: impl Into<PathBuf>,
        executor: Arc<dyn RenderJobExecutor>,
        start_worker: bool,
    ) -> Result<Self, String> {
        let store_path = store_path.into();
        let (paused, jobs, mut dirty) = load_persisted_queue(&store_path)?;
        let mut recovered_jobs = Vec::with_capacity(jobs.len());
        for mut job in jobs {
            if job.status_enum() == RenderQueueJobStatus::Running {
                job.status = RenderQueueJobStatus::Failed.as_str().to_string();
                job.error = Some("Interrupted before completion".to_string());
                job.finished_at_ms = Some(now_ms());
                dirty = true;
            }
            recovered_jobs.push(job);
        }
        let max_seq = recovered_jobs
            .iter()
            .filter_map(|j| j.id.strip_prefix("rq-").and_then(|s| s.parse::<u64>().ok()))
            .max()
            .unwrap_or(0);
        let inner = Arc::new(RenderQueueInner {
            store_path,
            state: Mutex::new(QueueState {
                paused,
                shutdown: false,
                active_job_id: None,
                active_cancel: None,
                jobs: recovered_jobs,
                listeners: Vec::new(),
            }),
            wake: Condvar::new(),
            next_id: AtomicU64::new(max_seq + 1),
            write_seq: AtomicU64::new(1),
        });
        if dirty {
            let guard = inner
                .state
                .lock()
                .map_err(|_| "render queue lock poisoned".to_string())?;
            inner.persist_from_locked(&guard)?;
        }
        let handle = if start_worker {
            let worker_inner = Arc::clone(&inner);
            let h = std::thread::Builder::new()
                .name("render-queue-worker".into())
                .spawn(move || worker_loop(worker_inner, executor))
                .map_err(|e| format!("spawn render queue worker: {e}"))?;
            Some(h)
        } else {
            None
        };
        Ok(Self {
            inner,
            worker: Mutex::new(handle),
        })
    }

    pub fn store_path(&self) -> &Path {
        &self.inner.store_path
    }

    pub fn subscribe(&self, listener: Listener) {
        if let Ok(mut guard) = self.inner.state.lock() {
            guard.listeners.push(listener);
        }
    }

    pub fn snapshot(&self) -> RenderQueueSnapshot {
        match self.inner.state.lock() {
            Ok(guard) => self.inner.snapshot_locked(&guard),
            Err(_) => RenderQueueSnapshot {
                version: RENDER_QUEUE_SCHEMA_VERSION,
                paused: false,
                active_job_id: None,
                jobs: Vec::new(),
            },
        }
    }

    pub fn enqueue(&self, spec: RenderQueueJobSpec) -> Result<RenderQueueJob, String> {
        let id = format!("rq-{}", self.inner.next_id.fetch_add(1, Ordering::Relaxed));
        let job = RenderQueueJob {
            id: id.clone(),
            spec,
            status: RenderQueueJobStatus::Queued.as_str().to_string(),
            done_frames: 0,
            total_frames: 0,
            progress: 0.0,
            fps: 0.0,
            elapsed_ms: 0,
            eta_ms: None,
            bytes: 0,
            error: None,
            created_at_ms: now_ms(),
            started_at_ms: None,
            finished_at_ms: None,
        };
        {
            let mut guard = self
                .inner
                .state
                .lock()
                .map_err(|_| "render queue lock poisoned".to_string())?;
            guard.jobs.push(job.clone());
            self.inner.persist_from_locked(&guard)?;
            self.inner.wake.notify_all();
        }
        self.inner.emit(RenderQueueEvent::JobAdded { job_id: id });
        Ok(job)
    }

    pub fn remove(&self, job_id: &str) -> Result<bool, String> {
        let removed = {
            let mut guard = self
                .inner
                .state
                .lock()
                .map_err(|_| "render queue lock poisoned".to_string())?;
            if guard.active_job_id.as_deref() == Some(job_id)
                && let Some(cancel) = guard.active_cancel.as_ref()
            {
                cancel.store(true, Ordering::Release);
            }
            let before = guard.jobs.len();
            guard.jobs.retain(|j| j.id != job_id);
            let changed = guard.jobs.len() != before;
            if changed {
                if guard.active_job_id.as_deref() == Some(job_id) {
                    guard.active_job_id = None;
                }
                self.inner.persist_from_locked(&guard)?;
            }
            changed
        };
        if removed {
            self.inner.emit(RenderQueueEvent::QueueUpdated);
        }
        Ok(removed)
    }

    pub fn reorder(&self, job_id: &str, new_index: usize) -> Result<bool, String> {
        let moved = {
            let mut guard = self
                .inner
                .state
                .lock()
                .map_err(|_| "render queue lock poisoned".to_string())?;
            let Some(cur_idx) = guard.jobs.iter().position(|j| j.id == job_id) else {
                return Ok(false);
            };
            let target = new_index.min(guard.jobs.len().saturating_sub(1));
            if cur_idx == target {
                return Ok(false);
            }
            let item = guard.jobs.remove(cur_idx);
            guard.jobs.insert(target, item);
            self.inner.persist_from_locked(&guard)?;
            true
        };
        if moved {
            self.inner.emit(RenderQueueEvent::QueueUpdated);
        }
        Ok(moved)
    }

    pub fn move_job(&self, job_id: &str, delta: isize) -> Result<bool, String> {
        let target = {
            let guard = self
                .inner
                .state
                .lock()
                .map_err(|_| "render queue lock poisoned".to_string())?;
            let Some(cur) = guard.jobs.iter().position(|j| j.id == job_id) else {
                return Ok(false);
            };
            let next = cur as isize + delta;
            if next < 0 || next >= guard.jobs.len() as isize {
                return Ok(false);
            }
            next as usize
        };
        self.reorder(job_id, target)
    }

    pub fn set_paused(&self, paused: bool) -> Result<(), String> {
        let changed = {
            let mut guard = self
                .inner
                .state
                .lock()
                .map_err(|_| "render queue lock poisoned".to_string())?;
            if guard.paused == paused {
                false
            } else {
                guard.paused = paused;
                self.inner.persist_from_locked(&guard)?;
                if !paused {
                    self.inner.wake.notify_all();
                }
                true
            }
        };
        if changed {
            self.inner
                .emit(RenderQueueEvent::QueuePausedChanged { paused });
        }
        Ok(())
    }

    pub fn cancel(&self, job_id: &str) -> Result<bool, String> {
        let mut emit_cancelled = false;
        let cancelled = {
            let mut guard = self
                .inner
                .state
                .lock()
                .map_err(|_| "render queue lock poisoned".to_string())?;
            if guard.active_job_id.as_deref() == Some(job_id) {
                if let Some(flag) = guard.active_cancel.as_ref() {
                    flag.store(true, Ordering::Release);
                    true
                } else {
                    false
                }
            } else if let Some(job) = guard.jobs.iter_mut().find(|j| j.id == job_id) {
                if job.status_enum() == RenderQueueJobStatus::Queued {
                    job.status = RenderQueueJobStatus::Cancelled.as_str().to_string();
                    job.finished_at_ms = Some(now_ms());
                    self.inner.persist_from_locked(&guard)?;
                    emit_cancelled = true;
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };
        if emit_cancelled {
            self.inner.emit(RenderQueueEvent::JobCancelled {
                job_id: job_id.to_string(),
            });
        }
        Ok(cancelled)
    }

    pub fn retry(&self, job_id: &str) -> Result<bool, String> {
        let retried = {
            let mut guard = self
                .inner
                .state
                .lock()
                .map_err(|_| "render queue lock poisoned".to_string())?;
            let Some(job) = guard.jobs.iter_mut().find(|j| j.id == job_id) else {
                return Ok(false);
            };
            if !job.status_enum().is_terminal() {
                return Ok(false);
            }
            job.status = RenderQueueJobStatus::Queued.as_str().to_string();
            job.done_frames = 0;
            job.total_frames = 0;
            job.progress = 0.0;
            job.fps = 0.0;
            job.elapsed_ms = 0;
            job.eta_ms = None;
            job.bytes = 0;
            job.error = None;
            job.started_at_ms = None;
            job.finished_at_ms = None;
            self.inner.persist_from_locked(&guard)?;
            self.inner.wake.notify_all();
            true
        };
        if retried {
            self.inner.emit(RenderQueueEvent::QueueUpdated);
        }
        Ok(retried)
    }

    pub fn clear_completed(&self) -> Result<usize, String> {
        let removed = {
            let mut guard = self
                .inner
                .state
                .lock()
                .map_err(|_| "render queue lock poisoned".to_string())?;
            let before = guard.jobs.len();
            guard.jobs.retain(|j| !j.status_enum().is_terminal());
            let count = before - guard.jobs.len();
            if count > 0 {
                self.inner.persist_from_locked(&guard)?;
            }
            count
        };
        if removed > 0 {
            self.inner.emit(RenderQueueEvent::QueueUpdated);
        }
        Ok(removed)
    }

    pub fn clear_all(&self) -> Result<usize, String> {
        let removed = {
            let mut guard = self
                .inner
                .state
                .lock()
                .map_err(|_| "render queue lock poisoned".to_string())?;
            if let Some(cancel) = guard.active_cancel.as_ref() {
                cancel.store(true, Ordering::Release);
            }
            let count = guard.jobs.len();
            guard.jobs.clear();
            guard.active_job_id = None;
            if count > 0 {
                self.inner.persist_from_locked(&guard)?;
            }
            count
        };
        if removed > 0 {
            self.inner.emit(RenderQueueEvent::QueueUpdated);
        }
        Ok(removed)
    }

    /// Gracefully stops the background worker thread and cancels any active job without leaking threads.
    pub fn shutdown(&self) {
        if let Ok(mut guard) = self.inner.state.lock() {
            guard.shutdown = true;
            if let Some(cancel) = guard.active_cancel.as_ref() {
                cancel.store(true, Ordering::Release);
            }
            self.inner.wake.notify_all();
        }
        if let Ok(mut slot) = self.worker.lock()
            && let Some(handle) = slot.take()
        {
            let _ = handle.join();
        }
    }
}

impl Drop for RenderQueue {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn load_persisted_queue(path: &Path) -> Result<(bool, Vec<RenderQueueJob>, bool), String> {
    if !path.exists() {
        return Ok((false, Vec::new(), false));
    }
    let bytes =
        std::fs::read(path).map_err(|e| format!("read render queue {}: {e}", path.display()))?;
    if bytes.is_empty() {
        return Ok((false, Vec::new(), false));
    }
    let parsed: PersistedRenderQueue = match serde_json::from_slice(&bytes) {
        Ok(p) => p,
        Err(_) => return Ok((false, Vec::new(), true)),
    };
    if parsed.version != RENDER_QUEUE_SCHEMA_VERSION {
        return Ok((false, Vec::new(), true));
    }
    Ok((parsed.paused, parsed.jobs, false))
}

fn worker_loop(inner: Arc<RenderQueueInner>, executor: Arc<dyn RenderJobExecutor>) {
    loop {
        let next_job: Option<(String, RenderQueueJobSpec, Arc<AtomicBool>)> = {
            let Ok(mut guard) = inner.state.lock() else {
                return;
            };
            loop {
                if guard.shutdown {
                    return;
                }
                if !guard.paused
                    && let Some(idx) = guard
                        .jobs
                        .iter()
                        .position(|j| j.status_enum() == RenderQueueJobStatus::Queued)
                {
                    let cancel = Arc::new(AtomicBool::new(false));
                    let job = &mut guard.jobs[idx];
                    job.status = RenderQueueJobStatus::Running.as_str().to_string();
                    job.started_at_ms = Some(now_ms());
                    job.finished_at_ms = None;
                    job.error = None;
                    job.progress = 0.0;
                    let id = job.id.clone();
                    let spec = job.spec.clone();
                    guard.active_job_id = Some(id.clone());
                    guard.active_cancel = Some(Arc::clone(&cancel));
                    let _ = inner.persist_from_locked(&guard);
                    break Some((id, spec, cancel));
                }
                guard = match inner.wake.wait(guard) {
                    Ok(g) => g,
                    Err(_) => return,
                };
            }
        };

        let Some((job_id, spec, cancel)) = next_job else {
            continue;
        };
        inner.emit(RenderQueueEvent::JobStarted {
            job_id: job_id.clone(),
        });

        let inner_prog = Arc::clone(&inner);
        let id_prog = job_id.clone();
        let mut on_progress = |p: ExportProgress| {
            let ratio = if p.total_frames > 0 {
                (p.done_frames as f64 / p.total_frames as f64).clamp(0.0, 1.0)
            } else {
                0.0
            };
            if let Ok(mut guard) = inner_prog.state.lock()
                && let Some(job) = guard.jobs.iter_mut().find(|j| j.id == id_prog)
            {
                job.done_frames = p.done_frames;
                job.total_frames = p.total_frames;
                job.progress = ratio;
                job.fps = p.fps;
                job.elapsed_ms = p.elapsed_ms;
                job.eta_ms = p.eta_ms;
            }
            inner_prog.emit(RenderQueueEvent::JobProgress {
                job_id: id_prog.clone(),
                done_frames: p.done_frames,
                total_frames: p.total_frames,
                progress: ratio,
                fps: p.fps,
                elapsed_ms: p.elapsed_ms,
                eta_ms: p.eta_ms,
            });
        };

        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            executor.execute(&spec, &cancel, &mut on_progress)
        }));
        let outcome = match result {
            Ok(r) => r,
            Err(payload) => {
                let msg = payload
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_string())
                    .or_else(|| payload.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "render queue job panicked".to_string());
                Err(msg)
            }
        };

        let was_cancelled = cancel.load(Ordering::Acquire);
        let event = {
            let Ok(mut guard) = inner.state.lock() else {
                return;
            };
            if guard.active_job_id.as_deref() == Some(job_id.as_str()) {
                guard.active_job_id = None;
                guard.active_cancel = None;
            }
            let finished_at = now_ms();
            let ev = match outcome {
                Ok(out) => {
                    if let Some(job) = guard.jobs.iter_mut().find(|j| j.id == job_id) {
                        job.status = RenderQueueJobStatus::Completed.as_str().to_string();
                        job.done_frames = out.frames;
                        if job.total_frames == 0 {
                            job.total_frames = out.frames;
                        }
                        job.progress = 1.0;
                        job.bytes = out.bytes;
                        job.elapsed_ms = out.elapsed_ms;
                        job.eta_ms = Some(0);
                        job.error = None;
                        job.finished_at_ms = Some(finished_at);
                    }
                    RenderQueueEvent::JobCompleted {
                        job_id: job_id.clone(),
                        out_path: out.path,
                        bytes: out.bytes,
                        frames: out.frames,
                        elapsed_ms: out.elapsed_ms,
                    }
                }
                Err(_err_msg) if was_cancelled => {
                    if let Some(job) = guard.jobs.iter_mut().find(|j| j.id == job_id) {
                        job.status = RenderQueueJobStatus::Cancelled.as_str().to_string();
                        job.error = None;
                        job.finished_at_ms = Some(finished_at);
                    }
                    RenderQueueEvent::JobCancelled {
                        job_id: job_id.clone(),
                    }
                }
                Err(err_msg) => {
                    if let Some(job) = guard.jobs.iter_mut().find(|j| j.id == job_id) {
                        job.status = RenderQueueJobStatus::Failed.as_str().to_string();
                        job.error = Some(err_msg.clone());
                        job.finished_at_ms = Some(finished_at);
                    }
                    RenderQueueEvent::JobFailed {
                        job_id: job_id.clone(),
                        error: err_msg,
                    }
                }
            };
            let _ = inner.persist_from_locked(&guard);
            ev
        };
        inner.emit(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;
    use std::time::{Duration, Instant};

    fn sample_spec(name: &str, out: PathBuf) -> RenderQueueJobSpec {
        RenderQueueJobSpec {
            name: name.to_string(),
            project_id: Some("proj-1".to_string()),
            project_json: "{}".to_string(),
            media_files: HashMap::new(),
            out_path: out,
            codec: "prores_4444".to_string(),
            audio_codec: "pcm_s24le".to_string(),
            alpha_mode: "straight".to_string(),
            hdr: None,
            width: Some(256),
            height: Some(144),
            bits_per_pixel: 0.25,
            bit_rate: None,
            audio_bit_rate: 192_000,
            from_frame: Some(0),
            to_frame: Some(10),
            overwrite: true,
        }
    }

    fn temp_queue_path(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "editor-render-queue-test-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("render-queue.json")
    }

    fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
        let start = Instant::now();
        while start.elapsed() < timeout {
            if pred() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        pred()
    }

    struct SequentialMockExecutor {
        order: Arc<Mutex<Vec<String>>>,
        fail_once: Arc<Mutex<Option<String>>>,
    }

    impl RenderJobExecutor for SequentialMockExecutor {
        fn execute(
            &self,
            spec: &RenderQueueJobSpec,
            cancel: &AtomicBool,
            on_progress: &mut dyn FnMut(ExportProgress),
        ) -> Result<ExecutedJobOutput, String> {
            self.order.lock().unwrap().push(spec.name.clone());
            if let Some(target) = self.fail_once.lock().unwrap().take()
                && target == spec.name
            {
                return Err("simulated transient failure".to_string());
            }
            for f in 1..=5usize {
                if cancel.load(Ordering::Acquire) {
                    return Err("export cancelled".to_string());
                }
                on_progress(ExportProgress {
                    done_frames: f,
                    total_frames: 5,
                    fps: 60.0,
                    elapsed_ms: f as u64 * 5,
                    eta_ms: Some((5 - f) as u64 * 5),
                });
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(ExecutedJobOutput {
                path: spec.out_path.clone(),
                frames: 5,
                bytes: 4096,
                elapsed_ms: 25,
            })
        }
    }

    struct BlockingCancelExecutor {
        started: Arc<Barrier>,
    }

    impl RenderJobExecutor for BlockingCancelExecutor {
        fn execute(
            &self,
            spec: &RenderQueueJobSpec,
            cancel: &AtomicBool,
            on_progress: &mut dyn FnMut(ExportProgress),
        ) -> Result<ExecutedJobOutput, String> {
            on_progress(ExportProgress {
                done_frames: 1,
                total_frames: 100,
                fps: 30.0,
                elapsed_ms: 10,
                eta_ms: Some(990),
            });
            self.started.wait();
            while !cancel.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
            }
            let _ = spec;
            Err("export cancelled".to_string())
        }
    }

    #[test]
    fn render_queue_persists_across_restarts_and_recovers_interrupted_jobs() {
        let store = temp_queue_path("persist");
        let order = Arc::new(Mutex::new(Vec::new()));
        let exec = Arc::new(SequentialMockExecutor {
            order: Arc::clone(&order),
            fail_once: Arc::new(Mutex::new(None)),
        });

        // Start paused, enqueue two jobs, run only after unpausing one and pausing again.
        let q1 = RenderQueue::open_with_executor(&store, exec.clone(), false).unwrap();
        q1.set_paused(true).unwrap();
        let j1 = q1
            .enqueue(sample_spec("Job A", store.with_file_name("a.mov")))
            .unwrap();
        let j2 = q1
            .enqueue(sample_spec("Job B", store.with_file_name("b.webm")))
            .unwrap();
        // Reorder Job B ahead of Job A
        assert!(q1.move_job(&j2.id, -1).unwrap());
        let snap1 = q1.snapshot();
        assert_eq!(snap1.jobs[0].id, j2.id);
        assert_eq!(snap1.jobs[1].id, j1.id);
        assert!(snap1.paused);
        drop(q1);

        // Simulate a crash by writing a third job stuck in "running" state into the persisted file.
        let mut persisted: PersistedRenderQueue =
            serde_json::from_slice(&std::fs::read(&store).unwrap()).unwrap();
        persisted.jobs.push(RenderQueueJob {
            id: "rq-99".to_string(),
            spec: sample_spec("Crashed Job", store.with_file_name("c.mp4")),
            status: "running".to_string(),
            done_frames: 3,
            total_frames: 10,
            progress: 0.3,
            fps: 25.0,
            elapsed_ms: 120,
            eta_ms: Some(280),
            bytes: 0,
            error: None,
            created_at_ms: 1,
            started_at_ms: Some(2),
            finished_at_ms: None,
        });
        std::fs::write(&store, serde_json::to_vec_pretty(&persisted).unwrap()).unwrap();

        // Reload queue: paused state & queued order preserved, interrupted job marked failed!
        let q2 = RenderQueue::open_with_executor(&store, exec, true).unwrap();
        let snap2 = q2.snapshot();
        assert!(snap2.paused);
        assert_eq!(snap2.jobs.len(), 3);
        assert_eq!(snap2.jobs[0].id, j2.id);
        assert_eq!(snap2.jobs[0].status, "queued");
        assert_eq!(snap2.jobs[1].id, j1.id);
        assert_eq!(snap2.jobs[1].status, "queued");
        assert_eq!(snap2.jobs[2].id, "rq-99");
        assert_eq!(snap2.jobs[2].status, "failed");

        // Resume queue and verify Job B executes sequentially before Job A.
        q2.set_paused(false).unwrap();
        assert!(wait_until(Duration::from_secs(3), || {
            let s = q2.snapshot();
            s.jobs[0].status == "completed" && s.jobs[1].status == "completed"
        }));
        assert_eq!(*order.lock().unwrap(), vec!["Job B", "Job A"]);

        // Reload again from disk: completed statuses persisted!
        q2.shutdown();
        drop(q2);
        let q3 = RenderQueue::open_with_executor(
            &store,
            Arc::new(SequentialMockExecutor {
                order: Arc::new(Mutex::new(Vec::new())),
                fail_once: Arc::new(Mutex::new(None)),
            }),
            false,
        )
        .unwrap();
        let snap3 = q3.snapshot();
        assert_eq!(snap3.jobs[0].status, "completed");
        assert_eq!(snap3.jobs[0].bytes, 4096);
        assert_eq!(snap3.jobs[1].status, "completed");
        assert_eq!(snap3.jobs[2].status, "failed");

        let _ = std::fs::remove_dir_all(store.parent().unwrap());
    }

    #[test]
    fn render_queue_cancels_mid_job_and_retries_failed_job() {
        let store = temp_queue_path("cancel-retry");
        let barrier = Arc::new(Barrier::new(2));
        let exec = Arc::new(BlockingCancelExecutor {
            started: Arc::clone(&barrier),
        });
        let events = Arc::new(Mutex::new(Vec::<RenderQueueEvent>::new()));
        let events_cb = Arc::clone(&events);

        let q = RenderQueue::open_with_executor(&store, exec, true).unwrap();
        q.subscribe(Arc::new(move |ev| {
            events_cb.lock().unwrap().push(ev);
        }));

        let job = q
            .enqueue(sample_spec("Long Job", store.with_file_name("long.mov")))
            .unwrap();
        // Wait until worker is actively running inside execute()
        barrier.wait();
        assert!(q.cancel(&job.id).unwrap());
        assert!(wait_until(Duration::from_secs(3), || {
            q.snapshot()
                .jobs
                .iter()
                .find(|j| j.id == job.id)
                .is_some_and(|j| j.status == "cancelled")
        }));
        q.shutdown();

        // Reopen with a working executor that fails once, then succeeds on retry!
        let order = Arc::new(Mutex::new(Vec::new()));
        let exec2 = Arc::new(SequentialMockExecutor {
            order: Arc::clone(&order),
            fail_once: Arc::new(Mutex::new(Some("Long Job".to_string()))),
        });
        let q2 = RenderQueue::open_with_executor(&store, exec2, true).unwrap();
        assert!(q2.retry(&job.id).unwrap());
        assert!(wait_until(Duration::from_secs(3), || {
            q2.snapshot()
                .jobs
                .iter()
                .find(|j| j.id == job.id)
                .is_some_and(|j| j.status == "failed")
        }));
        // Retry the failed job -> should now complete!
        assert!(q2.retry(&job.id).unwrap());
        assert!(wait_until(Duration::from_secs(3), || {
            q2.snapshot()
                .jobs
                .iter()
                .find(|j| j.id == job.id)
                .is_some_and(|j| j.status == "completed")
        }));
        assert_eq!(q2.clear_completed().unwrap(), 1);
        assert!(q2.snapshot().jobs.is_empty());
        q2.shutdown();

        let recorded = events.lock().unwrap();
        assert!(
            recorded
                .iter()
                .any(|e| matches!(e, RenderQueueEvent::JobStarted { .. }))
        );
        assert!(
            recorded
                .iter()
                .any(|e| matches!(e, RenderQueueEvent::JobCancelled { .. }))
        );
        let _ = std::fs::remove_dir_all(store.parent().unwrap());
    }
}
