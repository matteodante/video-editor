use std::sync::atomic::AtomicBool;

use glam::{DMat3, DVec3};

use super::linalg::{mat3_to_row_major, rodrigues_exp, svd_3x3};
use super::pnp::solve_p3p_grunert;
use super::*;
use crate::ram_cache::MemoryBudget;
use crate::tracker::GrayFrame;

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
    use editor_core::scene3d::project_point_to_viewport;
    use editor_core::scene3d_camera::evaluate_camera_3d;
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
        let err = (p_solver[0] - f64::from(p_scene[0])).hypot(p_solver[1] - f64::from(p_scene[1]));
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
