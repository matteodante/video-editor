use glam::{DMat3, DQuat, DVec3, EulerRot};

use super::linalg::{
    jacobi_symmetric_eigen, mat3_to_row_major, rotation_w2c_to_camera_orientation_deg,
    row_major_to_mat3, unwrap_euler_deg,
};
use super::types::{
    CameraSolveError, CameraSolveResult, DEFAULT_WORLD_SCALE_DISTANCE, GroundPlaneAlignment,
    GroundPlaneFit, PlaneTargetTransform, SolvedCameraPose, SolvedTrackPoint3D,
};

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

    let cam_pos = DVec3::from_array(reference_camera.position);
    if normal.dot(cam_pos - origin) < 0.0 {
        normal = -normal;
    }
    let up = normal;

    let r_w2c = row_major_to_mat3(reference_camera.rotation_w2c);
    let r_c2w = r_w2c.transpose();
    let cam_right = r_c2w.x_axis;
    let mut right = cam_right - up * cam_right.dot(up);
    if right.length_squared() < 1e-8 {
        let fallback = if up.x.abs() < 0.9 { DVec3::X } else { DVec3::Z };
        right = fallback - up * fallback.dot(up);
    }
    right = right.normalize();

    // Right-handed AE basis `(right, -up, forward)` with det = +1: (+X right) x (+Y down = -up) = +Z forward.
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

    let plane_basis = DMat3::from_cols(right, -up, forward);
    let q_plane = DQuat::from_mat3(&plane_basis).normalize();
    let (rz, ry, rx) = q_plane.to_euler(EulerRot::ZYX);
    let standing_orient = [rx.to_degrees(), ry.to_degrees(), rz.to_degrees()];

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

    // Proper rotation R_align in SO(3) mapping right -> +X, -up -> +Y (so plane up -> AE screen-up (0, -1, 0)), forward -> +Z.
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
