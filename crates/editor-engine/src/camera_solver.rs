//! Pure-Rust Bundle-Adjusted Structure-from-Motion (SfM) 3D Camera Tracker.
//!
//! Zero external GPL/MPL vision libraries: built strictly on `glam` and in-tree linear algebra.
//!
//! Pipeline stages:
//! 1. Shi-Tomasi corner detection with spatial grid bucketing and sub-pixel refinement.
//! 2. Forward-backward multi-scale pyramidal Lucas-Kanade (KLT) tracking (reusing `GrayPyramid`
//!    from `crate::tracker` and `editor-gpu::effects::flow` pyramid helpers) with automatic
//!    grid-bucket re-seeding to maintain dense long tracklets across the sequence.
//! 3. Two-view initialization via normalized 8-point Essential matrix RANSAC with Sampson
//!    epipolar error, 4-pose SVD decomposition, cheirality check, and linear DLT triangulation.
//! 4. Incremental P3P (Grunert quartic + Kabsch) RANSAC resectioning with motion-prior
//!    hypotheses, iterative 6-DOF Levenberg-Marquardt pose refinement (Huber loss), and
//!    continuous multi-view DLT triangulation of new 3D landmarks.
//! 5. Global sparse Levenberg-Marquardt Bundle Adjustment via exact Schur complement point
//!    elimination with Huber robust loss, jointly optimizing per-frame camera extrinsics,
//!    optional shared focal length, and 3D landmark coordinates to `< 1.0 px` RMS reprojection.
//! 6. Ground-plane fitting (exact 3-point cross product or PCA for >3 points), orthonormal basis
//!    computation (`right`, `up`, `forward`), similarity-invariant world alignment, and emission
//!    of `editor-core::scene3d` `Camera3D` keyframes + 3D Null / 3D Text / Shadow Catcher transforms.

use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use glam::{DMat3, DQuat, DVec3, EulerRot};
use serde::{Deserialize, Serialize};

use crate::ram_cache::MemoryBudget;
use crate::tracker::{GrayFrame, GrayPyramid};
use editor_media::decode::SoftwareDecoder;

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

/// Configuration for [`solve_camera_track_frames`] and [`solve_camera_track_video`].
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
    // Two full f32 pyramids (base + ~1/3 geometric series) + one scratch detection buffer.
    let two_pyramids = px.saturating_mul(4).saturating_mul(8) / 3;
    let detect_buf = px.saturating_mul(4);
    // Tracklet observation storage (capped at 4x max_features cumulative tracklets).
    let tracks_bytes = (max_features as u64)
        .saturating_mul(4)
        .saturating_mul(frame_count as u64)
        .saturating_mul(32);
    // Schur complement symmetric matrix S of dimension (6 * frame_count + 1).
    let n_cam = (frame_count as u64).saturating_mul(6).saturating_add(1);
    let schur_bytes = n_cam.saturating_mul(n_cam).saturating_mul(8);
    two_pyramids
        .saturating_add(detect_buf)
        .saturating_add(tracks_bytes)
        .saturating_add(schur_bytes)
}

fn check_cancelled(cancel: Option<&AtomicBool>) -> Result<(), CameraSolveError> {
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        Err(CameraSolveError::Cancelled)
    } else {
        Ok(())
    }
}

// ============================================================================
// Pure-Rust Linear Algebra Helpers (Jacobi Eigen, 3x3 SVD, Cholesky, Rodrigues)
// ============================================================================

/// Exact cyclic Jacobi eigendecomposition for a small symmetric `N x N` matrix.
/// Returns `(eigenvalues, eigenvectors)` sorted in **ascending** eigenvalue order,
/// where column `k` of `eigenvectors` (`v[row][k]`) is the unit eigenvector for `eigenvalues[k]`.
fn jacobi_symmetric_eigen<const N: usize>(mut a: [[f64; N]; N]) -> ([f64; N], [[f64; N]; N]) {
    let mut v = [[0.0f64; N]; N];
    for (i, row) in v.iter_mut().enumerate() {
        row[i] = 1.0;
    }
    for _sweep in 0..64 {
        let mut max_off = 0.0f64;
        for p in 0..N {
            for q in (p + 1)..N {
                let apq = a[p][q];
                let abs_apq = apq.abs();
                if abs_apq > max_off {
                    max_off = abs_apq;
                }
                if abs_apq <= 1e-15 {
                    continue;
                }
                let app = a[p][p];
                let aqq = a[q][q];
                let tau = (aqq - app) / (2.0 * apq);
                let t = if tau >= 0.0 {
                    1.0 / (tau + (1.0 + tau * tau).sqrt())
                } else {
                    -1.0 / (-tau + (1.0 + tau * tau).sqrt())
                };
                let c = 1.0 / (1.0 + t * t).sqrt();
                let s = t * c;

                a[p][p] = app - t * apq;
                a[q][q] = aqq + t * apq;
                a[p][q] = 0.0;
                a[q][p] = 0.0;

                for r in 0..N {
                    if r != p && r != q {
                        let arp = a[r][p];
                        let arq = a[r][q];
                        let nrp = c * arp - s * arq;
                        let nrq = s * arp + c * arq;
                        a[r][p] = nrp;
                        a[p][r] = nrp;
                        a[r][q] = nrq;
                        a[q][r] = nrq;
                    }
                    let vrp = v[r][p];
                    let vrq = v[r][q];
                    v[r][p] = c * vrp - s * vrq;
                    v[r][q] = s * vrp + c * vrq;
                }
            }
        }
        if max_off < 1e-14 {
            break;
        }
    }

    let mut evals = [0.0f64; N];
    let mut order = [0usize; N];
    for i in 0..N {
        evals[i] = a[i][i];
        order[i] = i;
    }
    order.sort_by(|&i, &j| evals[i].total_cmp(&evals[j]));

    let mut sorted_evals = [0.0f64; N];
    let mut sorted_v = [[0.0f64; N]; N];
    for (new_col, &old_col) in order.iter().enumerate() {
        sorted_evals[new_col] = evals[old_col];
        for r in 0..N {
            sorted_v[r][new_col] = v[r][old_col];
        }
    }
    (sorted_evals, sorted_v)
}

/// Computes the 3x3 Singular Value Decomposition `M = U * diag(S) * V^T` with `S.x >= S.y >= S.z >= 0`
/// and `det(U) = +1`, `det(V) = +1` (allowing `S.z` to remain non-negative while returning `sign_det = det(M).signum()`).
fn svd_3x3(m: DMat3) -> (DMat3, DVec3, DMat3) {
    let mtm = m.transpose() * m;
    let a = [
        [mtm.x_axis.x, mtm.y_axis.x, mtm.z_axis.x],
        [mtm.x_axis.y, mtm.y_axis.y, mtm.z_axis.y],
        [mtm.x_axis.z, mtm.y_axis.z, mtm.z_axis.z],
    ];
    let (evals_asc, v_asc) = jacobi_symmetric_eigen::<3>(a);
    // Reverse to descending singular values: 2 -> 0, 1 -> 1, 0 -> 2.
    let v0 = DVec3::new(v_asc[0][2], v_asc[1][2], v_asc[2][2]).normalize_or(DVec3::X);
    let v1 = DVec3::new(v_asc[0][1], v_asc[1][1], v_asc[2][1]).normalize_or(DVec3::Y);
    let mut v2 = v0.cross(v1);
    if v2.length_squared() < 1e-12 {
        v2 = DVec3::new(v_asc[0][0], v_asc[1][0], v_asc[2][0]).normalize_or(DVec3::Z);
    } else {
        v2 = v2.normalize();
    }
    let v = DMat3::from_cols(v0, v1, v2);

    let s0 = evals_asc[2].max(0.0).sqrt();
    let s1 = evals_asc[1].max(0.0).sqrt();
    let s2 = evals_asc[0].max(0.0).sqrt();

    let mv0 = m * v0;
    let u0 = if s0 > 1e-12 && mv0.length_squared() > 1e-24 {
        mv0.normalize()
    } else {
        DVec3::X
    };
    let mv1 = m * v1;
    let mv1_orth = mv1 - u0 * mv1.dot(u0);
    let u1 = if s1 > 1e-12 && mv1_orth.length_squared() > 1e-24 {
        mv1_orth.normalize()
    } else {
        let helper = if u0.x.abs() < 0.9 { DVec3::X } else { DVec3::Y };
        u0.cross(helper).normalize()
    };
    let mut u2 = u0.cross(u1).normalize();
    let mv2 = m * v2;
    let mut s2_signed = s2;
    if mv2.dot(u2) < 0.0 {
        u2 = -u2;
        if s2 > 1e-12 {
            s2_signed = s2;
        }
    }
    let u = DMat3::from_cols(u0, u1, u2);
    (u, DVec3::new(s0, s1, s2_signed), v)
}

/// Exact Rodrigues exponential map `exp([w]_x) in SO(3)`.
fn rodrigues_exp(w: DVec3) -> DMat3 {
    let theta2 = w.length_squared();
    let (a, b) = if theta2 < 1e-12 {
        (1.0 - theta2 / 6.0, 0.5 - theta2 / 24.0)
    } else {
        let theta = theta2.sqrt();
        (theta.sin() / theta, (1.0 - theta.cos()) / theta2)
    };
    // Skew matrix K = [w]_x
    let k = DMat3::from_cols(
        DVec3::new(0.0, w.z, -w.y),
        DVec3::new(-w.z, 0.0, w.x),
        DVec3::new(w.y, -w.x, 0.0),
    );
    DMat3::IDENTITY + k * a + (k * k) * b
}

/// Converts a world-to-camera rotation matrix `R_w2c` to `Camera3D::orientation` Euler ZYX degrees
/// (`R_c2w = R_w2c^T = R_z * R_y * R_x`).
pub fn rotation_w2c_to_camera_orientation_deg(r_w2c: DMat3) -> [f64; 3] {
    let r_c2w = r_w2c.transpose();
    let q = DQuat::from_mat3(&r_c2w).normalize();
    let (rz, ry, rx) = q.to_euler(EulerRot::ZYX);
    [rx.to_degrees(), ry.to_degrees(), rz.to_degrees()]
}

/// Builds `R_w2c` from `Camera3D::orientation` Euler ZYX degrees `[rx, ry, rz]`.
pub fn camera_orientation_deg_to_rotation_w2c(orientation_deg: [f64; 3]) -> DMat3 {
    let q = DQuat::from_euler(
        EulerRot::ZYX,
        orientation_deg[2].to_radians(),
        orientation_deg[1].to_radians(),
        orientation_deg[0].to_radians(),
    );
    DMat3::from_quat(q).transpose()
}

fn unwrap_euler_deg(prev: [f64; 3], cur: [f64; 3]) -> [f64; 3] {
    let mut out = cur;
    for i in 0..3 {
        let mut d = out[i] - prev[i];
        while d > 180.0 {
            out[i] -= 360.0;
            d -= 360.0;
        }
        while d < -180.0 {
            out[i] += 360.0;
            d += 360.0;
        }
    }
    out
}

fn mat3_to_row_major(m: DMat3) -> [f64; 9] {
    [
        m.x_axis.x, m.y_axis.x, m.z_axis.x, m.x_axis.y, m.y_axis.y, m.z_axis.y, m.x_axis.z,
        m.y_axis.z, m.z_axis.z,
    ]
}

fn row_major_to_mat3(a: [f64; 9]) -> DMat3 {
    DMat3::from_cols(
        DVec3::new(a[0], a[3], a[6]),
        DVec3::new(a[1], a[4], a[7]),
        DVec3::new(a[2], a[5], a[8]),
    )
}

/// Analytical inverse of a symmetric 3x3 matrix stored as `[a00, a01, a02, a11, a12, a22]`.
#[inline]
fn inv_sym_3x3(m: [f64; 6]) -> Option<[f64; 6]> {
    let [a, b, c, d, e, f] = m;
    let c00 = d * f - e * e;
    let c01 = -(b * f - c * e);
    let c02 = b * e - c * d;
    let c11 = a * f - c * c;
    let c12 = -(a * e - b * c);
    let c22 = a * d - b * b;
    let det = a * c00 + b * c01 + c * c02;
    if !det.is_finite() || det.abs() < 1e-18 {
        return None;
    }
    let inv = 1.0 / det;
    Some([
        c00 * inv,
        c01 * inv,
        c02 * inv,
        c11 * inv,
        c12 * inv,
        c22 * inv,
    ])
}

/// Solves a symmetric positive-definite linear system `A x = b` (`n x n` row-major, reading lower
/// triangle of `a`) via in-place Cholesky `L L^T`.
fn cholesky_solve(a: &mut [f64], b: &[f64], n: usize) -> Option<Vec<f64>> {
    if n == 0 {
        return Some(Vec::new());
    }
    for i in 0..n {
        let row_i = i * n;
        for j in 0..=i {
            let row_j = j * n;
            let mut sum = a[row_i + j];
            let li = &a[row_i..row_i + j];
            let lj = &a[row_j..row_j + j];
            for k in 0..j {
                sum -= li[k] * lj[k];
            }
            if i == j {
                if !sum.is_finite() || sum <= 1e-15 {
                    return None;
                }
                a[row_i + j] = sum.sqrt();
            } else {
                a[row_i + j] = sum / a[row_j + j];
            }
        }
    }
    // Forward substitution: L y = b
    let mut x = vec![0.0f64; n];
    for i in 0..n {
        let row_i = i * n;
        let mut sum = b[i];
        for k in 0..i {
            sum -= a[row_i + k] * x[k];
        }
        x[i] = sum / a[row_i + i];
        if !x[i].is_finite() {
            return None;
        }
    }
    // Back substitution: L^T x = y
    for i in (0..n).rev() {
        let mut sum = x[i];
        for k in (i + 1)..n {
            sum -= a[k * n + i] * x[k];
        }
        x[i] = sum / a[i * n + i];
        if !x[i].is_finite() {
            return None;
        }
    }
    Some(x)
}

/// Deterministic XorShift64 PRNG for reproducible RANSAC sampling.
struct Rng64(u64);

impl Rng64 {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    #[inline]
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn sample_unique<const K: usize>(&mut self, n: usize) -> Option<[usize; K]> {
        if n < K {
            return None;
        }
        let mut out = [0usize; K];
        let mut filled = 0usize;
        while filled < K {
            let cand = (self.next_u64() as usize) % n;
            if !out[..filled].contains(&cand) {
                out[filled] = cand;
                filled += 1;
            }
        }
        Some(out)
    }
}

// ============================================================================
// Stage 1 & 2: Shi-Tomasi Feature Detection + Fast Forward-Backward KLT
// ============================================================================

/// Detects well-distributed Shi-Tomasi corners with spatial grid bucketing and sub-pixel
/// peak refinement, skipping regions already occupied by `existing`.
fn detect_shi_tomasi_bucketed(
    pyr: &GrayPyramid,
    existing: &[[f64; 2]],
    max_new: usize,
    grid_cols: usize,
    grid_rows: usize,
    border: i32,
) -> Vec<[f64; 2]> {
    if max_new == 0 || pyr.levels.is_empty() {
        return Vec::new();
    }
    let base = &pyr.levels[0];
    // For 1080p+ frames, run dense corner response on pyramid level 1 (960x540) for 4x speed,
    // then refine each selected corner to sub-pixel precision on level 0.
    let use_level1 = base.width >= 1280 && pyr.levels.len() >= 2;
    let img = if use_level1 { &pyr.levels[1] } else { base };
    let scale = if use_level1 { 2.0 } else { 1.0 };

    let w = img.width as usize;
    let h = img.height as usize;
    let b = ((border as f64 / scale).ceil() as usize).max(4);
    if w <= 2 * b + 4 || h <= 2 * b + 4 {
        return Vec::new();
    }

    // Compute pixel gradients (gx^2, gx*gy, gy^2) and 3x3 box-sum structure tensor.
    let n = w * h;
    let mut gxx = vec![0.0f32; n];
    let mut gxy = vec![0.0f32; n];
    let mut gyy = vec![0.0f32; n];
    for y in 1..(h - 1) {
        let row = y * w;
        let up = (y - 1) * w;
        let dn = (y + 1) * w;
        for x in 1..(w - 1) {
            let idx = row + x;
            let gx = 0.5 * (img.data[idx + 1] - img.data[idx - 1]);
            let gy = 0.5 * (img.data[dn + x] - img.data[up + x]);
            gxx[idx] = gx * gx;
            gxy[idx] = gx * gy;
            gyy[idx] = gy * gy;
        }
    }

    let mut resp = vec![0.0f32; n];
    let mut max_resp = 0.0f32;
    for y in b..(h - b) {
        let r0 = (y - 1) * w;
        let r1 = y * w;
        let r2 = (y + 1) * w;
        for x in b..(w - b) {
            let mut sxx = 0.0f32;
            let mut sxy = 0.0f32;
            let mut syy = 0.0f32;
            for dx in [x - 1, x, x + 1] {
                sxx += gxx[r0 + dx] + gxx[r1 + dx] + gxx[r2 + dx];
                sxy += gxy[r0 + dx] + gxy[r1 + dx] + gxy[r2 + dx];
                syy += gyy[r0 + dx] + gyy[r1 + dx] + gyy[r2 + dx];
            }
            let diff = sxx - syy;
            let disc = (diff * diff + 4.0 * sxy * sxy).sqrt();
            let lam_min = 0.5 * (sxx + syy - disc);
            if lam_min > 0.0 {
                resp[r1 + x] = lam_min;
                if lam_min > max_resp {
                    max_resp = lam_min;
                }
            }
        }
    }

    if max_resp < 1e-6 {
        return Vec::new();
    }
    let thresh = (max_resp * 0.008).max(1e-5);

    let cols = grid_cols.clamp(2, 32);
    let rows = grid_rows.clamp(2, 24);
    let num_cells = cols * rows;
    let mut cell_existing = vec![0usize; num_cells];
    for pt in existing {
        let cx = ((pt[0] / f64::from(base.width)) * cols as f64)
            .floor()
            .clamp(0.0, (cols - 1) as f64) as usize;
        let cy = ((pt[1] / f64::from(base.height)) * rows as f64)
            .floor()
            .clamp(0.0, (rows - 1) as f64) as usize;
        cell_existing[cy * cols + cx] += 1;
    }

    let mut buckets: Vec<Vec<(f32, f64, f64)>> = vec![Vec::new(); num_cells];
    for y in (b + 1)..(h - b - 1) {
        let row = y * w;
        for x in (b + 1)..(w - b - 1) {
            let v = resp[row + x];
            if v < thresh {
                continue;
            }
            // 3x3 non-maximum suppression
            let mut is_max = true;
            'nms: for dy in -1i32..=1 {
                let nr = ((y as i32 + dy) as usize) * w;
                for dx in -1i32..=1 {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    if resp[nr + (x as i32 + dx) as usize] > v {
                        is_max = false;
                        break 'nms;
                    }
                }
            }
            if !is_max {
                continue;
            }
            // Sub-pixel quadratic refinement on response peak
            let vx_m = f64::from(resp[row + x - 1]);
            let vx_0 = f64::from(v);
            let vx_p = f64::from(resp[row + x + 1]);
            let vy_m = f64::from(resp[(y - 1) * w + x]);
            let vy_p = f64::from(resp[(y + 1) * w + x]);
            let denom_x = vx_m - 2.0 * vx_0 + vx_p;
            let denom_y = vy_m - 2.0 * vx_0 + vy_p;
            let ox = if denom_x.abs() > 1e-10 {
                (0.5 * (vx_m - vx_p) / denom_x).clamp(-0.5, 0.5)
            } else {
                0.0
            };
            let oy = if denom_y.abs() > 1e-10 {
                (0.5 * (vy_m - vy_p) / denom_y).clamp(-0.5, 0.5)
            } else {
                0.0
            };
            let fx = (x as f64 + ox) * scale;
            let fy = (y as f64 + oy) * scale;
            let cx = ((fx / f64::from(base.width)) * cols as f64)
                .floor()
                .clamp(0.0, (cols - 1) as f64) as usize;
            let cy = ((fy / f64::from(base.height)) * rows as f64)
                .floor()
                .clamp(0.0, (rows - 1) as f64) as usize;
            buckets[cy * cols + cx].push((v, fx, fy));
        }
    }

    for bucket in &mut buckets {
        bucket.sort_by(|a, b| b.0.total_cmp(&a.0));
    }

    let min_dist = (f64::from(base.width.min(base.height)) / 48.0).clamp(8.0, 26.0);
    let min_dist2 = min_dist * min_dist;
    let target_per_cell = ((existing.len() + max_new) / num_cells).clamp(1, 5) + 1;

    let mut accepted: Vec<[f64; 2]> = Vec::with_capacity(max_new);
    // Round-robin across spatial cells so coverage is uniform across the entire frame.
    let mut cell_cursor = vec![0usize; num_cells];
    loop {
        let mut added_round = false;
        for cell_idx in 0..num_cells {
            if accepted.len() >= max_new {
                break;
            }
            if cell_existing[cell_idx] >= target_per_cell {
                continue;
            }
            let bucket = &buckets[cell_idx];
            let cursor = &mut cell_cursor[cell_idx];
            while *cursor < bucket.len() {
                let (_, fx, fy) = bucket[*cursor];
                *cursor += 1;
                let too_close = existing
                    .iter()
                    .chain(accepted.iter())
                    .any(|p| (p[0] - fx).powi(2) + (p[1] - fy).powi(2) < min_dist2);
                if !too_close {
                    accepted.push([fx, fy]);
                    cell_existing[cell_idx] += 1;
                    added_round = true;
                    break;
                }
            }
        }
        if !added_round || accepted.len() >= max_new {
            break;
        }
    }

    accepted
}

#[inline]
fn sample_bilinear_fast(img: &GrayFrame, x: f64, y: f64) -> Option<f64> {
    let w = img.width as i64;
    let h = img.height as i64;
    if x < 0.0 || y < 0.0 || x > (w - 1) as f64 || y > (h - 1) as f64 {
        return None;
    }
    let x0 = x as usize;
    let y0 = y as usize;
    let x1 = (x0 + 1).min(img.width as usize - 1);
    let y1 = (y0 + 1).min(img.height as usize - 1);
    let fx = x - x0 as f64;
    let fy = y - y0 as f64;
    let stride = img.width as usize;
    let r0 = y0 * stride;
    let r1 = y1 * stride;
    let v00 = f64::from(img.data[r0 + x0]);
    let v10 = f64::from(img.data[r0 + x1]);
    let v01 = f64::from(img.data[r1 + x0]);
    let v11 = f64::from(img.data[r1 + x1]);
    let top = v00 + (v10 - v00) * fx;
    let bot = v01 + (v11 - v01) * fx;
    Some(top + (bot - top) * fy)
}

#[inline]
fn sample_grad_fast(img: &GrayFrame, x: f64, y: f64) -> Option<(f64, f64, f64)> {
    let v = sample_bilinear_fast(img, x, y)?;
    let xm = sample_bilinear_fast(img, x - 1.0, y)?;
    let xp = sample_bilinear_fast(img, x + 1.0, y)?;
    let ym = sample_bilinear_fast(img, x, y - 1.0)?;
    let yp = sample_bilinear_fast(img, x, y + 1.0)?;
    Some((v, 0.5 * (xp - xm), 0.5 * (yp - ym)))
}

/// Reusable scratch buffers for zero-allocation pyramidal KLT tracking.
struct KltScratch {
    /// `(ox, oy, template_val, weighted_gx, weighted_gy)`
    samples: Vec<(f64, f64, f64, f64, f64)>,
}

impl KltScratch {
    fn new() -> Self {
        Self {
            samples: Vec::with_capacity(169),
        }
    }
}

/// Fast inverse-compositional pyramidal KLT tracker (no per-point heap allocations).
fn klt_track_point_fast(
    prev: &GrayPyramid,
    cur: &GrayPyramid,
    pos: [f64; 2],
    init_guess: [f64; 2],
    radius: i32,
    scratch: &mut KltScratch,
) -> Option<[f64; 2]> {
    let levels = prev.num_levels().min(cur.num_levels());
    if levels == 0 {
        return None;
    }
    let mut dx = init_guess[0] - pos[0];
    let mut dy = init_guess[1] - pos[1];
    let r_base = radius.clamp(3, 8);

    for lvl in (0..levels).rev() {
        let scale = (1u32 << lvl) as f64;
        let inv_scale = 1.0 / scale;
        let p_img = &prev.levels[lvl];
        let c_img = &cur.levels[lvl];
        if p_img.width < 24 || p_img.height < 24 {
            continue;
        }
        let px = pos[0] * inv_scale;
        let py = pos[1] * inv_scale;
        let mut ldx = dx * inv_scale;
        let mut ldy = dy * inv_scale;
        let r = match lvl {
            0 => r_base,
            1 => r_base.min(4),
            2 => r_base.min(3),
            _ => r_base.min(2),
        };

        scratch.samples.clear();
        let mut gxx = 0.0;
        let mut gxy = 0.0;
        let mut gyy = 0.0;
        let inv_two_sigma2 = 1.0 / (2.0 * (f64::from(r) * 0.55).max(1.0).powi(2));
        for oy in -r..=r {
            let oyd = oy as f64;
            let sy = py + oyd;
            for ox in -r..=r {
                let oxd = ox as f64;
                if let Some((v, gx, gy)) = sample_grad_fast(p_img, px + oxd, sy) {
                    // Radial Gaussian weight suppresses perspective shear and nearby silhouette edges.
                    let w = (-(oxd * oxd + oyd * oyd) * inv_two_sigma2).exp();
                    let wgx = w * gx;
                    let wgy = w * gy;
                    scratch.samples.push((oxd, oyd, v, wgx, wgy));
                    gxx += wgx * gx;
                    gxy += wgx * gy;
                    gyy += wgy * gy;
                }
            }
        }
        if scratch.samples.len() < 9 {
            if lvl == 0 {
                return None;
            }
            continue;
        }
        let trace = gxx + gyy;
        if trace < 1e-6 {
            if lvl == 0 {
                return None;
            }
            continue;
        }
        let damp = 1e-4 * trace;
        let h00 = gxx + damp;
        let h11 = gyy + damp;
        let det = h00 * h11 - gxy * gxy;
        if det.abs() < 1e-12 {
            if lvl == 0 {
                return None;
            }
            continue;
        }
        let inv_det = 1.0 / det;

        let max_iters = if lvl == 0 { 12 } else { 8 };
        for _ in 0..max_iters {
            let mut bx = 0.0;
            let mut by = 0.0;
            let mut valid = 0usize;
            for &(ox, oy, tv, gx, gy) in &scratch.samples {
                if let Some(cv) = sample_bilinear_fast(c_img, px + ldx + ox, py + ldy + oy) {
                    let err = tv - cv;
                    bx += gx * err;
                    by += gy * err;
                    valid += 1;
                }
            }
            if valid < 9 {
                if lvl == 0 {
                    return None;
                }
                break;
            }
            let step_x = ((h11 * bx - gxy * by) * inv_det).clamp(-3.0, 3.0);
            let step_y = ((-gxy * bx + h00 * by) * inv_det).clamp(-3.0, 3.0);
            if !step_x.is_finite() || !step_y.is_finite() {
                return None;
            }
            ldx += step_x;
            ldy += step_y;
            if step_x * step_x + step_y * step_y < 1e-6 {
                break;
            }
        }
        dx = ldx * scale;
        dy = ldy * scale;
    }

    let out = [pos[0] + dx, pos[1] + dy];
    if out[0].is_finite() && out[1].is_finite() {
        Some(out)
    } else {
        None
    }
}

/// Zero-allocation patch ZNCC mapped to `[0.0, 1.0]`.
fn patch_zncc_fast(
    a: &GrayFrame,
    pos_a: [f64; 2],
    b: &GrayFrame,
    pos_b: [f64; 2],
    radius: i32,
) -> f64 {
    let r = radius.clamp(3, 6);
    let mut sum_a = 0.0;
    let mut sum_b = 0.0;
    let mut sum_aa = 0.0;
    let mut sum_bb = 0.0;
    let mut sum_ab = 0.0;
    let mut n = 0usize;
    for oy in -r..=r {
        let oyd = oy as f64;
        for ox in -r..=r {
            let oxd = ox as f64;
            if let (Some(va), Some(vb)) = (
                sample_bilinear_fast(a, pos_a[0] + oxd, pos_a[1] + oyd),
                sample_bilinear_fast(b, pos_b[0] + oxd, pos_b[1] + oyd),
            ) {
                sum_a += va;
                sum_b += vb;
                sum_aa += va * va;
                sum_bb += vb * vb;
                sum_ab += va * vb;
                n += 1;
            }
        }
    }
    if n < 9 {
        return 0.0;
    }
    let nf = n as f64;
    let var_a = (sum_aa - (sum_a * sum_a) / nf).max(0.0);
    let var_b = (sum_bb - (sum_b * sum_b) / nf).max(0.0);
    let denom = (var_a * var_b).sqrt();
    if !denom.is_finite() || denom < 1e-9 {
        return 0.0;
    }
    let cov = sum_ab - (sum_a * sum_b) / nf;
    ((cov / denom).clamp(-1.0, 1.0) * 0.5 + 0.5).clamp(0.0, 1.0)
}

#[derive(Clone, Debug)]
struct Tracklet {
    id: u32,
    /// Ordered `(frame_idx, [u, v])` observations.
    obs: Vec<(usize, [f64; 2])>,
    last_vel: [f64; 2],
    active: bool,
}

fn extract_tracklets_from_source(
    frame_count: usize,
    width: u32,
    height: u32,
    mut load_frame: impl FnMut(usize) -> Result<GrayFrame, CameraSolveError>,
    config: &CameraSolveConfig,
    cancel: Option<&AtomicBool>,
    on_progress: &mut impl FnMut(CameraSolveProgress),
) -> Result<Vec<Tracklet>, CameraSolveError> {
    if frame_count < 2 {
        return Err(CameraSolveError::InvalidInput(
            "camera solve requires at least 2 frames".into(),
        ));
    }
    let border = (config.klt_radius + 4).max(8);
    let mut tracklets: Vec<Tracklet> = Vec::with_capacity(config.max_features * 3);
    let mut active_indices: Vec<usize> = Vec::with_capacity(config.max_features);
    let mut next_id = 1u32;

    let first = load_frame(0)?;
    if first.width != width || first.height != height {
        return Err(CameraSolveError::InvalidInput(
            "all frames must share the same dimensions".into(),
        ));
    }
    let mut prev_pyr = GrayPyramid::build(first, config.pyramid_levels);
    let mut cur_pyr = prev_pyr.clone();
    let mut scratch = KltScratch::new();

    // Seed initial corners on frame 0.
    let init_pts = detect_shi_tomasi_bucketed(
        &prev_pyr,
        &[],
        config.max_features,
        config.grid_cols,
        config.grid_rows,
        border,
    );
    for pt in init_pts {
        let idx = tracklets.len();
        tracklets.push(Tracklet {
            id: next_id,
            obs: vec![(0, pt)],
            last_vel: [0.0, 0.0],
            active: true,
        });
        next_id += 1;
        active_indices.push(idx);
    }

    on_progress(CameraSolveProgress {
        progress: 0.05,
        stage: "extractingFeatures".into(),
        track_count: active_indices.len(),
        solved_frames: 0,
        total_frames: frame_count,
        rms_error_px: 0.0,
    });

    let max_x = f64::from(width) - f64::from(border);
    let max_y = f64::from(height) - f64::from(border);
    let min_x = f64::from(border);
    let min_y = f64::from(border);

    let mut next_active = Vec::with_capacity(config.max_features);
    let mut active_positions = Vec::with_capacity(config.max_features);

    for frame_idx in 1..frame_count {
        check_cancelled(cancel)?;
        let frame = load_frame(frame_idx)?;
        if frame.width != width || frame.height != height {
            return Err(CameraSolveError::InvalidInput(format!(
                "frame {frame_idx} dimensions {}x{} do not match {}x{}",
                frame.width, frame.height, width, height
            )));
        }
        cur_pyr.rebuild_from(&frame, config.pyramid_levels);

        next_active.clear();
        active_positions.clear();

        for &t_idx in &active_indices {
            let tr = &mut tracklets[t_idx];
            let Some(&(_, prev_pos)) = tr.obs.last() else {
                tr.active = false;
                continue;
            };
            let guess = [prev_pos[0] + tr.last_vel[0], prev_pos[1] + tr.last_vel[1]];
            let Some(fwd_pos) = klt_track_point_fast(
                &prev_pyr,
                &cur_pyr,
                prev_pos,
                guess,
                config.klt_radius,
                &mut scratch,
            ) else {
                tr.active = false;
                continue;
            };
            if fwd_pos[0] < min_x || fwd_pos[0] > max_x || fwd_pos[1] < min_y || fwd_pos[1] > max_y
            {
                tr.active = false;
                continue;
            }
            // Forward-backward verification
            let Some(back_pos) = klt_track_point_fast(
                &cur_pyr,
                &prev_pyr,
                fwd_pos,
                prev_pos,
                config.klt_radius,
                &mut scratch,
            ) else {
                tr.active = false;
                continue;
            };
            let fb_err = (back_pos[0] - prev_pos[0]).hypot(back_pos[1] - prev_pos[1]);
            if fb_err > config.forward_backward_threshold_px {
                tr.active = false;
                continue;
            }
            let zncc = patch_zncc_fast(
                &prev_pyr.levels[0],
                prev_pos,
                &cur_pyr.levels[0],
                fwd_pos,
                config.klt_radius,
            );
            if zncc < config.min_zncc {
                tr.active = false;
                continue;
            }

            tr.last_vel = [fwd_pos[0] - prev_pos[0], fwd_pos[1] - prev_pos[1]];
            tr.obs.push((frame_idx, fwd_pos));
            next_active.push(t_idx);
            active_positions.push(fwd_pos);
        }

        std::mem::swap(&mut active_indices, &mut next_active);

        // Automatic spatial re-seeding to maintain dense long tracklets
        let need_reseed = (frame_idx % config.reseed_interval.max(1) == 0
            && active_indices.len() < (config.max_features * 4) / 5)
            || active_indices.len() < config.max_features / 2;
        if need_reseed && frame_idx + 2 < frame_count {
            let deficit = config.max_features.saturating_sub(active_indices.len());
            if deficit > 0 {
                let new_pts = detect_shi_tomasi_bucketed(
                    &cur_pyr,
                    &active_positions,
                    deficit,
                    config.grid_cols,
                    config.grid_rows,
                    border,
                );
                for pt in new_pts {
                    let idx = tracklets.len();
                    tracklets.push(Tracklet {
                        id: next_id,
                        obs: vec![(frame_idx, pt)],
                        last_vel: [0.0, 0.0],
                        active: true,
                    });
                    next_id += 1;
                    active_indices.push(idx);
                }
            }
        }

        std::mem::swap(&mut prev_pyr, &mut cur_pyr);

        if frame_idx % 4 == 0 || frame_idx + 1 == frame_count {
            let frac = (frame_idx + 1) as f64 / frame_count as f64;
            on_progress(CameraSolveProgress {
                progress: 0.05 + 0.30 * frac,
                stage: "extractingFeatures".into(),
                track_count: active_indices.len(),
                solved_frames: 0,
                total_frames: frame_count,
                rms_error_px: 0.0,
            });
        }
    }

    // Retain tracklets observed on at least 2 frames.
    tracklets.retain(|t| t.obs.len() >= 2);
    Ok(tracklets)
}

// ============================================================================
// Stage 3: Two-View Essential Matrix RANSAC + Cheirality + DLT Triangulation
// ============================================================================

#[derive(Clone, Copy, Debug)]
struct CamPose {
    r: DMat3,
    t: DVec3,
    solved: bool,
}

impl CamPose {
    fn identity() -> Self {
        Self {
            r: DMat3::IDENTITY,
            t: DVec3::ZERO,
            solved: true,
        }
    }

    fn unsolved() -> Self {
        Self {
            r: DMat3::IDENTITY,
            t: DVec3::ZERO,
            solved: false,
        }
    }

    #[inline]
    fn center(&self) -> DVec3 {
        -(self.r.transpose() * self.t)
    }

    #[inline]
    fn project(&self, x_world: DVec3, f: f64, cx: f64, cy: f64) -> Option<[f64; 2]> {
        let p = self.r * x_world + self.t;
        if p.z <= 1e-6 || !p.z.is_finite() {
            return None;
        }
        let inv_z = 1.0 / p.z;
        Some([cx + f * p.x * inv_z, cy + f * p.y * inv_z])
    }
}

/// Normalizes 2D points to zero mean and RMS distance `sqrt(2)` (Hartley isotropic normalization).
fn normalize_points_2d(pts: &[[f64; 2]]) -> (Vec<[f64; 2]>, [f64; 3]) {
    let n = pts.len() as f64;
    let mut mx = 0.0;
    let mut my = 0.0;
    for p in pts {
        mx += p[0];
        my += p[1];
    }
    mx /= n;
    my /= n;
    let mut dist_sum = 0.0;
    for p in pts {
        dist_sum += (p[0] - mx).hypot(p[1] - my);
    }
    let mean_dist = (dist_sum / n).max(1e-9);
    let s = std::f64::consts::SQRT_2 / mean_dist;
    let norm = pts
        .iter()
        .map(|p| [(p[0] - mx) * s, (p[1] - my) * s])
        .collect();
    (norm, [s, -s * mx, -s * my])
}

/// Computes an Essential matrix from `>= 8` normalized camera ray correspondences using the
/// Hartley-normalized 8-point algorithm (with optional per-correspondence weights) followed by
/// rank-2 Essential projection `U diag(1, 1, 0) V^T`.
fn essential_from_correspondences_weighted(
    x1: &[[f64; 2]],
    x2: &[[f64; 2]],
    weights: Option<&[f64]>,
) -> Option<DMat3> {
    if x1.len() < 8 || x1.len() != x2.len() {
        return None;
    }
    let (n1, [s1, tx1, ty1]) = normalize_points_2d(x1);
    let (n2, [s2, tx2, ty2]) = normalize_points_2d(x2);

    // Accumulate A^T W A (9x9 symmetric) for x2^T F x1 = 0.
    let mut ata = [[0.0f64; 9]; 9];
    for (idx, (p1, p2)) in n1.iter().zip(n2.iter()).enumerate() {
        let w = weights.map_or(1.0, |ws| ws[idx]);
        let row = [
            p2[0] * p1[0],
            p2[0] * p1[1],
            p2[0],
            p2[1] * p1[0],
            p2[1] * p1[1],
            p2[1],
            p1[0],
            p1[1],
            1.0,
        ];
        for r in 0..9 {
            let rr = w * row[r];
            for c in r..9 {
                ata[r][c] += rr * row[c];
            }
        }
    }
    for r in 0..9 {
        for c in 0..r {
            ata[r][c] = ata[c][r];
        }
    }

    let (_, evecs) = jacobi_symmetric_eigen::<9>(ata);
    // Smallest singular vector is column 0.
    let f_norm = row_major_to_mat3([
        evecs[0][0],
        evecs[1][0],
        evecs[2][0],
        evecs[3][0],
        evecs[4][0],
        evecs[5][0],
        evecs[6][0],
        evecs[7][0],
        evecs[8][0],
    ]);

    let t1 = DMat3::from_cols(
        DVec3::new(s1, 0.0, 0.0),
        DVec3::new(0.0, s1, 0.0),
        DVec3::new(tx1, ty1, 1.0),
    );
    let t2 = DMat3::from_cols(
        DVec3::new(s2, 0.0, 0.0),
        DVec3::new(0.0, s2, 0.0),
        DVec3::new(tx2, ty2, 1.0),
    );
    let e_raw = t2.transpose() * f_norm * t1;
    let (u, s, v) = svd_3x3(e_raw);
    let sigma = 0.5 * (s.x + s.y);
    if !sigma.is_finite() || sigma < 1e-12 {
        return None;
    }
    let diag = DMat3::from_diagonal(DVec3::new(1.0, 1.0, 0.0));
    Some(u * diag * v.transpose())
}

/// Sampson epipolar error squared in pixel^2 for normalized rays `p1, p2` and Essential matrix `e`.
#[inline]
fn sampson_error_px2(e: &DMat3, p1: [f64; 2], p2: [f64; 2], f: f64) -> f64 {
    let v1 = DVec3::new(p1[0], p1[1], 1.0);
    let v2 = DVec3::new(p2[0], p2[1], 1.0);
    let ex1 = *e * v1;
    let etx2 = e.transpose() * v2;
    let num = v2.dot(ex1);
    let den = ex1.x * ex1.x + ex1.y * ex1.y + etx2.x * etx2.x + etx2.y * etx2.y;
    if den < 1e-18 {
        return f64::INFINITY;
    }
    (num * num / den) * f * f
}

/// Multi-view linear DLT triangulation of a single 3D point from `>= 2` `(CamPose, normalized_ray)` pairs,
/// followed by Gauss-Newton reprojection refinement.
fn triangulate_multiview(obs: &[(CamPose, [f64; 2])], f: f64, cx: f64, cy: f64) -> Option<DVec3> {
    if obs.len() < 2 {
        return None;
    }
    let mut ata = [[0.0f64; 4]; 4];
    for &(pose, uv) in obs {
        let nx = (uv[0] - cx) / f;
        let ny = (uv[1] - cy) / f;
        let r = mat3_to_row_major(pose.r);
        let t = pose.t;
        // Row 0: nx * P_row2 - P_row0
        let eq0 = [
            nx * r[6] - r[0],
            nx * r[7] - r[1],
            nx * r[8] - r[2],
            nx * t.z - t.x,
        ];
        // Row 1: ny * P_row2 - P_row1
        let eq1 = [
            ny * r[6] - r[3],
            ny * r[7] - r[4],
            ny * r[8] - r[5],
            ny * t.z - t.y,
        ];
        for eq in [eq0, eq1] {
            let norm = (eq[0] * eq[0] + eq[1] * eq[1] + eq[2] * eq[2] + eq[3] * eq[3]).sqrt();
            let inv = if norm > 1e-12 { 1.0 / norm } else { 1.0 };
            for i in 0..4 {
                let ei = eq[i] * inv;
                for j in i..4 {
                    ata[i][j] += ei * (eq[j] * inv);
                }
            }
        }
    }
    for i in 0..4 {
        for j in 0..i {
            ata[i][j] = ata[j][i];
        }
    }
    let (_, evecs) = jacobi_symmetric_eigen::<4>(ata);
    let w = evecs[3][0];
    if !w.is_finite() || w.abs() < 1e-10 {
        return None;
    }
    let mut x = DVec3::new(evecs[0][0] / w, evecs[1][0] / w, evecs[2][0] / w);
    if !x.is_finite() {
        return None;
    }

    // Refine 3D point with 5 damped Gauss-Newton steps directly in pixel coordinates.
    let mut lambda = 1e-4;
    for _ in 0..6 {
        let mut h = [0.0f64; 6]; // symmetric 3x3: [h00, h01, h02, h11, h12, h22]
        let mut g = DVec3::ZERO;
        let mut cost = 0.0;
        for &(pose, uv) in obs {
            let pc = pose.r * x + pose.t;
            if pc.z <= 1e-6 {
                return None;
            }
            let inv_z = 1.0 / pc.z;
            let inv_z2 = inv_z * inv_z;
            let ru = cx + f * pc.x * inv_z - uv[0];
            let rv = cy + f * pc.y * inv_z - uv[1];
            cost += 0.5 * (ru * ru + rv * rv);

            let rm = mat3_to_row_major(pose.r);
            let ju = DVec3::new(
                f * (rm[0] * inv_z - pc.x * rm[6] * inv_z2),
                f * (rm[1] * inv_z - pc.x * rm[7] * inv_z2),
                f * (rm[2] * inv_z - pc.x * rm[8] * inv_z2),
            );
            let jv = DVec3::new(
                f * (rm[3] * inv_z - pc.y * rm[6] * inv_z2),
                f * (rm[4] * inv_z - pc.y * rm[7] * inv_z2),
                f * (rm[5] * inv_z - pc.y * rm[8] * inv_z2),
            );
            h[0] += ju.x * ju.x + jv.x * jv.x;
            h[1] += ju.x * ju.y + jv.x * jv.y;
            h[2] += ju.x * ju.z + jv.x * jv.z;
            h[3] += ju.y * ju.y + jv.y * jv.y;
            h[4] += ju.y * ju.z + jv.y * jv.z;
            h[5] += ju.z * ju.z + jv.z * jv.z;
            g -= ju * ru + jv * rv;
        }
        h[0] += lambda * h[0].max(1e-3);
        h[3] += lambda * h[3].max(1e-3);
        h[5] += lambda * h[5].max(1e-3);
        let Some(h_inv) = inv_sym_3x3(h) else {
            break;
        };
        let dx = DVec3::new(
            h_inv[0] * g.x + h_inv[1] * g.y + h_inv[2] * g.z,
            h_inv[1] * g.x + h_inv[3] * g.y + h_inv[4] * g.z,
            h_inv[2] * g.x + h_inv[4] * g.y + h_inv[5] * g.z,
        );
        if !dx.is_finite() {
            break;
        }
        let cand = x + dx;
        let mut cand_cost = 0.0;
        let mut all_front = true;
        for &(pose, uv) in obs {
            let pc = pose.r * cand + pose.t;
            if pc.z <= 1e-6 {
                all_front = false;
                break;
            }
            let ru = cx + f * pc.x / pc.z - uv[0];
            let rv = cy + f * pc.y / pc.z - uv[1];
            cand_cost += 0.5 * (ru * ru + rv * rv);
        }
        if all_front && cand_cost < cost {
            x = cand;
            lambda = (lambda * 0.3).max(1e-7);
            if dx.length_squared() < 1e-12 {
                break;
            }
        } else {
            lambda = (lambda * 5.0).min(1e6);
        }
    }
    Some(x)
}

/// Computes the maximum viewing angle (radians) between any two cameras observing `point`.
fn max_triangulation_angle_rad(point: DVec3, poses: &[CamPose]) -> f64 {
    let mut min_cos = 1.0f64;
    for i in 0..poses.len() {
        let r1 = (point - poses[i].center()).normalize_or_zero();
        if r1.length_squared() < 0.5 {
            continue;
        }
        for pose_j in &poses[(i + 1)..] {
            let r2 = (point - pose_j.center()).normalize_or_zero();
            if r2.length_squared() < 0.5 {
                continue;
            }
            let c = r1.dot(r2).clamp(-1.0, 1.0);
            if c < min_cos {
                min_cos = c;
            }
        }
    }
    min_cos.acos()
}

/// Decomposes Essential matrix `e` into the 4 candidate relative poses `(R, t)` with `det(R) = +1`,
/// selecting the one with maximum positive-depth cheirality inliers.
fn decompose_essential_cheirality(
    e: DMat3,
    corrs: &[(usize, [f64; 2], [f64; 2])],
    f: f64,
    cx: f64,
    cy: f64,
) -> Option<(CamPose, Vec<(usize, DVec3)>)> {
    let (mut u, _, mut v) = svd_3x3(e);
    if u.determinant() < 0.0 {
        u = DMat3::from_cols(u.x_axis, u.y_axis, -u.z_axis);
    }
    if v.determinant() < 0.0 {
        v = DMat3::from_cols(v.x_axis, v.y_axis, -v.z_axis);
    }
    let w = DMat3::from_cols(
        DVec3::new(0.0, 1.0, 0.0),
        DVec3::new(-1.0, 0.0, 0.0),
        DVec3::new(0.0, 0.0, 1.0),
    );
    let r1 = u * w * v.transpose();
    let r2 = u * w.transpose() * v.transpose();
    let t_dir = u.z_axis.normalize_or(DVec3::X);

    let p0 = CamPose::identity();
    let candidates = [
        CamPose {
            r: r1,
            t: t_dir,
            solved: true,
        },
        CamPose {
            r: r1,
            t: -t_dir,
            solved: true,
        },
        CamPose {
            r: r2,
            t: t_dir,
            solved: true,
        },
        CamPose {
            r: r2,
            t: -t_dir,
            solved: true,
        },
    ];

    let mut best_pose = None;
    let mut best_pts: Vec<(usize, DVec3)> = Vec::new();
    let mut best_score = 0usize;
    let mut best_mean_err = f64::INFINITY;

    for cand in candidates {
        let mut valid_pts = Vec::new();
        let mut err_sum = 0.0;
        for &(tr_idx, uv0, uv1) in corrs {
            let Some(pt) = triangulate_multiview(&[(p0, uv0), (cand, uv1)], f, cx, cy) else {
                continue;
            };
            let z0 = pt.z;
            let p1 = cand.r * pt + cand.t;
            if z0 <= 1e-3 || p1.z <= 1e-3 || z0 > 500.0 || p1.z > 500.0 {
                continue;
            }
            let Some(proj0) = p0.project(pt, f, cx, cy) else {
                continue;
            };
            let Some(proj1) = cand.project(pt, f, cx, cy) else {
                continue;
            };
            let e0 = (proj0[0] - uv0[0]).hypot(proj0[1] - uv0[1]);
            let e1 = (proj1[0] - uv1[0]).hypot(proj1[1] - uv1[1]);
            if e0 < 4.0 && e1 < 4.0 {
                err_sum += 0.5 * (e0 + e1);
                valid_pts.push((tr_idx, pt));
            }
        }
        let mean_err = if valid_pts.is_empty() {
            f64::INFINITY
        } else {
            err_sum / valid_pts.len() as f64
        };
        if valid_pts.len() > best_score
            || (valid_pts.len() == best_score && mean_err < best_mean_err)
        {
            best_score = valid_pts.len();
            best_mean_err = mean_err;
            best_pose = Some(cand);
            best_pts = valid_pts;
        }
    }

    best_pose.map(|p| (p, best_pts))
}

/// Runs normalized 8-point Essential matrix RANSAC on correspondences between two frames.
fn estimate_two_view_pose(
    corrs: &[(usize, [f64; 2], [f64; 2])],
    f: f64,
    cx: f64,
    cy: f64,
    ransac_iters: usize,
) -> Option<(CamPose, Vec<(usize, DVec3)>)> {
    if corrs.len() < 12 {
        return None;
    }
    let norm1: Vec<[f64; 2]> = corrs
        .iter()
        .map(|&(_, u1, _)| [(u1[0] - cx) / f, (u1[1] - cy) / f])
        .collect();
    let norm2: Vec<[f64; 2]> = corrs
        .iter()
        .map(|&(_, _, u2)| [(u2[0] - cx) / f, (u2[1] - cy) / f])
        .collect();

    let mut rng = Rng64::new(0x5F37_59DF_CAFE_BABEu64 ^ (corrs.len() as u64));
    // Minimal 8-point samples amplify small KLT noise; use a 3.0 px Sampson gate to capture
    // the full consensus set, then polish via IRLS + 2-view Bundle Adjustment.
    let inlier_thresh2 = 3.0 * 3.0;
    let mut best_e: Option<DMat3> = None;
    let mut best_inliers: Vec<usize> = Vec::new();
    let mut best_cost = f64::INFINITY;

    let mut s1 = [[0.0; 2]; 8];
    let mut s2 = [[0.0; 2]; 8];

    for _ in 0..ransac_iters {
        let Some(idx) = rng.sample_unique::<8>(corrs.len()) else {
            break;
        };
        for k in 0..8 {
            s1[k] = norm1[idx[k]];
            s2[k] = norm2[idx[k]];
        }
        let Some(e_cand) = essential_from_correspondences_weighted(&s1, &s2, None) else {
            continue;
        };
        let mut inliers = Vec::new();
        let mut cost = 0.0;
        for i in 0..corrs.len() {
            let err2 = sampson_error_px2(&e_cand, norm1[i], norm2[i], f);
            if err2 < inlier_thresh2 {
                inliers.push(i);
                cost += err2;
            } else {
                cost += inlier_thresh2;
            }
        }
        if inliers.len() > best_inliers.len()
            || (inliers.len() == best_inliers.len() && cost < best_cost)
        {
            best_cost = cost;
            best_inliers = inliers;
            best_e = Some(e_cand);
        }
    }

    let mut e_final = best_e?;
    if best_inliers.len() < 8 {
        return None;
    }

    // Two-pass IRLS refinement on all RANSAC inliers.
    let tight_thresh2 = 2.0 * 2.0;
    for _ in 0..2 {
        let in1: Vec<[f64; 2]> = best_inliers.iter().map(|&i| norm1[i]).collect();
        let in2: Vec<[f64; 2]> = best_inliers.iter().map(|&i| norm2[i]).collect();
        let ws: Vec<f64> = best_inliers
            .iter()
            .map(|&i| {
                let err = sampson_error_px2(&e_final, norm1[i], norm2[i], f).sqrt();
                1.0 / err.max(0.25)
            })
            .collect();
        if let Some(e_ref) = essential_from_correspondences_weighted(&in1, &in2, Some(&ws)) {
            let mut ref_inliers = Vec::new();
            for i in 0..corrs.len() {
                if sampson_error_px2(&e_ref, norm1[i], norm2[i], f) < tight_thresh2 {
                    ref_inliers.push(i);
                }
            }
            if ref_inliers.len() >= best_inliers.len().min(12) {
                e_final = e_ref;
                best_inliers = ref_inliers;
            }
        }
    }

    let inlier_corrs: Vec<(usize, [f64; 2], [f64; 2])> =
        best_inliers.iter().map(|&i| corrs[i]).collect();
    decompose_essential_cheirality(e_final, &inlier_corrs, f, cx, cy)
}

// ============================================================================
// Stage 4: Incremental P3P (Grunert Quartic + Kabsch) RANSAC & LM Pose Refine
// ============================================================================

/// Complex number helper for Durand-Kerner quartic root finding in Grunert's P3P solver.
#[derive(Clone, Copy)]
struct C64(f64, f64);

impl C64 {
    #[inline]
    fn add(self, o: Self) -> Self {
        Self(self.0 + o.0, self.1 + o.1)
    }
    #[inline]
    fn sub(self, o: Self) -> Self {
        Self(self.0 - o.0, self.1 - o.1)
    }
    #[inline]
    fn mul(self, o: Self) -> Self {
        Self(self.0 * o.0 - self.1 * o.1, self.0 * o.1 + self.1 * o.0)
    }
    #[inline]
    fn div(self, o: Self) -> Self {
        let d = o.0 * o.0 + o.1 * o.1;
        if d < 1e-30 {
            Self(0.0, 0.0)
        } else {
            Self(
                (self.0 * o.0 + self.1 * o.1) / d,
                (self.1 * o.0 - self.0 * o.1) / d,
            )
        }
    }
    #[inline]
    fn norm2(self) -> f64 {
        self.0 * self.0 + self.1 * self.1
    }
}

/// Finds all positive real roots of `a4*x^4 + a3*x^3 + a2*x^2 + a1*x + a0 = 0` via Durand-Kerner.
fn solve_quartic_positive_roots(a4: f64, a3: f64, a2: f64, a1: f64, a0: f64) -> [Option<f64>; 4] {
    let mut out = [None; 4];
    if a4.abs() < 1e-15 {
        return out;
    }
    let c3 = a3 / a4;
    let c2 = a2 / a4;
    let c1 = a1 / a4;
    let c0 = a0 / a4;
    let eval = |z: C64| -> C64 {
        let mut p = z.add(C64(c3, 0.0));
        p = p.mul(z).add(C64(c2, 0.0));
        p = p.mul(z).add(C64(c1, 0.0));
        p.mul(z).add(C64(c0, 0.0))
    };

    // Asymmetric circle starting points guarantee separation for Durand-Kerner.
    let radius = 1.0
        + c3.abs()
            .max(c2.abs())
            .max(c1.abs())
            .max(c0.abs())
            .powf(0.25);
    let mut roots = [
        C64(radius * 0.92, radius * 0.38),
        C64(-radius * 0.41, radius * 0.91),
        C64(-radius * 0.89, -radius * 0.45),
        C64(radius * 0.37, -radius * 0.93),
    ];

    for _ in 0..48 {
        let mut max_step2 = 0.0f64;
        for i in 0..4 {
            let zi = roots[i];
            let mut denom = C64(1.0, 0.0);
            for (j, &zj) in roots.iter().enumerate() {
                if i != j {
                    denom = denom.mul(zi.sub(zj));
                }
            }
            let step = eval(zi).div(denom);
            roots[i] = zi.sub(step);
            max_step2 = max_step2.max(step.norm2());
        }
        if max_step2 < 1e-24 {
            break;
        }
    }

    let mut count = 0usize;
    for r in roots {
        if r.0 > 1e-9 && r.1.abs() < 1e-5 * (1.0 + r.0.abs()) && r.0.is_finite() {
            // 2 real Newton polish iterations
            let mut x = r.0;
            for _ in 0..3 {
                let fx = (((x + c3) * x + c2) * x + c1) * x + c0;
                let dfx = ((4.0 * x + 3.0 * c3) * x + 2.0 * c2) * x + c1;
                if dfx.abs() > 1e-14 {
                    x -= fx / dfx;
                }
            }
            if x > 1e-9 && x.is_finite() && count < 4 {
                out[count] = Some(x);
                count += 1;
            }
        }
    }
    out
}

/// Kabsch Procrustes rigid alignment: finds `(R, t)` with `det(R) = +1` minimizing
/// `sum ||R * src[i] + t - dst[i]||^2`.
fn kabsch_3pt(src: [DVec3; 3], dst: [DVec3; 3]) -> Option<CamPose> {
    let ms = (src[0] + src[1] + src[2]) / 3.0;
    let md = (dst[0] + dst[1] + dst[2]) / 3.0;
    let mut h = DMat3::ZERO;
    for i in 0..3 {
        let a = src[i] - ms;
        let b = dst[i] - md;
        // H += b * a^T so R = U * V^T maps a -> b
        h += DMat3::from_cols(b * a.x, b * a.y, b * a.z);
    }
    let (u, _, v) = svd_3x3(h);
    let mut r = u * v.transpose();
    if r.determinant() < 0.0 {
        let u_fix = DMat3::from_cols(u.x_axis, u.y_axis, -u.z_axis);
        r = u_fix * v.transpose();
    }
    let t = md - r * ms;
    if !t.is_finite() {
        return None;
    }
    Some(CamPose { r, t, solved: true })
}

/// Exact Grunert P3P solver: given 3 world points and 3 unit bearing rays in camera space,
/// returns up to 4 candidate camera poses `(R, t)`.
fn solve_p3p_grunert(world_pts: [DVec3; 3], bearings: [DVec3; 3]) -> Vec<CamPose> {
    let a2 = (world_pts[1] - world_pts[2]).length_squared();
    let b2 = (world_pts[0] - world_pts[2]).length_squared();
    let c2 = (world_pts[0] - world_pts[1]).length_squared();
    if a2 < 1e-12 || b2 < 1e-12 || c2 < 1e-12 {
        return Vec::new();
    }
    let ca = bearings[1].dot(bearings[2]).clamp(-1.0, 1.0);
    let cb = bearings[0].dot(bearings[2]).clamp(-1.0, 1.0);
    let cc = bearings[0].dot(bearings[1]).clamp(-1.0, 1.0);

    let k1 = (a2 - c2) / b2;
    let c2_b2 = c2 / b2;

    // From s2 = u*s1, s3 = v*s1:
    //   2*u*(cc - v*ca) = (k1 - 1)*v^2 - 2*k1*cb*v + (k1 + 1)  =>  u = N(v) / D(v)
    // Substituting into 1 + u^2 - 2*u*cc - (c^2/b^2)*(1 + v^2 - 2*v*cb) = 0 yields:
    //   N(v)^2 - 2*cc*N(v)*D(v) + Q(v)*D(v)^2 = 0.
    let n0 = k1 + 1.0;
    let n1 = -2.0 * k1 * cb;
    let n2 = k1 - 1.0;

    let d0 = 2.0 * cc;
    let d1 = -2.0 * ca;

    let q0 = 1.0 - c2_b2;
    let q1 = 2.0 * c2_b2 * cb;
    let q2 = -c2_b2;

    // D(v)^2 = [d0^2, 2*d0*d1, d1^2]
    let dd0 = d0 * d0;
    let dd1 = 2.0 * d0 * d1;
    let dd2 = d1 * d1;

    // P(v) = a0 + a1*v + a2*v^2 + a3*v^3 + a4*v^4
    let a0 = n0 * n0 - 2.0 * cc * (n0 * d0) + q0 * dd0;
    let a1 = 2.0 * n0 * n1 - 2.0 * cc * (n0 * d1 + n1 * d0) + (q0 * dd1 + q1 * dd0);
    let a2_coef = (n1 * n1 + 2.0 * n0 * n2) - 2.0 * cc * (n1 * d1 + n2 * d0)
        + (q0 * dd2 + q1 * dd1 + q2 * dd0);
    let a3 = 2.0 * n1 * n2 - 2.0 * cc * (n2 * d1) + (q1 * dd2 + q2 * dd1);
    let a4 = n2 * n2 + q2 * dd2;

    let mut poses = Vec::with_capacity(4);
    for v in solve_quartic_positive_roots(a4, a3, a2_coef, a1, a0)
        .into_iter()
        .flatten()
    {
        let num_u = (n2 * v + n1) * v + n0;
        let den_u = d1 * v + d0;
        let u = if den_u.abs() > 1e-10 {
            num_u / den_u
        } else {
            continue;
        };
        if !u.is_finite() || u <= 1e-9 {
            continue;
        }
        let denom_s1 = 1.0 + v * v - 2.0 * v * cb;
        if denom_s1 <= 1e-12 {
            continue;
        }
        let s1 = (b2 / denom_s1).sqrt();
        let s2 = u * s1;
        let s3 = v * s1;
        if !s1.is_finite() || !s2.is_finite() || !s3.is_finite() {
            continue;
        }
        let cam_pts = [bearings[0] * s1, bearings[1] * s2, bearings[2] * s3];
        if let Some(pose) = kabsch_3pt(world_pts, cam_pts) {
            poses.push(pose);
        }
    }
    poses
}

/// Refines a single camera pose `(R, t)` via 6-DOF Levenberg-Marquardt with Huber robust loss.
fn refine_pose_lm(
    mut pose: CamPose,
    corrs: &[(DVec3, [f64; 2])],
    f: f64,
    cx: f64,
    cy: f64,
    huber_delta: f64,
    max_iters: usize,
) -> CamPose {
    if corrs.len() < 3 {
        return pose;
    }
    let eval_huber = |p: &CamPose| -> f64 {
        let mut cost = 0.0;
        for &(xw, uv) in corrs {
            let pc = p.r * xw + p.t;
            if pc.z <= 1e-4 {
                cost += 1e6;
                continue;
            }
            let ru = cx + f * pc.x / pc.z - uv[0];
            let rv = cy + f * pc.y / pc.z - uv[1];
            let e = ru.hypot(rv);
            if e <= huber_delta {
                cost += 0.5 * e * e;
            } else {
                cost += huber_delta * (e - 0.5 * huber_delta);
            }
        }
        cost
    };

    let mut cur_cost = eval_huber(&pose);
    let mut lambda = 1e-3;

    for _ in 0..max_iters {
        let mut h = [0.0f64; 36];
        let mut g = [0.0f64; 6];
        for &(xw, uv) in corrs {
            let q = pose.r * xw;
            let pc = q + pose.t;
            if pc.z <= 1e-4 {
                continue;
            }
            let inv_z = 1.0 / pc.z;
            let inv_z2 = inv_z * inv_z;
            let ru = cx + f * pc.x * inv_z - uv[0];
            let rv = cy + f * pc.y * inv_z - uv[1];
            let e = ru.hypot(rv);
            let w = if e <= huber_delta {
                1.0
            } else {
                huber_delta / e
            };

            // J_proj = [[f/z, 0, -f*x/z^2], [0, f/z, -f*y/z^2]]
            // dP/dw = -[q]_x = [[0, qz, -qy], [-qz, 0, qx], [qy, -qx, 0]], dP/dt = I
            let fxz = f * pc.x * inv_z2;
            let fyz = f * pc.y * inv_z2;
            let fz = f * inv_z;

            let ju = [-fxz * q.y, fz * q.z + fxz * q.x, -fz * q.y, fz, 0.0, -fxz];
            let jv = [-fz * q.z - fyz * q.y, fyz * q.x, fz * q.x, 0.0, fz, -fyz];

            for r in 0..6 {
                g[r] -= w * (ju[r] * ru + jv[r] * rv);
                for c in 0..=r {
                    h[r * 6 + c] += w * (ju[r] * ju[c] + jv[r] * jv[c]);
                }
            }
        }
        for i in 0..6 {
            let d = h[i * 6 + i];
            h[i * 6 + i] = d + lambda * d.max(1e-3);
        }
        let Some(delta) = cholesky_solve(&mut h, &g, 6) else {
            lambda = (lambda * 10.0).min(1e8);
            continue;
        };
        let dw = DVec3::new(delta[0], delta[1], delta[2]);
        let dt = DVec3::new(delta[3], delta[4], delta[5]);
        let cand = CamPose {
            r: rodrigues_exp(dw) * pose.r,
            t: pose.t + dt,
            solved: true,
        };
        let cand_cost = eval_huber(&cand);
        if cand_cost < cur_cost {
            pose = cand;
            let improvement = cur_cost - cand_cost;
            cur_cost = cand_cost;
            lambda = (lambda * 0.3).max(1e-7);
            if improvement < 1e-9 || (dw.length_squared() + dt.length_squared()) < 1e-14 {
                break;
            }
        } else {
            lambda = (lambda * 5.0).min(1e8);
        }
    }
    pose
}

/// Resections one camera frame from 2D-3D correspondences using P3P RANSAC + optional motion-prior
/// hypotheses, followed by 6-DOF LM refinement on all inliers.
fn resect_frame_pnp(
    corrs: &[(DVec3, [f64; 2])],
    priors: &[CamPose],
    f: f64,
    cx: f64,
    cy: f64,
    ransac_iters: usize,
) -> Option<CamPose> {
    if corrs.len() < 4 {
        return None;
    }
    let inlier_thresh = 4.0;
    let inlier_thresh2 = inlier_thresh * inlier_thresh;

    let score_pose = |p: &CamPose| -> (usize, f64) {
        let mut count = 0usize;
        let mut cost = 0.0;
        for &(xw, uv) in corrs {
            if let Some(proj) = p.project(xw, f, cx, cy) {
                let err2 = (proj[0] - uv[0]).powi(2) + (proj[1] - uv[1]).powi(2);
                if err2 < inlier_thresh2 {
                    count += 1;
                    cost += err2;
                } else {
                    cost += inlier_thresh2;
                }
            } else {
                cost += inlier_thresh2;
            }
        }
        (count, cost)
    };

    let mut best_pose: Option<CamPose> = None;
    let mut best_count = 0usize;
    let mut best_cost = f64::INFINITY;

    // Evaluate smooth-motion priors first (often immediately 95%+ inliers on sequential video).
    for &prior in priors {
        let (cnt, cost) = score_pose(&prior);
        if cnt > best_count || (cnt == best_count && cost < best_cost) {
            best_count = cnt;
            best_cost = cost;
            best_pose = Some(prior);
        }
    }

    // Run Grunert P3P RANSAC to guarantee recovery across fast jumps or when prior drifts.
    let bearings: Vec<DVec3> = corrs
        .iter()
        .map(|&(_, uv)| DVec3::new((uv[0] - cx) / f, (uv[1] - cy) / f, 1.0).normalize())
        .collect();

    let need_full_ransac = best_count * 10 < corrs.len() * 8;
    let iters = if need_full_ransac {
        ransac_iters
    } else {
        ransac_iters.min(24)
    };
    let mut rng = Rng64::new(0xA5A5_1234_5678_9ABCu64 ^ (corrs.len() as u64));

    for _ in 0..iters {
        let Some([i0, i1, i2]) = rng.sample_unique::<3>(corrs.len()) else {
            break;
        };
        let wpts = [corrs[i0].0, corrs[i1].0, corrs[i2].0];
        let rays = [bearings[i0], bearings[i1], bearings[i2]];
        for cand in solve_p3p_grunert(wpts, rays) {
            let (cnt, cost) = score_pose(&cand);
            if cnt > best_count || (cnt == best_count && cost < best_cost) {
                best_count = cnt;
                best_cost = cost;
                best_pose = Some(cand);
            }
        }
    }

    let seed = best_pose?;
    // Two-stage LM polish: first on coarse inliers, then tight inliers.
    let inliers_coarse: Vec<(DVec3, [f64; 2])> = corrs
        .iter()
        .copied()
        .filter(|&(xw, uv)| {
            seed.project(xw, f, cx, cy)
                .is_some_and(|p| (p[0] - uv[0]).hypot(p[1] - uv[1]) < 8.0)
        })
        .collect();
    let refined1 = if inliers_coarse.len() >= 4 {
        refine_pose_lm(seed, &inliers_coarse, f, cx, cy, 2.5, 14)
    } else {
        refine_pose_lm(seed, corrs, f, cx, cy, 3.0, 14)
    };
    let inliers_tight: Vec<(DVec3, [f64; 2])> = corrs
        .iter()
        .copied()
        .filter(|&(xw, uv)| {
            refined1
                .project(xw, f, cx, cy)
                .is_some_and(|p| (p[0] - uv[0]).hypot(p[1] - uv[1]) < 3.5)
        })
        .collect();
    if inliers_tight.len() >= 4 {
        Some(refine_pose_lm(refined1, &inliers_tight, f, cx, cy, 1.5, 12))
    } else {
        Some(refined1)
    }
}

// ============================================================================
// Stage 5: Global Sparse Levenberg-Marquardt Bundle Adjustment (Schur Complement)
// ============================================================================

#[derive(Clone)]
struct BaObservation {
    cam_idx: usize,
    uv: [f64; 2],
}

#[derive(Clone)]
struct BaLandmark {
    track_idx: usize,
    pos: DVec3,
    obs: Vec<BaObservation>,
}

/// Runs global sparse Levenberg-Marquardt Bundle Adjustment via exact Schur complement point
/// elimination, jointly optimizing all solved camera poses, optional shared focal length, and
/// all 3D landmarks with Huber robust loss.
///
/// Camera `anchor_cam` is fixed to anchor 6 of the 7 similarity gauge DOFs; LM damping handles
/// the single global scale gauge smoothly.
#[allow(clippy::too_many_arguments)]
fn run_bundle_adjustment(
    poses: &mut [CamPose],
    landmarks: &mut [BaLandmark],
    focal_px: &mut f64,
    optimize_focal: bool,
    cx: f64,
    cy: f64,
    anchor_cam: usize,
    huber_delta: f64,
    max_iters: usize,
    cancel: Option<&AtomicBool>,
) -> Result<f64, CameraSolveError> {
    // Map active solved camera indices to compact parameter indices `0..num_free_cams`.
    let mut cam_to_param: Vec<Option<usize>> = vec![None; poses.len()];
    let mut param_to_cam: Vec<usize> = Vec::new();
    for (ci, pose) in poses.iter().enumerate() {
        if pose.solved && ci != anchor_cam {
            cam_to_param[ci] = Some(param_to_cam.len());
            param_to_cam.push(ci);
        }
    }
    let num_free_cams = param_to_cam.len();
    if num_free_cams == 0 || landmarks.is_empty() {
        return Ok(compute_ba_rms(poses, landmarks, *focal_px, cx, cy));
    }
    let focal_col = num_free_cams * 6;
    let n_cam = focal_col + usize::from(optimize_focal);

    let eval_cost = |ps: &[CamPose], lms: &[BaLandmark], f: f64| -> (f64, usize) {
        let mut total = 0.0;
        let mut count = 0usize;
        for lm in lms {
            for o in &lm.obs {
                let pose = &ps[o.cam_idx];
                if !pose.solved {
                    continue;
                }
                let pc = pose.r * lm.pos + pose.t;
                if pc.z <= 1e-4 {
                    total += 1e6;
                    count += 1;
                    continue;
                }
                let ru = cx + f * pc.x / pc.z - o.uv[0];
                let rv = cy + f * pc.y / pc.z - o.uv[1];
                let e = ru.hypot(rv);
                if e <= huber_delta {
                    total += 0.5 * e * e;
                } else {
                    total += huber_delta * (e - 0.5 * huber_delta);
                }
                count += 1;
            }
        }
        (total, count)
    };

    let (mut cur_cost, _) = eval_cost(poses, landmarks, *focal_px);
    let mut lambda = if optimize_focal { 1e-4f64 } else { 1e-3f64 };

    // Reusable allocations across LM iterations.
    let mut s_mat = vec![0.0f64; n_cam * n_cam];
    let mut u_diag = vec![0.0f64; n_cam];
    let mut g_vec = vec![0.0f64; n_cam];

    // Per-point cached elimination blocks for O(obs) back-substitution.
    struct PointElim {
        v_inv: [f64; 6],
        b_p: DVec3,
        /// `(param_cam_idx, W_cp)` where `W_cp` is 6x3 stored as 6 rows of `DVec3`.
        w_cams: Vec<(usize, [DVec3; 6])>,
        w_focal: DVec3,
        valid: bool,
    }
    let mut elim_cache: Vec<PointElim> = landmarks
        .iter()
        .map(|lm| PointElim {
            v_inv: [0.0; 6],
            b_p: DVec3::ZERO,
            w_cams: Vec::with_capacity(lm.obs.len()),
            w_focal: DVec3::ZERO,
            valid: false,
        })
        .collect();

    let mut cand_poses = poses.to_vec();
    let mut cand_landmarks = landmarks.to_vec();

    for _iter in 0..max_iters {
        check_cancelled(cancel)?;
        s_mat.fill(0.0);
        u_diag.fill(0.0);
        g_vec.fill(0.0);

        let f = *focal_px;

        for (lm_idx, lm) in landmarks.iter().enumerate() {
            let pe = &mut elim_cache[lm_idx];
            pe.w_cams.clear();
            pe.w_focal = DVec3::ZERO;
            pe.b_p = DVec3::ZERO;
            pe.valid = false;

            let mut v_p = [0.0f64; 6]; // symmetric 3x3: [00, 01, 02, 11, 12, 22]

            for o in &lm.obs {
                let pose = &poses[o.cam_idx];
                if !pose.solved {
                    continue;
                }
                let q = pose.r * lm.pos;
                let pc = q + pose.t;
                if pc.z <= 1e-4 {
                    continue;
                }
                let inv_z = 1.0 / pc.z;
                let inv_z2 = inv_z * inv_z;
                let ru = cx + f * pc.x * inv_z - o.uv[0];
                let rv = cy + f * pc.y * inv_z - o.uv[1];
                let e = ru.hypot(rv);
                let w = if e <= huber_delta {
                    1.0
                } else {
                    huber_delta / e
                };

                let fz = f * inv_z;
                let fxz = f * pc.x * inv_z2;
                let fyz = f * pc.y * inv_z2;

                // Point Jacobian J_X (2x3) = J_proj * R_c
                let rm = mat3_to_row_major(pose.r);
                let jx_u = DVec3::new(
                    fz * rm[0] - fxz * rm[6],
                    fz * rm[1] - fxz * rm[7],
                    fz * rm[2] - fxz * rm[8],
                );
                let jx_v = DVec3::new(
                    fz * rm[3] - fyz * rm[6],
                    fz * rm[4] - fyz * rm[7],
                    fz * rm[5] - fyz * rm[8],
                );

                // Accumulate V_p += w * J_X^T J_X and b_p -= w * J_X^T r
                v_p[0] += w * (jx_u.x * jx_u.x + jx_v.x * jx_v.x);
                v_p[1] += w * (jx_u.x * jx_u.y + jx_v.x * jx_v.y);
                v_p[2] += w * (jx_u.x * jx_u.z + jx_v.x * jx_v.z);
                v_p[3] += w * (jx_u.y * jx_u.y + jx_v.y * jx_v.y);
                v_p[4] += w * (jx_u.y * jx_u.z + jx_v.y * jx_v.z);
                v_p[5] += w * (jx_u.z * jx_u.z + jx_v.z * jx_v.z);
                pe.b_p -= (jx_u * ru + jx_v * rv) * w;

                // Optional focal length Jacobian J_f = [x/z, y/z]^T
                let jf_u = pc.x * inv_z;
                let jf_v = pc.y * inv_z;
                if optimize_focal {
                    let ff = w * (jf_u * jf_u + jf_v * jf_v);
                    s_mat[focal_col * n_cam + focal_col] += ff;
                    u_diag[focal_col] += ff;
                    g_vec[focal_col] -= w * (jf_u * ru + jf_v * rv);
                    pe.w_focal += (jx_u * jf_u + jx_v * jf_v) * w;
                }

                // Free camera Jacobian J_c (2x6)
                if let Some(p_cam) = cam_to_param[o.cam_idx] {
                    let jc_u = [-fxz * q.y, fz * q.z + fxz * q.x, -fz * q.y, fz, 0.0, -fxz];
                    let jc_v = [-fz * q.z - fyz * q.y, fyz * q.x, fz * q.x, 0.0, fz, -fyz];

                    let base = p_cam * 6;
                    for r in 0..6 {
                        g_vec[base + r] -= w * (jc_u[r] * ru + jc_v[r] * rv);
                        let row_off = (base + r) * n_cam + base;
                        for c in 0..=r {
                            let val = w * (jc_u[r] * jc_u[c] + jc_v[r] * jc_v[c]);
                            s_mat[row_off + c] += val;
                            if r == c {
                                u_diag[base + r] += val;
                            }
                        }
                    }
                    if optimize_focal {
                        let f_row = focal_col * n_cam + base;
                        for c in 0..6 {
                            s_mat[f_row + c] += w * (jf_u * jc_u[c] + jf_v * jc_v[c]);
                        }
                    }

                    let mut w_cp = [DVec3::ZERO; 6];
                    for r in 0..6 {
                        w_cp[r] = (jx_u * jc_u[r] + jx_v * jc_v[r]) * w;
                    }
                    pe.w_cams.push((p_cam, w_cp));
                }
            }

            // Damp and invert 3x3 point Hessian V_p
            v_p[0] += lambda * v_p[0].max(1e-3);
            v_p[3] += lambda * v_p[3].max(1e-3);
            v_p[5] += lambda * v_p[5].max(1e-3);
            let Some(v_inv) = inv_sym_3x3(v_p) else {
                continue;
            };
            pe.v_inv = v_inv;
            pe.valid = true;

            let mul_vinv = |v: DVec3| -> DVec3 {
                DVec3::new(
                    v_inv[0] * v.x + v_inv[1] * v.y + v_inv[2] * v.z,
                    v_inv[1] * v.x + v_inv[3] * v.y + v_inv[4] * v.z,
                    v_inv[2] * v.x + v_inv[4] * v.y + v_inv[5] * v.z,
                )
            };
            let vinv_bp = mul_vinv(pe.b_p);

            // Schur complement subtraction into lower triangle of S and RHS g:
            // S[i, j] -= W_i * V_p^-1 * W_j^T
            for i_idx in 0..pe.w_cams.len() {
                let (cam_i, ref w_i) = pe.w_cams[i_idx];
                let base_i = cam_i * 6;
                let mut y_i = [DVec3::ZERO; 6];
                for r in 0..6 {
                    y_i[r] = mul_vinv(w_i[r]);
                    g_vec[base_i + r] -= w_i[r].dot(vinv_bp);
                }

                // Diagonal block (cam_i, cam_i)
                for (r, yr) in y_i.iter().enumerate() {
                    let row_off = (base_i + r) * n_cam + base_i;
                    for (c, wc) in w_i.iter().enumerate().take(r + 1) {
                        s_mat[row_off + c] -= yr.dot(*wc);
                    }
                }

                // Off-diagonal blocks (cam_i, cam_j) into lower triangle (row >= col)
                for &(cam_j, ref w_j) in pe.w_cams.iter().take(i_idx) {
                    let (hi_base, lo_base, hi_y, lo_w) = if cam_i > cam_j {
                        (base_i, cam_j * 6, &y_i, w_j)
                    } else {
                        // cam_j > cam_i: compute W_j * (V^-1 * W_i^T) = W_j * y_i^T
                        let base_j = cam_j * 6;
                        for (r, wjr) in w_j.iter().enumerate() {
                            let row_off = (base_j + r) * n_cam + base_i;
                            for (c, yic) in y_i.iter().enumerate() {
                                s_mat[row_off + c] -= wjr.dot(*yic);
                            }
                        }
                        continue;
                    };
                    for (r, hyr) in hi_y.iter().enumerate() {
                        let row_off = (hi_base + r) * n_cam + lo_base;
                        for (c, lwc) in lo_w.iter().enumerate() {
                            s_mat[row_off + c] -= hyr.dot(*lwc);
                        }
                    }
                }

                // Focal cross-term row (focal_col > base_i)
                if optimize_focal {
                    let f_row = focal_col * n_cam + base_i;
                    for c in 0..6 {
                        s_mat[f_row + c] -= pe.w_focal.dot(y_i[c]);
                    }
                }
            }

            if optimize_focal {
                let vinv_wf = mul_vinv(pe.w_focal);
                s_mat[focal_col * n_cam + focal_col] -= pe.w_focal.dot(vinv_wf);
                g_vec[focal_col] -= pe.w_focal.dot(vinv_bp);
            }
        }

        // Apply exact Levenberg-Marquardt damping on U_c (before-Schur camera diagonals),
        // guaranteeing SPD normal equations (U + lambda * diag(U)) - W (V + lambda * diag(V))^-1 W^T.
        for (i, &ud) in u_diag.iter().enumerate() {
            s_mat[i * n_cam + i] += lambda * ud.max(1e-3);
        }

        let Some(dc) = cholesky_solve(&mut s_mat, &g_vec, n_cam) else {
            lambda = (lambda * 10.0).min(1e9);
            continue;
        };

        // Update candidate cameras & focal length.
        cand_poses.copy_from_slice(poses);
        let mut cam_step2 = 0.0;
        for (p_cam, &ci) in param_to_cam.iter().enumerate() {
            let base = p_cam * 6;
            let dw = DVec3::new(dc[base], dc[base + 1], dc[base + 2]);
            let dt = DVec3::new(dc[base + 3], dc[base + 4], dc[base + 5]);
            cam_step2 += dw.length_squared() + dt.length_squared();
            cand_poses[ci].r = rodrigues_exp(dw) * poses[ci].r;
            cand_poses[ci].t = poses[ci].t + dt;
        }
        let df = if optimize_focal { dc[focal_col] } else { 0.0 };
        let cand_f = (*focal_px + df).clamp(cx.max(cy) * 0.25, cx.max(cy) * 16.0);

        // Back-substitute per-point increments delta_X_p = V_p^-1 * (b_p - sum W_cp^T dc_c - W_fp^T df)
        for (lm_idx, lm) in landmarks.iter().enumerate() {
            let pe = &elim_cache[lm_idx];
            if !pe.valid {
                cand_landmarks[lm_idx].pos = lm.pos;
                continue;
            }
            let mut rhs = pe.b_p - pe.w_focal * df;
            for &(p_cam, ref w_cp) in &pe.w_cams {
                let base = p_cam * 6;
                for r in 0..6 {
                    rhs -= w_cp[r] * dc[base + r];
                }
            }
            let vi = pe.v_inv;
            let dx = DVec3::new(
                vi[0] * rhs.x + vi[1] * rhs.y + vi[2] * rhs.z,
                vi[1] * rhs.x + vi[3] * rhs.y + vi[4] * rhs.z,
                vi[2] * rhs.x + vi[4] * rhs.y + vi[5] * rhs.z,
            );
            cand_landmarks[lm_idx].pos = if dx.is_finite() { lm.pos + dx } else { lm.pos };
        }

        let (cand_cost, _) = eval_cost(&cand_poses, &cand_landmarks, cand_f);
        if cand_cost < cur_cost {
            let rel_improv = (cur_cost - cand_cost) / cur_cost.max(1e-9);
            poses.copy_from_slice(&cand_poses);
            for (dst, src) in landmarks.iter_mut().zip(cand_landmarks.iter()) {
                dst.pos = src.pos;
            }
            *focal_px = cand_f;
            cur_cost = cand_cost;
            lambda = (lambda * 0.3).max(1e-8);
            if rel_improv < 1e-6 && cam_step2 < 1e-12 {
                break;
            }
        } else {
            lambda = (lambda * 5.0).min(1e9);
            if lambda >= 1e8 {
                break;
            }
        }
    }

    Ok(compute_ba_rms(poses, landmarks, *focal_px, cx, cy))
}

fn compute_ba_rms(poses: &[CamPose], landmarks: &[BaLandmark], f: f64, cx: f64, cy: f64) -> f64 {
    let mut sum_sq = 0.0;
    let mut count = 0usize;
    for lm in landmarks {
        for o in &lm.obs {
            let pose = &poses[o.cam_idx];
            if !pose.solved {
                continue;
            }
            if let Some(proj) = pose.project(lm.pos, f, cx, cy) {
                let e2 = (proj[0] - o.uv[0]).powi(2) + (proj[1] - o.uv[1]).powi(2);
                if e2.is_finite() {
                    sum_sq += e2;
                    count += 1;
                }
            }
        }
    }
    if count == 0 {
        0.0
    } else {
        (sum_sq / count as f64).sqrt()
    }
}

fn prune_ba_outliers(
    poses: &[CamPose],
    landmarks: &mut Vec<BaLandmark>,
    f: f64,
    cx: f64,
    cy: f64,
    max_err_px: f64,
) {
    let thresh2 = max_err_px * max_err_px;
    let mut cam_counts = vec![0usize; poses.len()];
    for lm in landmarks.iter() {
        for o in &lm.obs {
            cam_counts[o.cam_idx] += 1;
        }
    }
    for lm in landmarks.iter_mut() {
        lm.obs.retain(|o| {
            let pose = &poses[o.cam_idx];
            if !pose.solved {
                return false;
            }
            let ok = pose
                .project(lm.pos, f, cx, cy)
                .is_some_and(|p| (p[0] - o.uv[0]).powi(2) + (p[1] - o.uv[1]).powi(2) <= thresh2);
            if !ok && cam_counts[o.cam_idx] > 10 {
                cam_counts[o.cam_idx] -= 1;
                false
            } else {
                ok || cam_counts[o.cam_idx] <= 10
            }
        });
    }
    landmarks.retain(|lm| lm.obs.len() >= 2);
}

// ============================================================================
// Orchestrator: Full SfM Pipeline
// ============================================================================

fn initial_focal_px(width: u32, config: &CameraSolveConfig) -> (f64, bool) {
    let w = f64::from(width);
    match config.focal_mode {
        FocalLengthMode::FixedPx { focal_length_px } => (focal_length_px.max(10.0), false),
        FocalLengthMode::FixedMm { focal_length_mm } => {
            let f = w * focal_length_mm.max(1.0) / config.film_size_mm.max(1.0);
            (f, false)
        }
        FocalLengthMode::Auto => {
            let f = config
                .initial_focal_px_hint
                .filter(|v| v.is_finite() && *v > 10.0)
                .unwrap_or_else(|| w * 50.0 / config.film_size_mm.max(1.0));
            (f, true)
        }
    }
}

/// Core incremental SfM + global Schur-complement Bundle Adjustment over extracted 2D tracklets.
#[allow(clippy::too_many_arguments)]
fn solve_sfm_from_tracklets(
    tracklets: &[Tracklet],
    frame_count: usize,
    width: u32,
    height: u32,
    start_frame: i64,
    config: &CameraSolveConfig,
    estimated_memory_bytes: u64,
    cancel: Option<&AtomicBool>,
    on_progress: &mut impl FnMut(CameraSolveProgress),
) -> Result<CameraSolveResult, CameraSolveError> {
    if tracklets.len() < 12 {
        return Err(CameraSolveError::InsufficientParallax(format!(
            "only {} multi-frame tracklets found (need at least 12)",
            tracklets.len()
        )));
    }

    let cx = f64::from(width) * 0.5;
    let cy = f64::from(height) * 0.5;
    let (mut focal_px, optimize_focal) = initial_focal_px(width, config);

    // Index observations by frame for fast correspondence lookups.
    let mut frame_tracks: Vec<Vec<(usize, [f64; 2])>> = vec![Vec::new(); frame_count];
    for (t_idx, tr) in tracklets.iter().enumerate() {
        for &(f_idx, uv) in &tr.obs {
            if f_idx < frame_count {
                frame_tracks[f_idx].push((t_idx, uv));
            }
        }
    }

    // Choose optimal two-view initialization pair `(init_a, init_b)` with rich shared tracks and strong parallax.
    on_progress(CameraSolveProgress {
        progress: 0.36,
        stage: "initializing".into(),
        track_count: tracklets.len(),
        solved_frames: 0,
        total_frames: frame_count,
        rms_error_px: 0.0,
    });

    let init_a = 0usize;
    let mut candidate_bs: Vec<usize> = Vec::new();
    let max_span = frame_count.saturating_sub(1);
    for frac in [0.30, 0.45, 0.20, 0.60, 0.15, 0.75] {
        let b = ((max_span as f64 * frac).round() as usize).clamp(1, max_span);
        if !candidate_bs.contains(&b) {
            candidate_bs.push(b);
        }
    }
    if !candidate_bs.contains(&max_span) {
        candidate_bs.push(max_span);
    }

    let collect_pair_corrs = |fa: usize, fb: usize| -> Vec<(usize, [f64; 2], [f64; 2])> {
        let mut out = Vec::new();
        for &(t_idx, uva) in &frame_tracks[fa] {
            if let Ok(pos) = tracklets[t_idx].obs.binary_search_by_key(&fb, |&(f, _)| f) {
                out.push((t_idx, uva, tracklets[t_idx].obs[pos].1));
            }
        }
        out
    };

    type TwoViewInit = (usize, CamPose, Vec<(usize, DVec3)>, f64);
    let mut best_init: Option<TwoViewInit> = None;
    for &fb in &candidate_bs {
        check_cancelled(cancel)?;
        let corrs = collect_pair_corrs(init_a, fb);
        if corrs.len() < 16 {
            continue;
        }
        let mut disps: Vec<f64> = corrs
            .iter()
            .map(|&(_, a, b)| (a[0] - b[0]).hypot(a[1] - b[1]))
            .collect();
        disps.sort_by(f64::total_cmp);
        let median_disp = disps[disps.len() / 2];
        if median_disp < 4.0 && best_init.is_some() {
            continue;
        }
        if let Some((pose_b, pts)) = estimate_two_view_pose(&corrs, focal_px, cx, cy, 320) {
            let p0 = CamPose::identity();
            let good_angles = pts
                .iter()
                .filter(|(_, x)| max_triangulation_angle_rad(*x, &[p0, pose_b]) > 0.025)
                .count();
            let score = (good_angles as f64) * median_disp.sqrt().min(16.0);
            if good_angles >= 12
                && best_init
                    .as_ref()
                    .is_none_or(|(_, _, _, best_sc)| score > *best_sc)
            {
                best_init = Some((fb, pose_b, pts, score));
            }
        }
    }

    let Some((init_b, pose_b, init_pts, _)) = best_init else {
        return Err(CameraSolveError::InsufficientParallax(
            "unable to find a valid two-view stereo initialization pair with positive cheirality"
                .into(),
        ));
    };

    let mut poses = vec![CamPose::unsolved(); frame_count];
    poses[init_a] = CamPose::identity();
    poses[init_b] = pose_b;

    // Tracklet -> landmark index map.
    let mut track_to_lm: Vec<Option<usize>> = vec![None; tracklets.len()];
    let mut landmarks: Vec<BaLandmark> = Vec::with_capacity(tracklets.len());
    for (t_idx, pos3d) in init_pts {
        let mut obs = Vec::new();
        for &(fi, uv) in &tracklets[t_idx].obs {
            if fi == init_a || fi == init_b {
                obs.push(BaObservation { cam_idx: fi, uv });
            }
        }
        if obs.len() >= 2 {
            track_to_lm[t_idx] = Some(landmarks.len());
            landmarks.push(BaLandmark {
                track_idx: t_idx,
                pos: pos3d,
                obs,
            });
        }
    }

    // Immediate 2-view BA polish to lock the seed reconstruction before resectioning.
    let _ = run_bundle_adjustment(
        &mut poses,
        &mut landmarks,
        &mut focal_px,
        false, // keep focal stable during 2-view seed; refine globally once all frames are in
        cx,
        cy,
        init_a,
        config.huber_delta_px,
        8,
        cancel,
    )?;

    // Build deterministic resectioning order: first fill `(init_a+1 .. init_b)` sequentially,
    // then extend forward `(init_b+1 .. frame_count)`.
    let mut order = Vec::with_capacity(frame_count.saturating_sub(2));
    for f_idx in (init_a + 1)..init_b {
        order.push(f_idx);
    }
    for f_idx in (init_b + 1)..frame_count {
        order.push(f_idx);
    }

    let mut solved_count = 2usize;
    let mut since_last_ba = 0usize;

    for (step_idx, &f_idx) in order.iter().enumerate() {
        check_cancelled(cancel)?;

        // Collect 2D-3D correspondences for frame `f_idx`.
        let mut corrs_2d3d: Vec<(DVec3, [f64; 2])> = Vec::new();
        for &(t_idx, uv) in &frame_tracks[f_idx] {
            if let Some(lm_idx) = track_to_lm[t_idx] {
                corrs_2d3d.push((landmarks[lm_idx].pos, uv));
            }
        }

        // Build motion-prior hypotheses from nearest solved neighbor(s).
        let mut priors = Vec::with_capacity(3);
        if f_idx > 0 && poses[f_idx - 1].solved {
            let prev1 = poses[f_idx - 1];
            priors.push(prev1);
            if f_idx > 1 && poses[f_idx - 2].solved {
                let prev2 = poses[f_idx - 2];
                // Constant-velocity SE(3) extrapolation
                let dr = prev1.r * prev2.r.transpose();
                let r_extrap = dr * prev1.r;
                let c1 = prev1.center();
                let c2 = prev2.center();
                let c_extrap = c1 + (c1 - c2);
                priors.push(CamPose {
                    r: r_extrap,
                    t: -(r_extrap * c_extrap),
                    solved: true,
                });
            }
        }
        if f_idx + 1 < frame_count && poses[f_idx + 1].solved {
            priors.push(poses[f_idx + 1]);
        }

        let solved_pose = if corrs_2d3d.len() >= 4 {
            resect_frame_pnp(&corrs_2d3d, &priors, focal_px, cx, cy, 80)
        } else {
            None
        };

        let pose_k = match solved_pose {
            Some(p) => p,
            None => priors.first().copied().ok_or_else(|| {
                CameraSolveError::SolveFailed(format!(
                    "failed to resect camera pose at frame {}",
                    start_frame + f_idx as i64
                ))
            })?,
        };
        poses[f_idx] = pose_k;
        solved_count += 1;
        since_last_ba += 1;

        // Attach new observations of existing landmarks and triangulate newly mature tracklets.
        for &(t_idx, uv) in &frame_tracks[f_idx] {
            if let Some(lm_idx) = track_to_lm[t_idx] {
                let lm = &mut landmarks[lm_idx];
                if let Some(proj) = pose_k.project(lm.pos, focal_px, cx, cy)
                    && (proj[0] - uv[0]).hypot(proj[1] - uv[1]) < 6.0
                {
                    lm.obs.push(BaObservation { cam_idx: f_idx, uv });
                }
            } else {
                // Collect all solved observations for this tracklet.
                let mut solved_obs: Vec<(CamPose, [f64; 2])> = Vec::new();
                let mut solved_cams: Vec<CamPose> = Vec::new();
                let mut ba_obs: Vec<BaObservation> = Vec::new();
                for &(fi, uvi) in &tracklets[t_idx].obs {
                    if poses[fi].solved {
                        solved_obs.push((poses[fi], uvi));
                        solved_cams.push(poses[fi]);
                        ba_obs.push(BaObservation {
                            cam_idx: fi,
                            uv: uvi,
                        });
                    }
                }
                if solved_obs.len() >= 2
                    && let Some(pt3d) = triangulate_multiview(&solved_obs, focal_px, cx, cy)
                {
                    let angle = max_triangulation_angle_rad(pt3d, &solved_cams);
                    let all_ok = angle > 0.015
                        && solved_obs.iter().all(|&(p, uvi)| {
                            let pc = p.r * pt3d + p.t;
                            pc.z > 1e-3
                                && pc.z < 1000.0
                                && p.project(pt3d, focal_px, cx, cy)
                                    .is_some_and(|pr| (pr[0] - uvi[0]).hypot(pr[1] - uvi[1]) < 3.5)
                        });
                    if all_ok {
                        track_to_lm[t_idx] = Some(landmarks.len());
                        landmarks.push(BaLandmark {
                            track_idx: t_idx,
                            pos: pt3d,
                            obs: ba_obs,
                        });
                    }
                }
            }
        }

        // Periodic intermediate BA to suppress drift on long sequences.
        if since_last_ba >= 18 && step_idx + 4 < order.len() {
            since_last_ba = 0;
            let _ = run_bundle_adjustment(
                &mut poses,
                &mut landmarks,
                &mut focal_px,
                optimize_focal,
                cx,
                cy,
                init_a,
                config.huber_delta_px,
                5,
                cancel,
            )?;
        }

        if step_idx % 4 == 0 || step_idx + 1 == order.len() {
            let frac = (step_idx + 1) as f64 / order.len().max(1) as f64;
            on_progress(CameraSolveProgress {
                progress: 0.40 + 0.30 * frac,
                stage: "resectioning".into(),
                track_count: landmarks.len(),
                solved_frames: solved_count,
                total_frames: frame_count,
                rms_error_px: compute_ba_rms(&poses, &landmarks, focal_px, cx, cy),
            });
        }
    }

    // Final global sparse Bundle Adjustment (two passes with outlier pruning in between).
    on_progress(CameraSolveProgress {
        progress: 0.72,
        stage: "bundleAdjustment".into(),
        track_count: landmarks.len(),
        solved_frames: solved_count,
        total_frames: frame_count,
        rms_error_px: compute_ba_rms(&poses, &landmarks, focal_px, cx, cy),
    });

    let first_pass_iters = if optimize_focal {
        config.max_ba_iterations.max(40)
    } else {
        (config.max_ba_iterations * 2 / 3).max(8)
    };
    let _ = run_bundle_adjustment(
        &mut poses,
        &mut landmarks,
        &mut focal_px,
        optimize_focal,
        cx,
        cy,
        init_a,
        config.huber_delta_px,
        first_pass_iters,
        cancel,
    )?;

    prune_ba_outliers(&poses, &mut landmarks, focal_px, cx, cy, 2.0);

    let polish_iters = (config.max_ba_iterations / 2).max(6);
    let _ = run_bundle_adjustment(
        &mut poses,
        &mut landmarks,
        &mut focal_px,
        optimize_focal,
        cx,
        cy,
        init_a,
        config.huber_delta_px.min(1.5),
        polish_iters,
        cancel,
    )?;

    prune_ba_outliers(&poses, &mut landmarks, focal_px, cx, cy, 1.2);

    let final_rms = run_bundle_adjustment(
        &mut poses,
        &mut landmarks,
        &mut focal_px,
        optimize_focal,
        cx,
        cy,
        init_a,
        0.8,
        8,
        cancel,
    )?;

    on_progress(CameraSolveProgress {
        progress: 0.96,
        stage: "finalizing".into(),
        track_count: landmarks.len(),
        solved_frames: solved_count,
        total_frames: frame_count,
        rms_error_px: final_rms,
    });

    // Assemble per-frame poses with unwrapped Euler ZYX orientation and per-frame RMS error.
    let mut frame_err_sq = vec![0.0f64; frame_count];
    let mut frame_inliers = vec![0usize; frame_count];
    let mut points_3d = Vec::with_capacity(landmarks.len());

    for lm in &landmarks {
        let mut obs_out = Vec::with_capacity(lm.obs.len());
        let mut err_sum = 0.0;
        for o in &lm.obs {
            let err = poses[o.cam_idx]
                .project(lm.pos, focal_px, cx, cy)
                .map_or(0.0, |p| (p[0] - o.uv[0]).hypot(p[1] - o.uv[1]));
            frame_err_sq[o.cam_idx] += err * err;
            frame_inliers[o.cam_idx] += 1;
            err_sum += err;
            obs_out.push(TrackObservation2D {
                frame: start_frame + o.cam_idx as i64,
                position: o.uv,
                reprojection_error_px: err,
            });
        }
        obs_out.sort_by_key(|o| o.frame);
        let mean_err = if obs_out.is_empty() {
            0.0
        } else {
            err_sum / obs_out.len() as f64
        };
        points_3d.push(SolvedTrackPoint3D {
            id: tracklets[lm.track_idx].id,
            position: lm.pos.to_array(),
            mean_reprojection_error_px: mean_err,
            observations: obs_out,
        });
    }

    let mut solved_poses = Vec::with_capacity(frame_count);
    let mut prev_orient: Option<[f64; 3]> = None;
    for (fi, pose) in poses.iter().enumerate() {
        let mut orient = rotation_w2c_to_camera_orientation_deg(pose.r);
        if let Some(prev) = prev_orient {
            orient = unwrap_euler_deg(prev, orient);
        }
        prev_orient = Some(orient);
        let rms = if frame_inliers[fi] > 0 {
            (frame_err_sq[fi] / frame_inliers[fi] as f64).sqrt()
        } else {
            0.0
        };
        solved_poses.push(SolvedCameraPose {
            frame: start_frame + fi as i64,
            position: pose.center().to_array(),
            orientation: orient,
            rotation_w2c: mat3_to_row_major(pose.r),
            translation_w2c: pose.t.to_array(),
            reprojection_rms_px: rms,
            inlier_count: frame_inliers[fi],
        });
    }

    let focal_length_mm = focal_px * config.film_size_mm / f64::from(width).max(1.0);
    on_progress(CameraSolveProgress {
        progress: 1.0,
        stage: "finalizing".into(),
        track_count: points_3d.len(),
        solved_frames: solved_poses.len(),
        total_frames: frame_count,
        rms_error_px: final_rms,
    });

    Ok(CameraSolveResult {
        width,
        height,
        start_frame,
        focal_length_px: focal_px,
        focal_length_mm,
        film_size_mm: config.film_size_mm,
        principal_point: [cx, cy],
        rms_reprojection_error_px: final_rms,
        extracted_track_count: tracklets.len(),
        poses: solved_poses,
        points_3d,
        estimated_memory_bytes,
    })
}

/// Solves a 3D camera trajectory and sparse 3D point cloud from an in-memory sequence of grayscale frames.
pub fn solve_camera_track_frames(
    frames: &[GrayFrame],
    start_frame: i64,
    config: &CameraSolveConfig,
    budget: &MemoryBudget,
    cancel: Option<&AtomicBool>,
    mut on_progress: impl FnMut(CameraSolveProgress),
) -> Result<CameraSolveResult, CameraSolveError> {
    if frames.len() < 2 {
        return Err(CameraSolveError::InvalidInput(
            "camera solve requires at least 2 frames".into(),
        ));
    }
    let width = frames[0].width;
    let height = frames[0].height;
    let needed = estimate_solve_memory_bytes(width, height, frames.len(), config.max_features);
    let ceiling = budget.ram_cache_bytes as u64;
    if needed > ceiling {
        return Err(CameraSolveError::MemoryBudgetExceeded {
            needed_bytes: needed,
            budget_bytes: ceiling,
        });
    }

    let tracklets = extract_tracklets_from_source(
        frames.len(),
        width,
        height,
        |idx| Ok(frames[idx].clone()),
        config,
        cancel,
        &mut on_progress,
    )?;

    solve_sfm_from_tracklets(
        &tracklets,
        frames.len(),
        width,
        height,
        start_frame,
        config,
        needed,
        cancel,
        &mut on_progress,
    )
}

/// Streams a video span `[start_frame, end_frame]` (inclusive) frame-by-frame with `SoftwareDecoder`
/// so only two grayscale pyramids stay resident in memory, then runs the full SfM + BA solver.
pub fn solve_camera_track_video(
    path: &Path,
    start_frame: i64,
    end_frame: i64,
    config: &CameraSolveConfig,
    budget: &MemoryBudget,
    cancel: Option<&AtomicBool>,
    mut on_progress: impl FnMut(CameraSolveProgress),
) -> Result<CameraSolveResult, CameraSolveError> {
    if end_frame <= start_frame {
        return Err(CameraSolveError::InvalidInput(
            "end_frame must be greater than start_frame".into(),
        ));
    }
    let mut decoder = SoftwareDecoder::open(path)
        .map_err(|e| CameraSolveError::InvalidInput(format!("open video: {e}")))?;
    let info = decoder.info().clone();
    let width = info.width;
    let height = info.height;
    let fps = info
        .frame_rate
        .map(editor_types::Rational::as_f64)
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(30.0);
    let frame_count = (end_frame - start_frame + 1) as usize;

    let needed = estimate_solve_memory_bytes(width, height, frame_count, config.max_features);
    let ceiling = budget.ram_cache_bytes as u64;
    if needed > ceiling {
        return Err(CameraSolveError::MemoryBudgetExceeded {
            needed_bytes: needed,
            budget_bytes: ceiling,
        });
    }

    let tracklets = extract_tracklets_from_source(
        frame_count,
        width,
        height,
        |idx| {
            let f = start_frame + idx as i64;
            let t_sec = (f.max(0) as f64) / fps;
            let mem = decoder
                .frame_at(t_sec)
                .map_err(|e| CameraSolveError::SolveFailed(format!("decode frame {f}: {e}")))?
                .ok_or_else(|| {
                    CameraSolveError::SolveFailed(format!("video ended before frame {f}"))
                })?;
            GrayFrame::from_memory_frame(&mem).map_err(CameraSolveError::SolveFailed)
        },
        config,
        cancel,
        &mut on_progress,
    )?;

    solve_sfm_from_tracklets(
        &tracklets,
        frame_count,
        width,
        height,
        start_frame,
        config,
        needed,
        cancel,
        &mut on_progress,
    )
}

// ============================================================================
// Stage 6: Ground-Plane Fitting & Similarity-Invariant World Alignment
// ============================================================================

/// Fits a plane to 3+ selected 3D points and computes an orthonormal ground-plane basis
/// `(right, up, forward)` oriented toward `reference_camera`, plus ready-to-insert 3D layer
/// transforms (`null_3d`, `text_3d`, `shadow_catcher`).
pub fn fit_ground_plane(
    points: &[[f64; 3]],
    reference_camera: &SolvedCameraPose,
) -> Result<GroundPlaneFit, CameraSolveError> {
    if points.len() < 3 {
        return Err(CameraSolveError::InvalidInput(
            "ground plane fit requires at least 3 3D points".into(),
        ));
    }
    let pts: Vec<DVec3> = points.iter().map(|&p| DVec3::from_array(p)).collect();
    if pts.iter().any(|p| !p.is_finite()) {
        return Err(CameraSolveError::InvalidInput(
            "ground plane points must be finite".into(),
        ));
    }

    let origin = pts.iter().copied().fold(DVec3::ZERO, |a, b| a + b) / pts.len() as f64;

    let mut normal = if pts.len() == 3 {
        let cross = (pts[1] - pts[0]).cross(pts[2] - pts[0]);
        if cross.length_squared() < 1e-16 {
            return Err(CameraSolveError::InvalidInput(
                "selected 3 ground-plane points are collinear".into(),
            ));
        }
        cross.normalize()
    } else {
        let mut cov = [[0.0f64; 3]; 3];
        for p in &pts {
            let d = *p - origin;
            let a = d.to_array();
            for r in 0..3 {
                for c in 0..3 {
                    cov[r][c] += a[r] * a[c];
                }
            }
        }
        let (evals, evecs) = jacobi_symmetric_eigen::<3>(cov);
        if evals[1] < 1e-14 {
            return Err(CameraSolveError::InvalidInput(
                "selected ground-plane points are degenerate/collinear".into(),
            ));
        }
        DVec3::new(evecs[0][0], evecs[1][0], evecs[2][0]).normalize()
    };

    // Orient plane normal (`up`) toward the camera hemisphere so camera lies above the ground.
    let cam_pos = DVec3::from_array(reference_camera.position);
    if normal.dot(cam_pos - origin) < 0.0 {
        normal = -normal;
    }
    let up = normal;

    // Project camera's local +X (right) onto the ground plane for a natural horizontal basis.
    let r_w2c = row_major_to_mat3(reference_camera.rotation_w2c);
    let r_c2w = r_w2c.transpose();
    let cam_right = r_c2w.x_axis;
    let mut right = cam_right - up * cam_right.dot(up);
    if right.length_squared() < 1e-8 {
        let fallback = if up.x.abs() < 0.9 { DVec3::X } else { DVec3::Z };
        right = fallback - up * fallback.dot(up);
    }
    right = right.normalize();

    // Right-handed AE basis `(right, -up, forward)` with det = +1:
    // (+X right) x (+Y down = -up) = +Z forward.
    let forward = right.cross(-up).normalize();

    let rms_dist = (pts
        .iter()
        .map(|p| {
            let d = (*p - origin).dot(normal);
            d * d
        })
        .sum::<f64>()
        / pts.len() as f64)
        .sqrt();

    // Compute local plane orientation in pre-alignment world coordinates.
    let plane_basis = DMat3::from_cols(right, -up, forward);
    let q_plane = DQuat::from_mat3(&plane_basis).normalize();
    let (rz, ry, rx) = q_plane.to_euler(EulerRot::ZYX);
    let standing_orient = [rx.to_degrees(), ry.to_degrees(), rz.to_degrees()];

    // Flat floor orientation: rotate local XY quad by +90 deg around X so it lies on XZ plane.
    let q_flat = q_plane * DQuat::from_rotation_x(std::f64::consts::FRAC_PI_2);
    let (frz, fry, frx) = q_flat.to_euler(EulerRot::ZYX);
    let flat_orient = [frx.to_degrees(), fry.to_degrees(), frz.to_degrees()];

    Ok(GroundPlaneFit {
        origin: origin.to_array(),
        normal: normal.to_array(),
        right: right.to_array(),
        up: up.to_array(),
        forward: forward.to_array(),
        plane_rms_error: rms_dist,
        null_3d: PlaneTargetTransform {
            position: origin.to_array(),
            orientation: standing_orient,
            scale: [100.0, 100.0, 100.0],
        },
        text_3d: PlaneTargetTransform {
            position: origin.to_array(),
            orientation: standing_orient,
            scale: [100.0, 100.0, 100.0],
        },
        shadow_catcher: PlaneTargetTransform {
            position: origin.to_array(),
            orientation: flat_orient,
            scale: [100.0, 100.0, 100.0],
        },
    })
}

/// Aligns a solved camera trajectory and 3D point cloud to a ground plane defined by 3+ selected
/// 3D track points (identified by `point_ids` or explicit 3D coordinates).
///
/// After alignment:
/// - The ground-plane centroid sits at world origin `[0, 0, 0]`.
/// - The ground plane lies on `y = 0` (`XZ` plane) with AE-up normal `(0, -1, 0)`.
/// - All 2D reprojections are mathematically invariant under the similarity transform.
/// - `plane.null_3d`, `plane.text_3d`, and `plane.shadow_catcher` are emitted in the aligned world.
pub fn align_solve_to_ground_plane(
    solve: &CameraSolveResult,
    selected_points: &[[f64; 3]],
    target_world_distance: Option<f64>,
) -> Result<GroundPlaneAlignment, CameraSolveError> {
    let ref_cam = solve.poses.first().ok_or_else(|| {
        CameraSolveError::InvalidInput("camera solve contains no solved poses".into())
    })?;
    let raw_plane = fit_ground_plane(selected_points, ref_cam)?;

    let origin = DVec3::from_array(raw_plane.origin);
    let right = DVec3::from_array(raw_plane.right);
    let up = DVec3::from_array(raw_plane.up);
    let forward = DVec3::from_array(raw_plane.forward);

    // Proper rotation R_align in SO(3) mapping:
    //   right   -> +X (1, 0, 0)
    //   -up     -> +Y (0, 1, 0)  [so plane up normal maps to AE screen-up (0, -1, 0)]
    //   forward -> +Z (0, 0, 1)
    let r_align = row_major_to_mat3([
        right.x, right.y, right.z, -up.x, -up.y, -up.z, forward.x, forward.y, forward.z,
    ]);
    let r_align_t = r_align.transpose();

    let cam0_dist = (DVec3::from_array(ref_cam.position) - origin).length();
    let world_scale = match target_world_distance {
        Some(dist) if dist.is_finite() && dist > 0.0 && cam0_dist > 1e-6 => dist / cam0_dist,
        _ if cam0_dist > 1e-6 => DEFAULT_WORLD_SCALE_DISTANCE / cam0_dist,
        _ => 1.0,
    };

    let mut aligned_poses = Vec::with_capacity(solve.poses.len());
    let mut prev_orient: Option<[f64; 3]> = None;
    for p in &solve.poses {
        let old_pos = DVec3::from_array(p.position);
        let new_pos = (r_align * (old_pos - origin)) * world_scale;
        let old_r = row_major_to_mat3(p.rotation_w2c);
        let new_r = old_r * r_align_t;
        let new_t = -(new_r * new_pos);
        let mut orient = rotation_w2c_to_camera_orientation_deg(new_r);
        if let Some(prev) = prev_orient {
            orient = unwrap_euler_deg(prev, orient);
        }
        prev_orient = Some(orient);
        aligned_poses.push(SolvedCameraPose {
            frame: p.frame,
            position: new_pos.to_array(),
            orientation: orient,
            rotation_w2c: mat3_to_row_major(new_r),
            translation_w2c: new_t.to_array(),
            reprojection_rms_px: p.reprojection_rms_px,
            inlier_count: p.inlier_count,
        });
    }

    let aligned_points = solve
        .points_3d
        .iter()
        .map(|pt| {
            let old_x = DVec3::from_array(pt.position);
            let new_x = (r_align * (old_x - origin)) * world_scale;
            SolvedTrackPoint3D {
                id: pt.id,
                position: new_x.to_array(),
                mean_reprojection_error_px: pt.mean_reprojection_error_px,
                observations: pt.observations.clone(),
            }
        })
        .collect();

    let mut aligned_plane = raw_plane;
    aligned_plane.null_3d = PlaneTargetTransform {
        position: [0.0, 0.0, 0.0],
        orientation: [0.0, 0.0, 0.0],
        scale: [100.0, 100.0, 100.0],
    };
    aligned_plane.text_3d = PlaneTargetTransform {
        position: [0.0, 0.0, 0.0],
        orientation: [0.0, 0.0, 0.0],
        scale: [100.0, 100.0, 100.0],
    };
    aligned_plane.shadow_catcher = PlaneTargetTransform {
        position: [0.0, 0.0, 0.0],
        orientation: [90.0, 0.0, 0.0],
        scale: [100.0, 100.0, 100.0],
    };

    Ok(GroundPlaneAlignment {
        plane: aligned_plane,
        world_scale,
        aligned_solve: CameraSolveResult {
            width: solve.width,
            height: solve.height,
            start_frame: solve.start_frame,
            focal_length_px: solve.focal_length_px,
            focal_length_mm: solve.focal_length_mm,
            film_size_mm: solve.film_size_mm,
            principal_point: solve.principal_point,
            rms_reprojection_error_px: solve.rms_reprojection_error_px,
            extracted_track_count: solve.extracted_track_count,
            poses: aligned_poses,
            points_3d: aligned_points,
            estimated_memory_bytes: solve.estimated_memory_bytes,
        },
    })
}

/// Projects a 3D world point through a [`SolvedCameraPose`] into pixel coordinates `[u, v]`.
pub fn project_solved_point(
    pose: &SolvedCameraPose,
    world_point: [f64; 3],
    focal_length_px: f64,
    principal_point: [f64; 2],
) -> Option<[f64; 2]> {
    let r = row_major_to_mat3(pose.rotation_w2c);
    let t = DVec3::from_array(pose.translation_w2c);
    let pc = r * DVec3::from_array(world_point) + t;
    if pc.z <= 1e-6 || !pc.z.is_finite() {
        return None;
    }
    Some([
        principal_point[0] + focal_length_px * pc.x / pc.z,
        principal_point[1] + focal_length_px * pc.y / pc.z,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jacobi_and_svd_recover_exact_eigenstructure() {
        let m = DMat3::from_cols(
            DVec3::new(3.0, 1.0, -0.5),
            DVec3::new(-0.2, 2.0, 1.5),
            DVec3::new(0.7, -0.8, 4.0),
        );
        let (u, s, v) = svd_3x3(m);
        let recon = u * DMat3::from_diagonal(s) * v.transpose();
        for c in 0..3 {
            let diff = (m.col(c) - recon.col(c)).length();
            assert!(diff < 1e-11, "SVD reconstruction error {diff}");
        }
        assert!((u.transpose() * u - DMat3::IDENTITY).abs_diff_eq(DMat3::ZERO, 1e-11));
        assert!((v.transpose() * v - DMat3::IDENTITY).abs_diff_eq(DMat3::ZERO, 1e-11));
    }

    #[test]
    fn p3p_grunert_recovers_exact_camera_pose() {
        let gt_r = rodrigues_exp(DVec3::new(0.18, -0.35, 0.12));
        let gt_t = DVec3::new(0.4, -0.25, 4.2);
        let pts = [
            DVec3::new(-1.2, -0.6, 0.5),
            DVec3::new(1.5, -0.3, -0.4),
            DVec3::new(0.2, 1.1, 0.8),
        ];
        let bearings = [
            (gt_r * pts[0] + gt_t).normalize(),
            (gt_r * pts[1] + gt_t).normalize(),
            (gt_r * pts[2] + gt_t).normalize(),
        ];
        let solutions = solve_p3p_grunert(pts, bearings);
        assert!(!solutions.is_empty(), "P3P must return at least one pose");
        let matched = solutions.iter().any(|p| {
            let r_err = (p.r - gt_r).x_axis.length()
                + (p.r - gt_r).y_axis.length()
                + (p.r - gt_r).z_axis.length();
            let t_err = (p.t - gt_t).length();
            r_err < 1e-6 && t_err < 1e-6
        });
        assert!(matched, "none of the P3P roots matched ground truth");
    }

    #[test]
    fn camera_orientation_matches_scene3d_projection() {
        use editor_core::compose::Scene;
        use editor_core::project::{Project, SCHEMA_VERSION};
        use editor_core::scene3d::{evaluate_camera_3d, project_point_to_viewport};
        use editor_types::scene3d::{Camera3D, CameraNodeMode};
        use glam::{Mat4, Vec3};

        let r_w2c = rodrigues_exp(DVec3::new(0.22, -0.41, 0.08));
        let cam_pos = DVec3::new(180.0, -320.0, -950.0);
        let t_w2c = -(r_w2c * cam_pos);
        let orient = rotation_w2c_to_camera_orientation_deg(r_w2c);
        let f_px = 1280.0 * 35.0 / 36.0;

        let json = format!(
            r#"{{"schemaVersion":"{SCHEMA_VERSION}","metadata":{{"width":1280,"height":720,"fps":30}},"timeline":{{"tracks":[],"items":[],"transitions":[],"keyframes":[]}}}}"#
        );
        let project = Project::parse(&json).expect("parse");
        let scene = Scene::root(&project);
        let mut cam = Camera3D::with_defaults("cam-test", "t0", 0, 60, 1280.0);
        cam.mode = CameraNodeMode::OneNode;
        cam.position = cam_pos.to_array();
        cam.orientation = orient;
        cam.rotation = [0.0, 0.0, 0.0];
        cam.zoom_px = Some(f_px);

        let state = evaluate_camera_3d(&scene, &cam, 0);
        let view_proj = Mat4::from_cols_array(&state.view_proj);
        let solved = SolvedCameraPose {
            frame: 0,
            position: cam_pos.to_array(),
            orientation: orient,
            rotation_w2c: mat3_to_row_major(r_w2c),
            translation_w2c: t_w2c.to_array(),
            reprojection_rms_px: 0.0,
            inlier_count: 0,
        };

        for pt in [
            [0.0, 0.0, 0.0],
            [240.0, -120.0, 310.0],
            [-180.0, 90.0, 500.0],
        ] {
            let p_solver = project_solved_point(&solved, pt, f_px, [640.0, 360.0]).expect("front");
            let p_scene = project_point_to_viewport(
                view_proj,
                Vec3::new(pt[0] as f32, pt[1] as f32, pt[2] as f32),
                (1280.0, 720.0),
            )
            .expect("viewport");
            let err =
                (p_solver[0] - f64::from(p_scene[0])).hypot(p_solver[1] - f64::from(p_scene[1]));
            assert!(err < 0.05, "projection mismatch vs scene3d: {err} px");
        }
    }

    #[test]
    fn memory_budget_and_cancellation_are_enforced() {
        let blank = GrayFrame {
            width: 320,
            height: 180,
            data: vec![0.5; 320 * 180],
        };
        let frames = vec![blank.clone(), blank];
        let tiny_budget = MemoryBudget {
            ram_cache_bytes: 1024,
            ..MemoryBudget::default()
        };
        let err = solve_camera_track_frames(
            &frames,
            0,
            &CameraSolveConfig::default(),
            &tiny_budget,
            None,
            |_| {},
        )
        .expect_err("tight budget must refuse solve");
        assert!(matches!(err, CameraSolveError::MemoryBudgetExceeded { .. }));

        let cancel = AtomicBool::new(true);
        let err_cancel = solve_camera_track_frames(
            &frames,
            0,
            &CameraSolveConfig::default(),
            &MemoryBudget::default(),
            Some(&cancel),
            |_| {},
        )
        .expect_err("pre-cancelled token must abort solve");
        assert_eq!(err_cancel, CameraSolveError::Cancelled);
    }
}
