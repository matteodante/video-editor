use editor_engine::export::ExportHooks;
use editor_engine::render_queue::{
    RenderQueue, RenderQueueEvent, RenderQueueJob, RenderQueueJobSpec, RenderQueueSnapshot,
};
use napi::Status;
use napi::bindgen_prelude::*;
use napi::threadsafe_function::{ThreadsafeFunction, ThreadsafeFunctionCallMode};
use napi_derive::napi;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

fn reason(e: impl std::fmt::Display) -> Error {
    Error::from_reason(e.to_string())
}

#[napi(object)]
pub struct RenderQueueJobSpecJs {
    pub name: String,
    pub project_id: Option<String>,
    pub project_fps: Option<f64>,
    pub project_json: String,
    pub media_files: HashMap<String, String>,
    pub out_path: String,
    pub codec: String,
    pub audio_codec: String,
    pub alpha_mode: Option<String>,
    pub hdr: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub bits_per_pixel: Option<f64>,
    pub bit_rate: Option<f64>,
    pub audio_bit_rate: Option<f64>,
    pub from_frame: Option<i64>,
    pub to_frame: Option<i64>,
    pub overwrite: Option<bool>,
    pub no_edit_list: Option<bool>,
}

#[napi(object)]
#[derive(Clone)]
pub struct RenderQueueJobJs {
    pub id: String,
    pub name: String,
    pub project_id: Option<String>,
    pub project_fps: Option<f64>,
    pub out_path: String,
    pub codec: String,
    pub audio_codec: String,
    pub alpha_mode: String,
    pub hdr: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub from_frame: Option<i64>,
    pub to_frame: Option<i64>,
    pub status: String,
    pub done_frames: u32,
    pub total_frames: u32,
    pub progress: f64,
    pub fps: f64,
    pub elapsed_ms: f64,
    pub eta_ms: Option<f64>,
    pub bytes: f64,
    pub error: Option<String>,
    pub created_at_ms: f64,
    pub started_at_ms: Option<f64>,
    pub finished_at_ms: Option<f64>,
}

#[napi(object)]
pub struct RenderQueueSnapshotJs {
    pub version: u32,
    pub paused: bool,
    pub active_job_id: Option<String>,
    pub jobs: Vec<RenderQueueJobJs>,
}

fn job_to_js(job: RenderQueueJob) -> RenderQueueJobJs {
    RenderQueueJobJs {
        id: job.id,
        name: job.spec.name,
        project_id: job.spec.project_id,
        project_fps: job.spec.project_fps,
        out_path: job.spec.out_path.to_string_lossy().into_owned(),
        codec: job.spec.codec,
        audio_codec: job.spec.audio_codec,
        alpha_mode: job.spec.alpha_mode,
        hdr: job.spec.hdr,
        width: job.spec.width,
        height: job.spec.height,
        from_frame: job.spec.from_frame,
        to_frame: job.spec.to_frame,
        status: job.status,
        done_frames: job.done_frames as u32,
        total_frames: job.total_frames as u32,
        progress: job.progress,
        fps: job.fps,
        elapsed_ms: job.elapsed_ms as f64,
        eta_ms: job.eta_ms.map(|v| v as f64),
        bytes: job.bytes as f64,
        error: job.error,
        created_at_ms: job.created_at_ms as f64,
        started_at_ms: job.started_at_ms.map(|v| v as f64),
        finished_at_ms: job.finished_at_ms.map(|v| v as f64),
    }
}

fn snapshot_to_js(snapshot: RenderQueueSnapshot) -> RenderQueueSnapshotJs {
    RenderQueueSnapshotJs {
        version: snapshot.version,
        paused: snapshot.paused,
        active_job_id: snapshot.active_job_id,
        jobs: snapshot.jobs.into_iter().map(job_to_js).collect(),
    }
}

type QueueEventCallback = ThreadsafeFunction<String, (), String, Status, false>;

#[napi]
pub struct EngineRenderQueue {
    inner: Mutex<Option<RenderQueue>>,
}

#[napi]
impl EngineRenderQueue {
    #[napi(constructor)]
    pub fn open(store_path: String) -> Result<Self> {
        let hooks = ExportHooks {
            color_spaces: crate::registered_color_spaces(),
            stage_provider: crate::registered_stage_provider(),
            ..Default::default()
        };
        let queue =
            RenderQueue::open_with_hooks(PathBuf::from(store_path), hooks).map_err(reason)?;
        Ok(Self {
            inner: Mutex::new(Some(queue)),
        })
    }

    fn with_queue<T>(
        &self,
        f: impl FnOnce(&RenderQueue) -> std::result::Result<T, String>,
    ) -> Result<T> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| Error::from_reason("render queue lock poisoned"))?;
        let queue = guard
            .as_ref()
            .ok_or_else(|| Error::from_reason("render queue is closed"))?;
        f(queue).map_err(reason)
    }

    #[napi]
    pub fn snapshot(&self) -> Result<RenderQueueSnapshotJs> {
        self.with_queue(|q| Ok(snapshot_to_js(q.snapshot())))
    }

    #[napi]
    pub fn enqueue(&self, req: RenderQueueJobSpecJs) -> Result<RenderQueueJobJs> {
        let spec = RenderQueueJobSpec {
            name: req.name,
            project_id: req.project_id,
            project_fps: req.project_fps,
            project_json: req.project_json,
            media_files: req
                .media_files
                .into_iter()
                .map(|(k, v)| (k, PathBuf::from(v)))
                .collect(),
            out_path: PathBuf::from(req.out_path),
            codec: req.codec,
            audio_codec: req.audio_codec,
            alpha_mode: req.alpha_mode.unwrap_or_else(|| "none".to_string()),
            hdr: req.hdr,
            width: req.width,
            height: req.height,
            bits_per_pixel: req.bits_per_pixel.unwrap_or(0.25),
            bit_rate: req.bit_rate.map(|v| v.round() as i64),
            audio_bit_rate: req
                .audio_bit_rate
                .map(|v| v.round() as i64)
                .unwrap_or(192_000),
            from_frame: req.from_frame,
            to_frame: req.to_frame,
            overwrite: req.overwrite.unwrap_or(true),
            no_edit_list: req.no_edit_list.unwrap_or(false),
        };
        self.with_queue(|q| q.enqueue(spec).map(job_to_js))
    }

    #[napi]
    pub fn remove(&self, job_id: String) -> Result<bool> {
        self.with_queue(|q| q.remove(&job_id))
    }

    #[napi]
    pub fn reorder(&self, job_id: String, new_index: u32) -> Result<bool> {
        self.with_queue(|q| q.reorder(&job_id, new_index as usize))
    }

    #[napi]
    pub fn move_job(&self, job_id: String, delta: i32) -> Result<bool> {
        self.with_queue(|q| q.move_job(&job_id, delta as isize))
    }

    #[napi]
    pub fn set_paused(&self, paused: bool) -> Result<()> {
        self.with_queue(|q| q.set_paused(paused))
    }

    #[napi]
    pub fn cancel(&self, job_id: String) -> Result<bool> {
        self.with_queue(|q| q.cancel(&job_id))
    }

    #[napi]
    pub fn retry(&self, job_id: String) -> Result<bool> {
        self.with_queue(|q| q.retry(&job_id))
    }

    #[napi]
    pub fn clear_completed(&self) -> Result<u32> {
        self.with_queue(|q| q.clear_completed().map(|n| n as u32))
    }

    #[napi]
    pub fn clear_all(&self) -> Result<u32> {
        self.with_queue(|q| q.clear_all().map(|n| n as u32))
    }

    #[napi]
    pub fn subscribe(&self, callback: QueueEventCallback) -> Result<()> {
        let cb = Arc::new(callback);
        self.with_queue(|q| {
            let cb = Arc::clone(&cb);
            q.subscribe(Arc::new(move |ev: RenderQueueEvent| {
                if let Ok(json) = serde_json::to_string(&ev) {
                    cb.call(json, ThreadsafeFunctionCallMode::NonBlocking);
                }
            }));
            Ok(())
        })
    }

    #[napi]
    pub fn close(&self) {
        if let Ok(mut guard) = self.inner.lock()
            && let Some(queue) = guard.take()
        {
            queue.shutdown();
        }
    }
}
