//! Native N-API multicam synchronization and grid hit-test bindings
//! (`syncMulticamAudio`, `syncMulticamTimecode`, `multicamGridHitTest`)
//! delegating to `editor_engine::multicam_sync` and `editor_engine::render_graph::multicam`.

use std::path::{Path, PathBuf};

use editor_engine::multicam_sync::{
    TimecodeAngleInput, sync_by_timecode, sync_media_files_by_audio,
};
use editor_engine::render_graph::multicam::{MulticamGridLayout, angle_at_normalized_point};
use napi::bindgen_prelude::*;
use napi_derive::napi;
use serde::Deserialize;

fn reason(e: impl std::fmt::Display) -> Error {
    Error::new(Status::GenericFailure, e.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncMulticamAudioRequest {
    pub media_paths: Vec<String>,
    pub timeline_fps: f64,
    #[serde(default)]
    pub reference_index: usize,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncMulticamTimecodeRequest {
    pub angles: Vec<TimecodeAngleInput>,
    pub timeline_fps: f64,
    #[serde(default)]
    pub reference_index: usize,
}

pub struct SyncMulticamAudioTask {
    request_json: String,
}

impl Task for SyncMulticamAudioTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> Result<Self::Output> {
        let req: SyncMulticamAudioRequest =
            serde_json::from_str(&self.request_json).map_err(reason)?;
        let path_bufs: Vec<PathBuf> = req.media_paths.iter().map(PathBuf::from).collect();
        let paths: Vec<&Path> = path_bufs.iter().map(PathBuf::as_path).collect();
        let result = sync_media_files_by_audio(&paths, req.timeline_fps, req.reference_index)
            .map_err(reason)?;
        serde_json::to_string(&result).map_err(reason)
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

/// Decodes 16 kHz mono audio from media files and computes FFT GCC-PHAT multicam sync offsets off the JS loop.
#[napi(js_name = "syncMulticamAudio")]
pub fn sync_multicam_audio(request_json: String) -> AsyncTask<SyncMulticamAudioTask> {
    AsyncTask::new(SyncMulticamAudioTask { request_json })
}

/// Computes exact SMPTE timecode alignment offsets across multicam camera angles.
#[napi(js_name = "syncMulticamTimecode")]
pub fn sync_multicam_timecode(request_json: String) -> Result<String> {
    let req: SyncMulticamTimecodeRequest = serde_json::from_str(&request_json).map_err(reason)?;
    let result =
        sync_by_timecode(&req.angles, req.timeline_fps, req.reference_index).map_err(reason)?;
    serde_json::to_string(&result).map_err(reason)
}

/// Maps a normalized `(nx, ny)` pointer coordinate on the `multicam` viewport to a zero-based angle index.
#[napi(js_name = "multicamGridHitTest")]
pub fn multicam_grid_hit_test(layout: String, nx: f64, ny: f64) -> Result<Option<u32>> {
    let parsed = MulticamGridLayout::parse(&layout).ok_or_else(|| {
        Error::new(
            Status::InvalidArg,
            format!("unknown multicam layout `{layout}`"),
        )
    })?;
    Ok(angle_at_normalized_point(parsed, nx as f32, ny as f32).map(|i| i as u32))
}
