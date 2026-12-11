//! Native N-API tracking IPC operations (`trackPoint`, `trackPlanar`, `trackMask`)
//! delegating to `editor_engine::tracker` and returning typed JSON payloads for the UI/worker.

use std::path::PathBuf;

use editor_core::track::{PlanarTrackConfig, PointTrackConfig, TrackDirection, TrackPathVertex};
use editor_engine::tracker::{
    decode_video_luma_span, track_mask_video, track_planar_video, track_point_video,
    track_two_points_sequence,
};
use editor_types::layer::PathVertex;
use napi::bindgen_prelude::*;
use napi_derive::napi;
use serde::Deserialize;

fn reason(e: impl std::fmt::Display) -> Error {
    Error::new(Status::GenericFailure, e.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackPointRequest {
    pub media_path: String,
    pub start_frame: i64,
    pub end_frame: i64,
    pub reference_frame: i64,
    pub position: [f64; 2],
    #[serde(default)]
    pub secondary_position: Option<[f64; 2]>,
    #[serde(default)]
    pub direction: TrackDirection,
    #[serde(default)]
    pub config: PointTrackConfig,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackPlanarRequest {
    pub media_path: String,
    pub start_frame: i64,
    pub end_frame: i64,
    pub reference_frame: i64,
    pub quad: [[f64; 2]; 4],
    #[serde(default)]
    pub direction: TrackDirection,
    #[serde(default)]
    pub config: PlanarTrackConfig,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackMaskRequest {
    pub media_path: String,
    pub start_frame: i64,
    pub end_frame: i64,
    pub reference_frame: i64,
    pub vertices: Vec<TrackPathVertex>,
    #[serde(default)]
    pub direction: TrackDirection,
    #[serde(default)]
    pub config: PlanarTrackConfig,
}

/// Runs 2D single-point or two-point KLT tracking over a decoded video span.
#[napi(js_name = "trackPoint")]
pub fn track_point(request_json: String) -> Result<String> {
    let req: TrackPointRequest = serde_json::from_str(&request_json).map_err(reason)?;
    let path = PathBuf::from(&req.media_path);
    if let Some(secondary) = req.secondary_position {
        let frames =
            decode_video_luma_span(&path, req.start_frame, req.end_frame).map_err(reason)?;
        let ref_idx = (req.reference_frame - req.start_frame)
            .clamp(0, (frames.len().saturating_sub(1)) as i64) as usize;
        let curve = track_two_points_sequence(
            &frames,
            req.start_frame,
            ref_idx,
            req.position,
            secondary,
            req.direction,
            &req.config,
        )
        .map_err(reason)?;
        serde_json::to_string(&curve).map_err(reason)
    } else {
        let curve = track_point_video(
            &path,
            req.start_frame,
            req.end_frame,
            req.reference_frame,
            req.position,
            req.direction,
            &req.config,
        )
        .map_err(reason)?;
        serde_json::to_string(&curve).map_err(reason)
    }
}

/// Runs 4-corner planar homography tracking over a decoded video span.
#[napi(js_name = "trackPlanar")]
pub fn track_planar(request_json: String) -> Result<String> {
    let req: TrackPlanarRequest = serde_json::from_str(&request_json).map_err(reason)?;
    let path = PathBuf::from(&req.media_path);
    let curve = track_planar_video(
        &path,
        req.start_frame,
        req.end_frame,
        req.reference_frame,
        req.quad,
        req.direction,
        &req.config,
    )
    .map_err(reason)?;
    serde_json::to_string(&curve).map_err(reason)
}

/// Runs closed Bézier mask polygon tracking over a decoded video span.
#[napi(js_name = "trackMask")]
pub fn track_mask(request_json: String) -> Result<String> {
    let req: TrackMaskRequest = serde_json::from_str(&request_json).map_err(reason)?;
    let path = PathBuf::from(&req.media_path);
    let vertices: Vec<PathVertex> = req.vertices.into_iter().map(Into::into).collect();
    let curve = track_mask_video(
        &path,
        req.start_frame,
        req.end_frame,
        req.reference_frame,
        &vertices,
        req.direction,
        &req.config,
    )
    .map_err(reason)?;
    serde_json::to_string(&curve).map_err(reason)
}
