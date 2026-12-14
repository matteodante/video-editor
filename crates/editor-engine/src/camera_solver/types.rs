use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

use glam::{DMat3, DVec3};
use serde::{Deserialize, Serialize};

/// Default full-frame film / sensor width in millimetres (matches `Camera3D::with_defaults`).
pub const DEFAULT_FILM_SIZE_MM: f64 = 36.0;
/// Default AE-world distance from camera 0 to ground-plane origin after world alignment.
pub const DEFAULT_WORLD_SCALE_DISTANCE: f64 = 1000.0;

/// Focal length handling mode for the SfM solver.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum FocalLengthMode {
    /// Estimate and refine shared focal length jointly during bundle adjustment.
    #[default]
    Auto,
    /// Fixed known focal length in millimetres (on `film_size_mm` sensor).
    FixedMm {
        #[serde(rename = "focalLengthMm")]
        focal_length_mm: f64,
    },
    /// Fixed known focal length directly in pixels.
    FixedPx {
        #[serde(rename = "focalLengthPx")]
        focal_length_px: f64,
    },
}

/// Configuration for [`super::solve_camera_track_frames`] and [`super::solve_camera_track_video`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CameraSolveConfig {
    /// Focal length estimation or fixed-lens mode.
    #[serde(default)]
    pub focal_mode: FocalLengthMode,
    /// Sensor / film width in millimetres (default `36.0`).
    #[serde(default = "default_film_size_mm")]
    pub film_size_mm: f64,
    /// Target maximum concurrent active 2D feature tracks per frame.
    #[serde(default = "default_max_features")]
    pub max_features: usize,
    /// Spatial grid columns for uniform feature distribution.
    #[serde(default = "default_grid_cols")]
    pub grid_cols: usize,
    /// Spatial grid rows for uniform feature distribution.
    #[serde(default = "default_grid_rows")]
    pub grid_rows: usize,
    /// Number of pyramid levels for KLT tracking.
    #[serde(default = "default_pyramid_levels")]
    pub pyramid_levels: u32,
    /// Half-width of the KLT tracking patch in pixels (`radius = 4` -> `9x9`).
    #[serde(default = "default_klt_radius")]
    pub klt_radius: i32,
    /// Maximum forward-backward round-trip drift in pixels before dropping a track.
    #[serde(default = "default_fb_threshold")]
    pub forward_backward_threshold_px: f64,
    /// Minimum patch ZNCC similarity `[0, 1]` to accept a KLT observation.
    #[serde(default = "default_min_zncc")]
    pub min_zncc: f64,
    /// Frames between spatial re-seeding passes when active features drop.
    #[serde(default = "default_reseed_interval")]
    pub reseed_interval: usize,
    /// Maximum global bundle adjustment iterations.
    #[serde(default = "default_ba_iterations")]
    pub max_ba_iterations: usize,
    /// Huber robust loss threshold in pixels for bundle adjustment.
    #[serde(default = "default_huber_delta")]
    pub huber_delta_px: f64,
    /// Optional explicit initial focal length hint in pixels when `focal_mode == Auto`.
    #[serde(default)]
    pub initial_focal_px_hint: Option<f64>,
}

fn default_film_size_mm() -> f64 {
    DEFAULT_FILM_SIZE_MM
}
fn default_max_features() -> usize {
    240
}
fn default_grid_cols() -> usize {
    12
}
fn default_grid_rows() -> usize {
    8
}
fn default_pyramid_levels() -> u32 {
    5
}
fn default_klt_radius() -> i32 {
    4
}
fn default_fb_threshold() -> f64 {
    0.75
}
fn default_min_zncc() -> f64 {
    0.78
}
fn default_reseed_interval() -> usize {
    4
}
fn default_ba_iterations() -> usize {
    20
}
fn default_huber_delta() -> f64 {
    2.0
}

impl Default for CameraSolveConfig {
    fn default() -> Self {
        Self {
            focal_mode: FocalLengthMode::Auto,
            film_size_mm: default_film_size_mm(),
            max_features: default_max_features(),
            grid_cols: default_grid_cols(),
            grid_rows: default_grid_rows(),
            pyramid_levels: default_pyramid_levels(),
            klt_radius: default_klt_radius(),
            forward_backward_threshold_px: default_fb_threshold(),
            min_zncc: default_min_zncc(),
            reseed_interval: default_reseed_interval(),
            max_ba_iterations: default_ba_iterations(),
            huber_delta_px: default_huber_delta(),
            initial_focal_px_hint: None,
        }
    }
}

/// Structured progress update emitted throughout a 3D camera solve.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CameraSolveProgress {
    /// Overall solve progress in `[0.0, 1.0]`.
    pub progress: f64,
    /// Machine-readable stage key (`extractingFeatures`, `initializing`, `resectioning`,
    /// `bundleAdjustment`, `finalizing`).
    pub stage: String,
    /// Current number of active 2D/3D tracks.
    pub track_count: usize,
    /// Number of frames solved so far.
    pub solved_frames: usize,
    /// Total frames in the requested span.
    pub total_frames: usize,
    /// Latest measured reprojection RMS error in pixels (`0.0` before initial reconstruction).
    pub rms_error_px: f64,
}

/// Errors returned by the SfM 3D camera solver.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CameraSolveError {
    InvalidInput(String),
    Cancelled,
    MemoryBudgetExceeded {
        needed_bytes: u64,
        budget_bytes: u64,
    },
    InsufficientParallax(String),
    SolveFailed(String),
}

impl fmt::Display for CameraSolveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(msg) => write!(f, "invalid camera solve input: {msg}"),
            Self::Cancelled => write!(f, "camera solve cancelled"),
            Self::MemoryBudgetExceeded {
                needed_bytes,
                budget_bytes,
            } => write!(
                f,
                "camera solve requires {needed_bytes} bytes, exceeding memory budget of {budget_bytes} bytes"
            ),
            Self::InsufficientParallax(msg) => write!(f, "insufficient parallax: {msg}"),
            Self::SolveFailed(msg) => write!(f, "camera solve failed: {msg}"),
        }
    }
}

impl std::error::Error for CameraSolveError {}

/// Solved per-frame 3D camera extrinsics aligned with `editor-core::scene3d` (`OneNode` `Camera3D`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SolvedCameraPose {
    /// Timeline frame index.
    pub frame: i64,
    /// Camera eye position in world coordinates (`+X` right, `+Y` down, `+Z` forward).
    pub position: [f64; 3],
    /// Camera Euler ZYX orientation `[rx_deg, ry_deg, rz_deg]` matching `Camera3D::orientation`.
    pub orientation: [f64; 3],
    /// Row-major `3x3` world-to-camera rotation matrix (`R_w2c`).
    pub rotation_w2c: [f64; 9],
    /// World-to-camera translation vector (`t_w2c = -R_w2c * position`).
    pub translation_w2c: [f64; 3],
    /// Per-frame mean 2D reprojection RMS error in pixels.
    pub reprojection_rms_px: f64,
    /// Number of inlier 3D landmarks observed in this frame.
    pub inlier_count: usize,
}

/// A 2D image-space observation of a 3D track point on one frame.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackObservation2D {
    pub frame: i64,
    pub position: [f64; 2],
    pub reprojection_error_px: f64,
}

/// A reconstructed 3D scene landmark with its per-frame 2D projections and error metrics.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SolvedTrackPoint3D {
    pub id: u32,
    pub position: [f64; 3],
    pub mean_reprojection_error_px: f64,
    pub observations: Vec<TrackObservation2D>,
}

/// Full output of a bundle-adjusted 3D camera solve.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CameraSolveResult {
    pub width: u32,
    pub height: u32,
    pub start_frame: i64,
    pub focal_length_px: f64,
    pub focal_length_mm: f64,
    pub film_size_mm: f64,
    pub principal_point: [f64; 2],
    /// Global root-mean-square 2D reprojection error across all inlier observations (pixels).
    pub rms_reprojection_error_px: f64,
    /// Total 2D tracklets extracted before filtering.
    pub extracted_track_count: usize,
    /// Solved camera pose for every frame in the sequence.
    pub poses: Vec<SolvedCameraPose>,
    /// Reconstructed 3D landmarks (point cloud).
    pub points_3d: Vec<SolvedTrackPoint3D>,
    /// Peak working memory reserved for this solve in bytes.
    pub estimated_memory_bytes: u64,
}

/// Ready-to-insert 3D layer transform on a selected plane.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaneTargetTransform {
    pub position: [f64; 3],
    pub orientation: [f64; 3],
    pub scale: [f64; 3],
}

/// Ground-plane fit and orthonormal basis (`right`, `up`, `forward`) plus ready-to-insert layer transforms.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroundPlaneFit {
    /// Centroid of the selected 3+ points in pre-alignment coordinates.
    pub origin: [f64; 3],
    /// Unit plane normal pointing toward the camera hemisphere (`up`).
    pub normal: [f64; 3],
    /// Orthonormal ground-plane `+X` (right) unit vector.
    pub right: [f64; 3],
    /// Orthonormal ground-plane up unit vector (`== normal`).
    pub up: [f64; 3],
    /// Orthonormal ground-plane `+Z` (forward) unit vector (`right x (-up)`).
    pub forward: [f64; 3],
    /// RMS perpendicular distance of the input points to the fitted plane.
    pub plane_rms_error: f64,
    /// Transform for a 3D Null standing on the plane (in aligned world space when aligned, or raw space).
    pub null_3d: PlaneTargetTransform,
    /// Transform for upright 3D Text resting on the plane facing the camera.
    pub text_3d: PlaneTargetTransform,
    /// Transform for a flat Shadow Catcher plane lying flush on the ground plane (`y = 0`).
    pub shadow_catcher: PlaneTargetTransform,
}

/// Result of aligning a [`CameraSolveResult`] to a user-selected ground plane.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroundPlaneAlignment {
    /// Fitted ground-plane geometry in the pre-alignment coordinate frame.
    pub plane: GroundPlaneFit,
    /// Uniform positive similarity scale applied during alignment.
    pub world_scale: f64,
    /// Aligned camera solve (origin at ground-plane centroid, ground plane at `y = 0`, up = `(0, -1, 0)`).
    pub aligned_solve: CameraSolveResult,
}

/// Estimates the peak working-set bytes required for solving `frame_count` frames at `width x height`.
pub fn estimate_solve_memory_bytes(
    width: u32,
    height: u32,
    frame_count: usize,
    max_features: usize,
) -> u64 {
    let px = u64::from(width).saturating_mul(u64::from(height));
    let two_pyramids = px.saturating_mul(4).saturating_mul(8) / 3;
    let detect_buf = px.saturating_mul(4);
    let tracks_bytes = (max_features as u64)
        .saturating_mul(4)
        .saturating_mul(frame_count as u64)
        .saturating_mul(32);
    let n_cam = (frame_count as u64).saturating_mul(6).saturating_add(1);
    let schur_bytes = n_cam.saturating_mul(n_cam).saturating_mul(8);
    two_pyramids
        .saturating_add(detect_buf)
        .saturating_add(tracks_bytes)
        .saturating_add(schur_bytes)
}

pub(super) fn check_cancelled(cancel: Option<&AtomicBool>) -> Result<(), CameraSolveError> {
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        Err(CameraSolveError::Cancelled)
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct CamPose {
    pub(super) r: DMat3,
    pub(super) t: DVec3,
    pub(super) solved: bool,
}

impl CamPose {
    pub(super) fn identity() -> Self {
        Self {
            r: DMat3::IDENTITY,
            t: DVec3::ZERO,
            solved: true,
        }
    }

    pub(super) fn unsolved() -> Self {
        Self {
            r: DMat3::IDENTITY,
            t: DVec3::ZERO,
            solved: false,
        }
    }

    #[inline]
    pub(super) fn center(&self) -> DVec3 {
        -(self.r.transpose() * self.t)
    }

    #[inline]
    pub(super) fn project(&self, x_world: DVec3, f: f64, cx: f64, cy: f64) -> Option<[f64; 2]> {
        let p = self.r * x_world + self.t;
        if p.z <= 1e-6 || !p.z.is_finite() {
            return None;
        }
        let inv_z = 1.0 / p.z;
        Some([cx + f * p.x * inv_z, cy + f * p.y * inv_z])
    }
}
