use crate::reason;
use napi::bindgen_prelude::*;
use napi_derive::napi;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

#[napi(object)]
pub struct MediaProbeJs {
    pub media_type: String,
    pub mime_type: String,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub fps_num: u32,
    pub fps_den: u32,
    pub codec: Option<String>,
    pub bitrate: f64,
    pub bit_depth: Option<u32>,
    pub audio_codec: Option<String>,
    pub audio_codec_supported: bool,
    pub audio_sample_rate: Option<u32>,
    pub audio_channels: Option<u32>,
    pub drone_model: Option<String>,
    pub rotation_degrees: f64,
    pub is_vfr: bool,
    pub frame_rate_is_constant: bool,
    pub min_fps: f64,
    pub max_fps: f64,
    pub gop_interval: f64,
    pub keyframe_timestamps: Vec<f64>,
    pub warnings: Option<Vec<String>>,
}

#[napi(object)]
pub struct FilmstripTileJs {
    pub timestamp: f64,
    pub width: u32,
    pub height: u32,
    pub path: String,
}

#[napi(object)]
pub struct ProxyResultJs {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub bytes: f64,
    pub codec: String,
}

pub(crate) struct ProxyJobState {
    pub(crate) cancel: Arc<AtomicBool>,
    pub(crate) progress: f32,
}

pub(crate) fn proxy_jobs() -> &'static Mutex<HashMap<String, ProxyJobState>> {
    static JOBS: OnceLock<Mutex<HashMap<String, ProxyJobState>>> = OnceLock::new();
    JOBS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn remove_proxy_job_if_matches(media_id: &str, cancel: &Arc<AtomicBool>) {
    if let Ok(mut jobs) = proxy_jobs().lock()
        && jobs
            .get(media_id)
            .is_some_and(|job| Arc::ptr_eq(&job.cancel, cancel))
    {
        jobs.remove(media_id);
    }
}

pub struct ProbeMediaTask {
    path: String,
}

impl Task for ProbeMediaTask {
    type Output = MediaProbeJs;
    type JsValue = MediaProbeJs;

    fn compute(&mut self) -> Result<Self::Output> {
        let path = std::path::Path::new(&self.path);
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase());
        if matches!(ext.as_deref(), Some("glb" | "gltf")) {
            let _ = editor_engine::gltf_loader::load_gltf_file(path).map_err(reason)?;
            let mime = if ext.as_deref() == Some("glb") {
                "model/gltf-binary"
            } else {
                "model/gltf+json"
            };
            return Ok(MediaProbeJs {
                media_type: "gltf".into(),
                mime_type: mime.into(),
                duration: 0.0,
                width: 0,
                height: 0,
                fps: 0.0,
                fps_num: 0,
                fps_den: 1,
                codec: Some("gltf".into()),
                bitrate: 0.0,
                bit_depth: None,
                audio_codec: None,
                audio_codec_supported: true,
                audio_sample_rate: None,
                audio_channels: None,
                drone_model: None,
                rotation_degrees: 0.0,
                is_vfr: false,
                frame_rate_is_constant: true,
                min_fps: 0.0,
                max_fps: 0.0,
                gop_interval: 0.0,
                keyframe_timestamps: Vec::new(),
                warnings: None,
            });
        }
        let probed = editor_media::probe::probe_media(path).map_err(|e| reason(e.to_string()))?;
        Ok(MediaProbeJs {
            media_type: probed.media_type,
            mime_type: probed.mime_type,
            duration: probed.duration,
            width: probed.width,
            height: probed.height,
            fps: probed.fps,
            fps_num: probed.fps_fraction.0,
            fps_den: probed.fps_fraction.1,
            codec: probed.codec,
            bitrate: probed.bitrate as f64,
            bit_depth: probed.bit_depth,
            audio_codec: probed.audio_codec,
            audio_codec_supported: probed.audio_codec_supported,
            audio_sample_rate: probed.audio_sample_rate,
            audio_channels: probed.audio_channels,
            drone_model: probed.drone_model,
            rotation_degrees: probed.rotation_degrees,
            is_vfr: probed.is_vfr,
            frame_rate_is_constant: probed.frame_rate_is_constant,
            min_fps: probed.min_fps,
            max_fps: probed.max_fps,
            gop_interval: probed.gop_interval,
            keyframe_timestamps: probed.keyframe_timestamps,
            warnings: (!probed.warnings.is_empty()).then_some(probed.warnings),
        })
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

#[napi]
pub fn probe_media_file(path: String) -> AsyncTask<ProbeMediaTask> {
    AsyncTask::new(ProbeMediaTask { path })
}

pub struct ExtractThumbnailTask {
    path: String,
    at_seconds: f64,
    width: u32,
    height: u32,
    out_path: String,
}

impl Task for ExtractThumbnailTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> Result<Self::Output> {
        let png_bytes = editor_media::thumbnail::extract_thumbnail(
            std::path::Path::new(&self.path),
            self.at_seconds,
            self.width,
            self.height,
        )
        .map_err(|e| reason(e.to_string()))?;
        let out = PathBuf::from(&self.out_path);
        if let Some(parent) = out.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| reason(e.to_string()))?;
        }
        static NEXT_THUMB_TMP_SEQ: AtomicU64 = AtomicU64::new(1);
        let seq = NEXT_THUMB_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = out.with_extension(format!("tmp-{}-{seq}.png", std::process::id()));
        if let Err(e) = std::fs::write(&tmp, &png_bytes.png) {
            let _ = std::fs::remove_file(&tmp);
            return Err(reason(e.to_string()));
        }
        if let Err(e) = std::fs::rename(&tmp, &out) {
            let _ = std::fs::remove_file(&tmp);
            return Err(reason(e.to_string()));
        }
        Ok(out.to_string_lossy().into_owned())
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

#[napi]
pub fn extract_thumbnail_file(
    path: String,
    at_seconds: f64,
    width: u32,
    height: u32,
    out_path: String,
) -> AsyncTask<ExtractThumbnailTask> {
    AsyncTask::new(ExtractThumbnailTask {
        path,
        at_seconds,
        width,
        height,
        out_path,
    })
}

pub struct ExtractFilmstripTask {
    path: String,
    timestamps: Vec<f64>,
    tile_width: u32,
    tile_height: u32,
    out_dir: String,
}

impl Task for ExtractFilmstripTask {
    type Output = Vec<FilmstripTileJs>;
    type JsValue = Vec<FilmstripTileJs>;

    fn compute(&mut self) -> Result<Self::Output> {
        let out_dir = PathBuf::from(&self.out_dir);
        let tiles = editor_media::thumbnail::extract_filmstrip(
            std::path::Path::new(&self.path),
            &self.timestamps,
            self.tile_width,
            self.tile_height,
            Some(&out_dir),
        )
        .map_err(|e| reason(e.to_string()))?;
        Ok(tiles
            .into_iter()
            .filter_map(|t| {
                let p = t.path?;
                Some(FilmstripTileJs {
                    timestamp: t.timestamp,
                    width: t.width,
                    height: t.height,
                    path: p.to_string_lossy().into_owned(),
                })
            })
            .collect())
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

#[napi]
pub fn extract_filmstrip_files(
    path: String,
    timestamps: Vec<f64>,
    tile_width: u32,
    tile_height: u32,
    out_dir: String,
) -> AsyncTask<ExtractFilmstripTask> {
    AsyncTask::new(ExtractFilmstripTask {
        path,
        timestamps,
        tile_width,
        tile_height,
        out_dir,
    })
}

pub struct GenerateProxyTask {
    media_id: String,
    source: String,
    out_path: String,
    max_width: Option<u32>,
    max_height: Option<u32>,
    bit_rate: Option<f64>,
    gop_size: Option<i32>,
    cancel: Arc<AtomicBool>,
}

impl Task for GenerateProxyTask {
    type Output = ProxyResultJs;
    type JsValue = ProxyResultJs;

    fn compute(&mut self) -> Result<Self::Output> {
        let defaults = editor_engine::proxy::ProxyOptions::default();
        let options = editor_engine::proxy::ProxyOptions {
            max_width: self.max_width.unwrap_or(defaults.max_width),
            max_height: self.max_height.unwrap_or(defaults.max_height),
            bit_rate: self
                .bit_rate
                .map(|b| b.round() as i64)
                .unwrap_or(defaults.bit_rate),
            gop_size: self.gop_size.unwrap_or(defaults.gop_size),
        };
        let media_id = self.media_id.clone();
        let res = editor_engine::proxy::generate_proxy(
            std::path::Path::new(&self.source),
            std::path::Path::new(&self.out_path),
            &options,
            &self.cancel,
            |p| {
                if let Ok(mut jobs) = proxy_jobs().lock()
                    && let Some(job) = jobs.get_mut(&media_id)
                    && Arc::ptr_eq(&job.cancel, &self.cancel)
                {
                    job.progress = p;
                }
            },
        );
        remove_proxy_job_if_matches(&self.media_id, &self.cancel);
        let summary = res.map_err(reason)?;
        Ok(ProxyResultJs {
            path: summary.path.to_string_lossy().into_owned(),
            width: summary.width,
            height: summary.height,
            frames: summary.frames.max(0) as u32,
            bytes: summary.bytes as f64,
            codec: summary.codec,
        })
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

#[napi]
pub fn generate_proxy_file(
    media_id: String,
    source: String,
    out_path: String,
    max_width: Option<u32>,
    max_height: Option<u32>,
    bit_rate: Option<f64>,
    gop_size: Option<i32>,
) -> AsyncTask<GenerateProxyTask> {
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut jobs = proxy_jobs()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(prev) = jobs.get(&media_id) {
            prev.cancel.store(true, Ordering::Relaxed);
        }
        jobs.insert(
            media_id.clone(),
            ProxyJobState {
                cancel: cancel.clone(),
                progress: 0.0,
            },
        );
    }
    AsyncTask::new(GenerateProxyTask {
        media_id,
        source,
        out_path,
        max_width,
        max_height,
        bit_rate,
        gop_size,
        cancel,
    })
}

#[napi]
pub fn proxy_progress(media_id: String) -> f64 {
    proxy_jobs()
        .lock()
        .ok()
        .and_then(|jobs| jobs.get(&media_id).map(|j| f64::from(j.progress)))
        .unwrap_or(-1.0)
}

#[napi]
pub fn cancel_proxy_generation(media_id: String) {
    if let Ok(jobs) = proxy_jobs().lock()
        && let Some(job) = jobs.get(&media_id)
    {
        job.cancel.store(true, Ordering::Relaxed);
    }
}

#[napi(object)]
pub struct AudioTelemetryJs {
    pub sample_position: f64,
    pub time_seconds: f64,
    pub frame: u32,
    pub playing: bool,
    pub peak_l: f64,
    pub peak_r: f64,
    pub rms_l: f64,
    pub rms_r: f64,
    pub underruns: f64,
    pub headless: bool,
    /// The clock is a reverse play's.
    pub reverse: bool,
    /// Root tracks, then submix buses, in signal order.
    pub strips: Vec<StripTelemetryJs>,
    pub loudness: LoudnessJs,
    /// The output device's rate and channel count; 0 when headless.
    pub output_rate: u32,
    pub output_channels: u32,
}

/// A mixer strip's level after its fader and pan; loudness in LUFS, absent until measurable; the fader
/// (dB) and pan it last played at, automation and live moves included.
#[napi(object)]
pub struct StripTelemetryJs {
    pub id: String,
    pub peak_l: f64,
    pub peak_r: f64,
    pub rms_l: f64,
    pub rms_r: f64,
    pub momentary: Option<f64>,
    pub short_term: Option<f64>,
    pub integrated: Option<f64>,
    pub volume_db: f64,
    pub pan: f64,
    pub gain_reduction_db: f64,
}

/// The master's BS.1770 loudness (LUFS) and maximum true-peak (dB TP) since playback started from a
/// new position; absent until measurable.
#[napi(object)]
pub struct LoudnessJs {
    pub momentary: Option<f64>,
    pub short_term: Option<f64>,
    pub integrated: Option<f64>,
    pub momentary_max: Option<f64>,
    pub short_term_max: Option<f64>,
    pub true_peak_db: Option<f64>,
}

/// A measurement, or nothing for the `-inf` of silence or too little signal.
pub(crate) fn finite(v: f64) -> Option<f64> {
    v.is_finite().then_some(v)
}

#[napi(object)]
pub struct WaveformPeaksJs {
    pub peaks: Float32Array,
    pub duration: f64,
    pub samples_per_second: u32,
}

pub struct ExtractWaveformTask {
    path: String,
    samples_per_second: u32,
}

impl Task for ExtractWaveformTask {
    type Output = editor_media::audio::WaveformPeaks;
    type JsValue = WaveformPeaksJs;

    fn compute(&mut self) -> Result<Self::Output> {
        editor_media::audio::extract_waveform_peaks(
            std::path::Path::new(&self.path),
            self.samples_per_second,
        )
        .map_err(|e| reason(e.to_string()))
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(WaveformPeaksJs {
            peaks: Float32Array::new(output.peaks),
            duration: output.duration,
            samples_per_second: output.samples_per_second,
        })
    }
}

#[napi]
pub fn extract_waveform_file(
    path: String,
    samples_per_second: Option<u32>,
) -> AsyncTask<ExtractWaveformTask> {
    AsyncTask::new(ExtractWaveformTask {
        path,
        samples_per_second: samples_per_second.unwrap_or(500),
    })
}

pub struct SongBeatsTask {
    path: String,
    models_root: String,
    runtime_path: String,
}

impl Task for SongBeatsTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> Result<Self::Output> {
        let found = editor_engine::beats::song_beats(
            Path::new(&self.path),
            Path::new(&self.models_root),
            Path::new(&self.runtime_path),
            &Default::default(),
        )
        .map_err(reason)?;
        serde_json::to_string(&found).map_err(|e| reason(e.to_string()))
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

pub struct SceneCutsTask {
    path: String,
}

impl Task for SceneCutsTask {
    type Output = Vec<f64>;
    type JsValue = Vec<f64>;

    fn compute(&mut self) -> Result<Self::Output> {
        let mut footage = editor_engine::scenes::video::VideoFootage::open(Path::new(&self.path))
            .map_err(reason)?;
        let report = editor_engine::scenes::analyze(&mut footage, &Default::default(), &mut |_| {})
            .map_err(reason)?;
        Ok(report.cuts.iter().map(|cut| cut.at_seconds).collect())
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

/// Finds the hard cuts of a video file, in seconds, each the time of the first picture after the cut.
#[napi(js_name = "sceneCuts")]
pub fn scene_cuts(path: String) -> AsyncTask<SceneCutsTask> {
    AsyncTask::new(SceneCutsTask { path })
}

/// Finds the beats and bars of a media file; resolves to the JSON of `SongBeats`, or `null` when it has no beat.
#[napi(js_name = "songBeats")]
pub fn song_beats(
    path: String,
    models_root: String,
    runtime_path: String,
) -> AsyncTask<SongBeatsTask> {
    AsyncTask::new(SongBeatsTask {
        path,
        models_root,
        runtime_path,
    })
}
