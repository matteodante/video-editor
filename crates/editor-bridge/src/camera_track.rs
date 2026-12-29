//! Native N-API 3D Camera Tracking IPC operations (`solveCameraTrack`, `computeGroundPlane`)
//! delegating to `editor_engine::camera_solver`.

use std::path::PathBuf;

use editor_engine::camera_solver::{
    CameraSolveConfig, CameraSolveResult, align_solve_to_ground_plane, fit_ground_plane,
    solve_camera_track_video,
};
use editor_engine::ram_cache::MemoryBudget;
use napi::bindgen_prelude::*;
use napi_derive::napi;
use serde::Deserialize;

fn reason(e: impl std::fmt::Display) -> Error {
    Error::new(Status::GenericFailure, e.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SolveCameraTrackRequest {
    pub media_path: String,
    pub start_frame: i64,
    pub end_frame: i64,
    #[serde(default)]
    pub config: CameraSolveConfig,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputeGroundPlaneRequest {
    pub solve: CameraSolveResult,
    #[serde(default)]
    pub point_ids: Vec<u32>,
    #[serde(default)]
    pub selected_points: Vec<[f64; 3]>,
    #[serde(default)]
    pub target_world_distance: Option<f64>,
    #[serde(default = "default_true")]
    pub align_solve: bool,
}

fn default_true() -> bool {
    true
}

pub struct SolveCameraTrackTask {
    request_json: String,
}

impl Task for SolveCameraTrackTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> Result<Self::Output> {
        let req: SolveCameraTrackRequest =
            serde_json::from_str(&self.request_json).map_err(reason)?;
        let path = PathBuf::from(&req.media_path);
        let budget = MemoryBudget::default();
        let result = solve_camera_track_video(
            &path,
            req.start_frame,
            req.end_frame,
            &req.config,
            &budget,
            None,
            |_| {},
        )
        .map_err(reason)?;
        serde_json::to_string(&result).map_err(reason)
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

/// Runs pure-Rust bundle-adjusted SfM 3D camera solving over a decoded video span off the JS loop.
#[napi(js_name = "solveCameraTrack")]
pub fn solve_camera_track(request_json: String) -> AsyncTask<SolveCameraTrackTask> {
    AsyncTask::new(SolveCameraTrackTask { request_json })
}

/// Fits a ground plane from 3+ selected 3D track points (by `pointIds` or explicit 3D coordinates)
/// and returns orthonormal basis + aligned camera solve & ready-to-insert 3D layer transforms.
#[napi(js_name = "computeGroundPlane")]
pub fn compute_ground_plane(request_json: String) -> Result<String> {
    let req: ComputeGroundPlaneRequest = serde_json::from_str(&request_json).map_err(reason)?;
    let mut pts: Vec<[f64; 3]> = req.selected_points;
    if pts.is_empty() && !req.point_ids.is_empty() {
        for pid in &req.point_ids {
            if let Some(found) = req.solve.points_3d.iter().find(|p| p.id == *pid) {
                pts.push(found.position);
            }
        }
    }
    if pts.len() < 3 {
        return Err(reason(
            "computeGroundPlane requires at least 3 valid 3D track points",
        ));
    }
    if req.align_solve {
        let aligned = align_solve_to_ground_plane(&req.solve, &pts, req.target_world_distance)
            .map_err(reason)?;
        serde_json::to_string(&aligned).map_err(reason)
    } else {
        let ref_cam = req
            .solve
            .poses
            .first()
            .ok_or_else(|| reason("camera solve contains no poses"))?;
        let fit = fit_ground_plane(&pts, ref_cam).map_err(reason)?;
        serde_json::to_string(&fit).map_err(reason)
    }
}
