//! Local transcription and its model store, for the desktop shell's engine host.
//!
//! A shell downloads a model file into `<models>/<id>/<file>.part` only when the user asks for the model, then
//! calls `visionInstallPart`, which checks the pinned size and SHA-256 and renames the file into place (or deletes
//! it and fails). `transcribeMedia` never downloads: without the model it fails with "model missing". It reserves
//! the model's measured peak memory plus the decoded audio against the inference budget and fails with "over
//! budget" when the budget cannot grant it, unless the request says the user chose to proceed.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use editor_engine::ram_cache::MemoryBudget;
use editor_engine::transcript::{
    MANIFESTS, ModelStore, TranscribeError, TranscribeStage, TranscriptionRequest, VisionError,
    find_manifest, transcribe_file,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;

fn reason(e: impl std::fmt::Display) -> Error {
    Error::new(Status::GenericFailure, e.to_string())
}

#[napi(object)]
pub struct VisionModelFileJs {
    pub name: String,
    pub url: String,
    pub sha256: String,
    pub bytes: f64,
}

#[napi(object)]
pub struct VisionModelJs {
    pub id: String,
    pub label: String,
    pub licence: String,
    pub installed: bool,
    pub missing: Vec<String>,
    pub download_bytes: f64,
    pub installed_bytes: f64,
    pub path: String,
    pub files: Vec<VisionModelFileJs>,
}

/// Every model the app offers and whether it is installed under `models_root`.
#[napi(js_name = "visionModels")]
pub fn vision_models(models_root: String) -> Vec<VisionModelJs> {
    let store = ModelStore::new(models_root);
    MANIFESTS
        .iter()
        .map(|m| {
            let status = store.status(m);
            VisionModelJs {
                id: m.id.to_owned(),
                label: m.label.to_owned(),
                licence: m.licence.to_owned(),
                installed: status.installed,
                missing: status.missing.iter().map(|s| (*s).to_owned()).collect(),
                download_bytes: status.download_bytes as f64,
                installed_bytes: status.installed_bytes as f64,
                path: status.path.to_string_lossy().into_owned(),
                files: m
                    .files
                    .iter()
                    .map(|f| VisionModelFileJs {
                        name: f.name.to_owned(),
                        url: f.url.to_owned(),
                        sha256: f.sha256.to_owned(),
                        bytes: f.bytes as f64,
                    })
                    .collect(),
            }
        })
        .collect()
}

/// Verifies `<models>/<id>/<file>.part` against the pinned size and SHA-256, then renames it into place.
#[napi(js_name = "visionInstallPart")]
pub fn vision_install_part(models_root: String, model_id: String, file_name: String) -> Result<()> {
    let manifest =
        find_manifest(&model_id).ok_or_else(|| reason(format!("unknown model `{model_id}`")))?;
    let file = manifest
        .file(&file_name)
        .ok_or_else(|| reason(format!("model `{model_id}` has no file `{file_name}`")))?;
    ModelStore::new(models_root)
        .install_part(manifest, file)
        .map_err(reason)
}

#[napi(js_name = "visionRemoveModel")]
pub fn vision_remove_model(models_root: String, model_id: String) -> Result<bool> {
    let manifest =
        find_manifest(&model_id).ok_or_else(|| reason(format!("unknown model `{model_id}`")))?;
    ModelStore::new(models_root)
        .remove(manifest)
        .map_err(reason)
}

/// A running transcription: its cancel flag and progress, polled by the shell (`transcribeProgress`).
struct Job {
    cancel: AtomicBool,
    /// 0 decoding, 1 loading, 2 transcribing.
    stage: AtomicU8,
    /// Fraction of the transcribing stage, in thousandths.
    permille: AtomicU32,
}

static JOBS: LazyLock<Mutex<HashMap<String, Arc<Job>>>> = LazyLock::new(Default::default);

fn jobs() -> std::sync::MutexGuard<'static, HashMap<String, Arc<Job>>> {
    JOBS.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub struct TranscribeTask {
    job_id: String,
    job: Arc<Job>,
    req: TranscriptionRequest,
}

impl Task for TranscribeTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> Result<Self::Output> {
        let job = Arc::clone(&self.job);
        let result = transcribe_file(
            &self.req,
            &MemoryBudget::for_this_host(),
            &mut |stage, f| {
                job.stage.store(
                    match stage {
                        TranscribeStage::Decoding => 0,
                        TranscribeStage::Loading => 1,
                        TranscribeStage::Transcribing => 2,
                    },
                    Ordering::Relaxed,
                );
                job.permille
                    .store((f.clamp(0.0, 1.0) * 1000.0) as u32, Ordering::Relaxed);
                !job.cancel.load(Ordering::Acquire)
            },
        );
        jobs().remove(&self.job_id);
        let transcript = result.map_err(|e| match e {
            // The shell offers to proceed: it parses the numbers after the `over budget:` prefix.
            TranscribeError::Vision(VisionError::OverBudget {
                needed_bytes,
                budget_bytes,
                ..
            }) => reason(format!(
                "over budget: {{\"neededBytes\":{needed_bytes},\"budgetBytes\":{budget_bytes}}}"
            )),
            TranscribeError::Vision(VisionError::Cancelled) => reason("cancelled"),
            e => reason(e),
        })?;
        serde_json::to_string(&transcript).map_err(reason)
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }

    fn finally(self, _env: Env) -> Result<()> {
        jobs().remove(&self.job_id);
        Ok(())
    }
}

#[napi(object)]
pub struct TranscribeRequestJs {
    pub job_id: String,
    pub path: String,
    pub models_root: String,
    pub runtime_path: String,
    pub model_id: String,
    pub language: Option<String>,
    /// Transcribe although the reservation exceeds the inference budget (the user chose to proceed).
    pub allow_over_budget: Option<bool>,
}

/// Transcribes a media file with an installed model; resolves to the transcript JSON (`segments[].words[]` and
/// `silences[]`, source seconds). Fails with "model missing: ..." when the model is not installed, "over budget:
/// {neededBytes, budgetBytes}" when the memory budget cannot grant the reservation, and "cancelled" after
/// `transcribeCancel(jobId)`.
#[napi(js_name = "transcribeMedia")]
pub fn transcribe_media(req: TranscribeRequestJs) -> Result<AsyncTask<TranscribeTask>> {
    let model = find_manifest(&req.model_id)
        .ok_or_else(|| reason(format!("unknown model `{}`", req.model_id)))?;
    let job = Arc::new(Job {
        cancel: AtomicBool::new(false),
        stage: AtomicU8::new(0),
        permille: AtomicU32::new(0),
    });
    jobs().insert(req.job_id.clone(), Arc::clone(&job));
    Ok(AsyncTask::new(TranscribeTask {
        job_id: req.job_id,
        job,
        req: TranscriptionRequest {
            media: PathBuf::from(req.path),
            model,
            models_root: PathBuf::from(req.models_root),
            runtime: Path::new(&req.runtime_path).to_path_buf(),
            language: req.language.filter(|l| !l.is_empty() && l != "auto"),
            allow_over_budget: req.allow_over_budget.unwrap_or(false),
        },
    }))
}

#[napi(object)]
pub struct TranscribeProgressJs {
    /// `decoding`, `loading` or `transcribing`.
    pub stage: String,
    /// Fraction of the transcribing stage, 0 to 1.
    pub progress: f64,
}

/// Progress of a running transcription, or `null` once it has finished (or never started).
#[napi(js_name = "transcribeProgress")]
pub fn transcribe_progress(job_id: String) -> Option<TranscribeProgressJs> {
    let job = jobs().get(&job_id).cloned()?;
    let stage = match job.stage.load(Ordering::Relaxed) {
        0 => "decoding",
        1 => "loading",
        _ => "transcribing",
    };
    Some(TranscribeProgressJs {
        stage: stage.into(),
        progress: f64::from(job.permille.load(Ordering::Relaxed)) / 1000.0,
    })
}

/// Asks a running transcription to stop; it fails with "cancelled" at its next check (during decode,
/// before/after model load, and per temperature/token step inside Whisper). Returns whether the job
/// was running.
#[napi(js_name = "transcribeCancel")]
pub fn transcribe_cancel(job_id: String) -> bool {
    match jobs().get(&job_id) {
        Some(job) => {
            job.cancel.store(true, Ordering::Release);
            true
        }
        None => false,
    }
}

/// Memory the app reserves to transcribe `seconds` of audio with a model, and the inference budget that grants
/// it (bytes), so the shell can say so before the user starts.
#[napi(object)]
pub struct TranscribeReservationJs {
    pub needed_bytes: f64,
    pub budget_bytes: f64,
}

#[napi(js_name = "transcribeReservation")]
pub fn transcribe_reservation(model_id: String, seconds: f64) -> Result<TranscribeReservationJs> {
    let model =
        find_manifest(&model_id).ok_or_else(|| reason(format!("unknown model `{model_id}`")))?;
    Ok(TranscribeReservationJs {
        needed_bytes: model.reservation_bytes(seconds) as f64,
        budget_bytes: MemoryBudget::for_this_host().transcription_bytes as f64,
    })
}
