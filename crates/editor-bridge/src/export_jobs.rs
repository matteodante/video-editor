use crate::{
    EngineDevice, reason, registered_color_spaces, registered_stabilization_inspector,
    registered_stage_provider,
};
use editor_core::project::RenderProject;
use editor_engine::ram_cache::PreviewRamCache;
use napi::bindgen_prelude::*;
use napi_derive::napi;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

#[napi(object)]
pub struct ExportCapabilitiesJs {
    pub codecs: Vec<String>,
    pub audio_codecs: Vec<String>,
    pub hardware_prores: bool,
}

#[napi(object)]
pub struct ExportJobRequestJs {
    pub project_json: String,
    pub media_files: HashMap<String, String>,
    pub out_path: String,
    pub codec: String,
    pub audio_codec: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub bits_per_pixel: Option<f64>,
    pub bit_rate: Option<f64>,
    pub audio_bit_rate: Option<f64>,
    pub from_frame: Option<i64>,
    pub to_frame: Option<i64>,
    pub overwrite: Option<bool>,
    /// `pq` or `hlg` for a 10-bit HDR HEVC export through a colour-managed project's HDR view.
    pub hdr: Option<String>,
    /// `none`, `straight`, or `premultiplied` for alpha-capable codecs (`prores_4444`, `webm_vp9_alpha`, EXR/PNG).
    pub alpha_mode: Option<String>,
    /// Disable MP4 `elst` edit lists (with AAC priming compensation) when requested by a delivery profile.
    pub no_edit_list: Option<bool>,
}

#[derive(Clone)]
#[napi(object)]
pub struct ExportSummaryJs {
    pub path: String,
    pub frames: u32,
    pub width: u32,
    pub height: u32,
    pub bytes: f64,
    pub audio_samples: f64,
    pub elapsed_ms: f64,
    pub codec: String,
    pub audio_codec: String,
    pub working_format: String,
}

#[napi(object)]
pub struct ExportProgressJs {
    pub job_id: String,
    pub status: String,
    pub done_frames: u32,
    pub total_frames: u32,
    pub progress: f64,
    pub fps: f64,
    pub elapsed_ms: f64,
    pub eta_ms: Option<f64>,
    pub error: Option<String>,
    pub summary: Option<ExportSummaryJs>,
}

struct ExportJobState {
    cancel: Arc<AtomicBool>,
    status: String,
    done_frames: u32,
    total_frames: u32,
    fps: f64,
    elapsed_ms: f64,
    eta_ms: Option<f64>,
    error: Option<String>,
    summary: Option<ExportSummaryJs>,
}

#[derive(Default)]
struct ExportJobsState {
    jobs: HashMap<String, ExportJobState>,
    ram_caches: Vec<Weak<Mutex<PreviewRamCache>>>,
}

fn export_jobs() -> &'static Mutex<ExportJobsState> {
    static EXPORT_JOBS: OnceLock<Mutex<ExportJobsState>> = OnceLock::new();
    EXPORT_JOBS.get_or_init(|| Mutex::new(ExportJobsState::default()))
}

pub(crate) fn register_active_ram_cache(cache: Arc<Mutex<PreviewRamCache>>) {
    if let Ok(mut state) = export_jobs().lock() {
        state.ram_caches.retain(|w| w.strong_count() > 0);
        let weak = Arc::downgrade(&cache);
        if !state
            .ram_caches
            .iter()
            .any(|existing| existing.ptr_eq(&weak))
        {
            state.ram_caches.push(weak);
        }
    }
}

fn active_ram_caches() -> Vec<Arc<Mutex<PreviewRamCache>>> {
    let Ok(mut state) = export_jobs().lock() else {
        return Vec::new();
    };
    let mut live = Vec::new();
    state.ram_caches.retain(|w| match w.upgrade() {
        Some(arc) => {
            live.push(arc);
            true
        }
        None => false,
    });
    live
}

static NEXT_EXPORT_ID: AtomicUsize = AtomicUsize::new(1);

#[napi(object)]
pub struct ColorDisplayJs {
    pub name: String,
    pub views: Vec<String>,
}

#[napi(object)]
pub struct ColorConfigJs {
    /// The config's source as asked: a built-in's versioned `ocio://` URI or a `.ocio` file's absolute path.
    pub config: String,
    pub working_spaces: Vec<String>,
    pub displays: Vec<ColorDisplayJs>,
    /// Whether HDR viewing and PQ export can use the config (it has the `Rec.2100-PQ - Display` space and display).
    pub pq: bool,
    /// Whether HLG export can use the config (it has the `Rec.2100-HLG - Display` space and display).
    pub hlg: bool,
}

/// The built-in OpenColorIO configs, by their versioned `ocio://` URIs.
#[napi]
pub fn builtin_color_configs() -> Vec<String> {
    editor_engine::color_kit::builtin_configs()
        .into_iter()
        .map(str::to_owned)
        .collect()
}

/// What an OpenColorIO config offers a project's colour management settings.
#[napi]
pub fn describe_color_config(config: String) -> Result<ColorConfigJs> {
    let described = editor_engine::color_kit::describe_config(&config).map_err(reason)?;
    Ok(ColorConfigJs {
        config,
        working_spaces: described.working_spaces,
        displays: described
            .displays
            .into_iter()
            .map(|(name, views)| ColorDisplayJs { name, views })
            .collect(),
        pq: described.pq,
        hlg: described.hlg,
    })
}

#[napi]
pub fn export_capabilities() -> ExportCapabilitiesJs {
    let caps = editor_engine::export::capabilities();
    ExportCapabilitiesJs {
        codecs: caps.codecs.into_iter().map(str::to_string).collect(),
        audio_codecs: caps.audio_codecs.into_iter().map(str::to_string).collect(),
        hardware_prores: caps.hardware_prores,
    }
}

#[napi]
pub fn start_export(req: ExportJobRequestJs) -> Result<String> {
    use editor_engine::export::{
        ExportAudioCodec, ExportCodec, ExportHooks, ExportOptions, export_project_with_alpha_hooks,
    };

    let project = RenderProject::parse(&req.project_json).map_err(|e| reason(e.0))?;
    let codec = ExportCodec::from_str_id(&req.codec)
        .ok_or_else(|| reason(format!("unsupported export codec: {}", req.codec)))?;
    let audio_codec = ExportAudioCodec::from_str_id(&req.audio_codec).ok_or_else(|| {
        reason(format!(
            "unsupported export audio codec: {}",
            req.audio_codec
        ))
    })?;
    let alpha_mode = match req.alpha_mode.as_deref() {
        Some(raw) => editor_types::AlphaMode::parse(raw)
            .ok_or_else(|| reason(format!("unsupported export alpha mode: {raw}")))?,
        None => codec.default_alpha_mode(),
    };
    let from = req.from_frame.unwrap_or(0).max(0);
    let to = req
        .to_frame
        .unwrap_or_else(|| project.length_in_frames())
        .max(from);
    if to <= from {
        return Err(reason(format!("empty export frame range {from}..{to}")));
    }
    let size = match (req.width, req.height) {
        (Some(w), Some(h)) => Some((w, h)),
        (None, None) => None,
        _ => return Err(reason("width and height must both be set or both omitted")),
    };
    let out_path = PathBuf::from(&req.out_path);
    let mut merged_media = project.media.clone();
    merged_media.extend(req.media_files);
    let media_files: HashMap<String, PathBuf> = merged_media
        .into_iter()
        .map(|(k, v)| (k, PathBuf::from(v)))
        .collect();
    let frame_count = match (req.from_frame, req.to_frame) {
        (Some(f), Some(t)) => Some(t.saturating_sub(f).max(0) as usize),
        (None, Some(t)) => Some(t.max(0) as usize),
        _ => None,
    };
    editor_engine::export::validate_destination_not_input_source(
        &out_path,
        &project,
        &media_files,
        codec,
        frame_count,
    )
    .map_err(reason)?;
    if !req.overwrite.unwrap_or(false) && !codec.is_image_sequence() && out_path.exists() {
        return Err(reason(format!(
            "output file already exists at {} (overwrite is disabled)",
            out_path.display()
        )));
    }
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(reason)?;
    }
    let mut ram_caches = active_ram_caches();
    let preview_ram_cache = ram_caches.pop();
    for extra_cache in ram_caches {
        if let Ok(mut cache) = extra_cache.lock() {
            cache.clear();
        }
    }
    let hooks = ExportHooks {
        color_spaces: registered_color_spaces(),
        stage_provider: registered_stage_provider(),
        preview_ram_cache,
        ..Default::default()
    };
    let options = ExportOptions {
        codec,
        audio_codec,
        bits_per_pixel: req.bits_per_pixel.unwrap_or(0.25),
        bit_rate: req.bit_rate.map(|v| v.round() as i64),
        audio_bit_rate: req
            .audio_bit_rate
            .map(|v| v.round() as i64)
            .unwrap_or(192_000),
        size,
        hdr: req
            .hdr
            .as_deref()
            .map(|h| {
                editor_engine::export::ExportHdr::from_str_id(h)
                    .ok_or_else(|| reason(format!("unknown HDR export `{h}`")))
            })
            .transpose()?,
        no_edit_list: req.no_edit_list.unwrap_or(false),
    };
    let job_id = format!("exp-{}", NEXT_EXPORT_ID.fetch_add(1, Ordering::Relaxed));
    let cancel = Arc::new(AtomicBool::new(false));
    let total_frames = (to - from) as u32;
    {
        let mut state = export_jobs()
            .lock()
            .map_err(|_| reason("export jobs lock poisoned"))?;
        let jobs = &mut state.jobs;
        if jobs.len() >= 32 {
            let dead: Vec<String> = jobs
                .iter()
                .filter(|(_, j)| j.status != "running")
                .take(16)
                .map(|(k, _)| k.clone())
                .collect();
            for k in dead {
                jobs.remove(&k);
            }
        }
        jobs.insert(
            job_id.clone(),
            ExportJobState {
                cancel: Arc::clone(&cancel),
                status: "running".to_string(),
                done_frames: 0,
                total_frames,
                fps: 0.0,
                elapsed_ms: 0.0,
                eta_ms: None,
                error: None,
                summary: None,
            },
        );
    }

    let id_for_thread = job_id.clone();
    std::thread::Builder::new()
        .name(format!("export-{job_id}"))
        .spawn(move || {
            let run = || -> std::result::Result<editor_engine::export::ExportSummary, String> {
                let dev = EngineDevice::new()?;
                export_project_with_alpha_hooks(
                    &dev.gpu,
                    &project,
                    media_files,
                    from..to,
                    &out_path,
                    &options,
                    alpha_mode,
                    &hooks,
                    &cancel,
                    |p| {
                        if let Ok(mut state) = export_jobs().lock()
                            && let Some(job) = state.jobs.get_mut(&id_for_thread)
                        {
                            job.done_frames = p.done_frames as u32;
                            job.total_frames = p.total_frames as u32;
                            job.fps = p.fps;
                            job.elapsed_ms = p.elapsed_ms as f64;
                            job.eta_ms = p.eta_ms.map(|v| v as f64);
                        }
                    },
                )
            };
            let result = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
                Ok(res) => res,
                Err(payload) => {
                    let msg = payload
                        .downcast_ref::<&str>()
                        .map(|s| (*s).to_string())
                        .or_else(|| payload.downcast_ref::<String>().cloned())
                        .unwrap_or_else(|| "export worker panicked".to_string());
                    Err(msg)
                }
            };
            if let Ok(mut state) = export_jobs().lock()
                && let Some(job) = state.jobs.get_mut(&id_for_thread)
            {
                match result {
                    Ok(summary) => {
                        job.status = "done".to_string();
                        job.done_frames = summary.frames as u32;
                        job.elapsed_ms = summary.elapsed_ms as f64;
                        job.eta_ms = Some(0.0);
                        job.summary = Some(ExportSummaryJs {
                            path: summary.path.to_string_lossy().into_owned(),
                            frames: summary.frames as u32,
                            width: summary.size.0,
                            height: summary.size.1,
                            bytes: summary.bytes as f64,
                            audio_samples: summary.audio_samples as f64,
                            elapsed_ms: summary.elapsed_ms as f64,
                            codec: summary.codec.as_str().to_string(),
                            audio_codec: summary.audio_codec.as_str().to_string(),
                            working_format: summary.working_format.as_str().to_string(),
                        });
                    }
                    Err(e) => {
                        job.status = if cancel.load(Ordering::Acquire) {
                            "cancelled".to_string()
                        } else {
                            "error".to_string()
                        };
                        job.error = Some(e);
                    }
                }
            }
        })
        .map_err(|e| reason(format!("spawn export thread: {e}")))?;

    Ok(job_id)
}

#[napi]
pub fn export_progress(job_id: String) -> ExportProgressJs {
    let Ok(state) = export_jobs().lock() else {
        return ExportProgressJs {
            job_id,
            status: "error".to_string(),
            done_frames: 0,
            total_frames: 0,
            progress: 0.0,
            fps: 0.0,
            elapsed_ms: 0.0,
            eta_ms: None,
            error: Some("export jobs lock poisoned".to_string()),
            summary: None,
        };
    };
    match state.jobs.get(&job_id) {
        Some(j) => {
            let progress = if j.total_frames > 0 {
                (f64::from(j.done_frames) / f64::from(j.total_frames)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            ExportProgressJs {
                job_id,
                status: j.status.clone(),
                done_frames: j.done_frames,
                total_frames: j.total_frames,
                progress,
                fps: j.fps,
                elapsed_ms: j.elapsed_ms,
                eta_ms: j.eta_ms,
                error: j.error.clone(),
                summary: j.summary.clone(),
            }
        }
        None => ExportProgressJs {
            job_id,
            status: "missing".to_string(),
            done_frames: 0,
            total_frames: 0,
            progress: 0.0,
            fps: 0.0,
            elapsed_ms: 0.0,
            eta_ms: None,
            error: Some("export job not found".to_string()),
            summary: None,
        },
    }
}

#[napi]
pub fn cancel_export(job_id: String) -> bool {
    if let Ok(state) = export_jobs().lock()
        && let Some(job) = state.jobs.get(&job_id)
    {
        job.cancel.store(true, Ordering::Release);
        true
    } else {
        false
    }
}

#[napi(object)]
pub struct SmoothingParamJs {
    pub name: String,
    pub description: String,
    pub default_number: Option<f64>,
    pub default_bool: Option<bool>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub unit: Option<String>,
}

#[napi(object)]
pub struct SmoothingMethodJs {
    pub name: String,
    pub params: Vec<SmoothingParamJs>,
}

#[napi(object)]
pub struct StabilizationProbeJs {
    pub status: String,
    pub error: Option<String>,
    pub lens_name: Option<String>,
    pub lens_profile_json: Option<String>,
    pub frame_count: i64,
    pub input_width: u32,
    pub input_height: u32,
    pub fps: f64,
}

#[napi]
pub fn stabilization_methods() -> Result<Vec<SmoothingMethodJs>> {
    let Some(inspector) = registered_stabilization_inspector() else {
        return Ok(Vec::new());
    };
    let methods = inspector.smoothing_methods().map_err(reason)?;
    Ok(methods
        .into_iter()
        .map(|m| SmoothingMethodJs {
            name: m.name,
            params: m
                .params
                .into_iter()
                .map(|p| SmoothingParamJs {
                    name: p.name,
                    description: p.description,
                    default_number: p.default_number,
                    default_bool: p.default_bool,
                    min: p.min,
                    max: p.max,
                    unit: p.unit,
                })
                .collect(),
        })
        .collect())
}

pub struct ProbeStabilizationTask {
    path: String,
}

impl Task for ProbeStabilizationTask {
    type Output = StabilizationProbeJs;
    type JsValue = StabilizationProbeJs;

    fn compute(&mut self) -> Result<Self::Output> {
        let Some(inspector) = registered_stabilization_inspector() else {
            return Ok(StabilizationProbeJs {
                status: "unsupported".to_string(),
                error: Some("Stabilization is not loaded in this build".to_string()),
                lens_name: None,
                lens_profile_json: None,
                frame_count: 0,
                input_width: 0,
                input_height: 0,
                fps: 0.0,
            });
        };
        let info = inspector
            .probe_clip(Path::new(&self.path))
            .map_err(reason)?;
        Ok(StabilizationProbeJs {
            status: info.status,
            error: info.error,
            lens_name: info.lens_name,
            lens_profile_json: info.lens_profile_json,
            frame_count: info.frame_count,
            input_width: info.input_width,
            input_height: info.input_height,
            fps: info.fps,
        })
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

#[napi]
pub fn probe_stabilization(path: String) -> AsyncTask<ProbeStabilizationTask> {
    AsyncTask::new(ProbeStabilizationTask { path })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_ram_cache_registration_tracks_live_playback_and_prunes_dropped_handles() {
        let cache = Arc::new(Mutex::new(PreviewRamCache::new(1024 * 1024)));
        register_active_ram_cache(Arc::clone(&cache));
        let live = active_ram_caches();
        assert!(
            live.iter().any(|c| Arc::ptr_eq(c, &cache)),
            "registered active RAM cache handle must be surfaced to ExportHooks"
        );
        drop(live);
        let weak = Arc::downgrade(&cache);
        drop(cache);
        assert_eq!(weak.strong_count(), 0);
        let after = active_ram_caches();
        assert!(
            after.iter().all(|c| !Arc::downgrade(c).ptr_eq(&weak)),
            "dropped playback RAM cache must be pruned automatically"
        );
    }
}
