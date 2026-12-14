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

mod bundle;
mod features;
mod ground_plane;
mod linalg;
mod pnp;
mod sfm;
#[cfg(test)]
mod tests;
mod two_view;
mod types;

pub use ground_plane::{align_solve_to_ground_plane, fit_ground_plane, project_solved_point};
pub use linalg::{camera_orientation_deg_to_rotation_w2c, rotation_w2c_to_camera_orientation_deg};
pub use sfm::{solve_camera_track_frames, solve_camera_track_video};
pub use types::{
    CameraSolveConfig, CameraSolveError, CameraSolveProgress, CameraSolveResult,
    DEFAULT_FILM_SIZE_MM, DEFAULT_WORLD_SCALE_DISTANCE, FocalLengthMode, GroundPlaneAlignment,
    GroundPlaneFit, PlaneTargetTransform, SolvedCameraPose, SolvedTrackPoint3D, TrackObservation2D,
    estimate_solve_memory_bytes,
};
