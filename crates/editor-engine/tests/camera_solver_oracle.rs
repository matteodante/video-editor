#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

use std::time::Instant;

use editor_core::commands::{
    Command, GroundPlaneSpawnKind, GroundPlaneSpawnSpec, SolvedCameraKeyframe,
};
use editor_core::compose::Scene;
use editor_core::project::{Project, SCHEMA_VERSION};
use editor_core::scene3d::project_point_to_viewport;
use editor_core::scene3d_camera::evaluate_camera_3d;
use editor_core::session::Session;
use editor_engine::camera_solver::{
    CameraSolveConfig, FocalLengthMode, align_solve_to_ground_plane, project_solved_point,
    solve_camera_track_frames,
};
use editor_engine::ram_cache::MemoryBudget;
use editor_engine::tracker::GrayFrame;
use glam::{DMat3, DVec3, Mat4, Vec3};

#[derive(Clone, Copy)]
struct GtCamera {
    eye: DVec3,
    /// World-to-camera rotation (AE convention: +X right, +Y down, +Z forward).
    r_w2c: DMat3,
    t_w2c: DVec3,
    focal_px: f64,
    cx: f64,
    cy: f64,
}

impl GtCamera {
    fn look_at(eye: DVec3, target: DVec3, roll_rad: f64, focal_px: f64, w: u32, h: u32) -> Self {
        let forward = (target - eye).normalize();
        // AE screen-up is -Y.
        let world_up = DVec3::NEG_Y;
        let right0 = forward.cross(world_up).normalize();
        let down0 = forward.cross(right0).normalize();
        let c = roll_rad.cos();
        let s = roll_rad.sin();
        let right = right0 * c + down0 * s;
        let down = -right0 * s + down0 * c;
        // R_w2c rows are [right, down, forward].
        let r_w2c = DMat3::from_cols(
            DVec3::new(right.x, down.x, forward.x),
            DVec3::new(right.y, down.y, forward.y),
            DVec3::new(right.z, down.z, forward.z),
        );
        let t_w2c = -(r_w2c * eye);
        Self {
            eye,
            r_w2c,
            t_w2c,
            focal_px,
            cx: f64::from(w) * 0.5,
            cy: f64::from(h) * 0.5,
        }
    }

    fn project(&self, p: DVec3) -> Option<[f64; 2]> {
        let pc = self.r_w2c * p + self.t_w2c;
        if pc.z <= 1e-4 {
            return None;
        }
        Some([
            self.cx + self.focal_px * pc.x / pc.z,
            self.cy + self.focal_px * pc.y / pc.z,
        ])
    }
}

#[derive(Clone, Copy)]
struct Box3D {
    min: DVec3,
    max: DVec3,
    seed: f64,
}

impl Box3D {
    fn intersect(&self, origin: DVec3, inv_dir: DVec3) -> Option<(f64, i32)> {
        let tx1 = (self.min.x - origin.x) * inv_dir.x;
        let tx2 = (self.max.x - origin.x) * inv_dir.x;
        let mut tmin = tx1.min(tx2);
        let mut tmax = tx1.max(tx2);
        let mut face = if tx1 < tx2 { 0 } else { 1 };

        let ty1 = (self.min.y - origin.y) * inv_dir.y;
        let ty2 = (self.max.y - origin.y) * inv_dir.y;
        let tymin = ty1.min(ty2);
        let tymax = ty1.max(ty2);
        if tymin > tmin {
            tmin = tymin;
            face = if ty1 < ty2 { 2 } else { 3 };
        }
        tmax = tmax.min(tymax);

        let tz1 = (self.min.z - origin.z) * inv_dir.z;
        let tz2 = (self.max.z - origin.z) * inv_dir.z;
        let tzmin = tz1.min(tz2);
        let tzmax = tz1.max(tz2);
        if tzmin > tmin {
            tmin = tzmin;
            face = if tz1 < tz2 { 4 } else { 5 };
        }
        tmax = tmax.min(tzmax);

        if tmax >= tmin.max(1e-3) && tmin > 1e-3 {
            Some((tmin, face))
        } else {
            None
        }
    }
}

fn synthetic_boxes() -> Vec<Box3D> {
    // Ground plane is y = 0; boxes rise upward into negative AE Y.
    vec![
        Box3D {
            min: DVec3::new(-2.8, -1.6, 1.4),
            max: DVec3::new(-1.3, 0.0, 2.9),
            seed: 1.3,
        },
        Box3D {
            min: DVec3::new(1.5, -2.1, 1.0),
            max: DVec3::new(3.1, 0.0, 2.5),
            seed: 2.7,
        },
        Box3D {
            min: DVec3::new(-0.7, -1.1, 3.2),
            max: DVec3::new(0.8, 0.0, 4.6),
            seed: 4.1,
        },
        Box3D {
            min: DVec3::new(-3.6, -2.3, -1.5),
            max: DVec3::new(-2.2, 0.0, -0.1),
            seed: 5.5,
        },
        Box3D {
            min: DVec3::new(2.2, -1.4, -1.8),
            max: DVec3::new(3.6, 0.0, -0.4),
            seed: 6.9,
        },
        Box3D {
            min: DVec3::new(-1.9, -0.8, -2.6),
            max: DVec3::new(-0.6, 0.0, -1.5),
            seed: 8.2,
        },
    ]
}

/// Smooth band-limited high-contrast corner pattern with rich Shi-Tomasi corners and zero aliasing.
#[inline]
fn procedural_pattern(u: f64, v: f64, freq: f64, seed: f64) -> f64 {
    let su = (u * freq + seed).sin();
    let sv = (v * freq + seed * 1.7).sin();
    let su2 = (u * freq * 2.13 + seed * 0.6).cos();
    let sv2 = (v * freq * 1.91 - seed * 0.9).cos();
    let checker = (su * sv * 3.2).tanh();
    let fine = (su2 * sv2 * 2.4).tanh();
    let diag = ((u + v) * freq * 0.77 + seed).sin() * ((u - v) * freq * 0.83).cos();
    (0.5 + 0.28 * checker + 0.14 * fine + 0.08 * diag).clamp(0.05, 0.95)
}

/// Ray-casts a single synthetic grayscale frame from `cam` over the ground plane + 3D parallax boxes.
fn render_synthetic_frame(cam: &GtCamera, boxes: &[Box3D], w: u32, h: u32) -> GrayFrame {
    let wu = w as usize;
    let hu = h as usize;
    let mut data = vec![0.0f32; wu * hu];
    let r_c2w = cam.r_w2c.transpose();
    let inv_f = 1.0 / cam.focal_px;

    for y in 0..hu {
        let dy = (y as f64 - cam.cy) * inv_f;
        let row = &mut data[y * wu..(y + 1) * wu];
        for (x, pixel) in row.iter_mut().enumerate() {
            let dx = (x as f64 - cam.cx) * inv_f;
            let dir = r_c2w * DVec3::new(dx, dy, 1.0);
            let inv_dir = DVec3::new(
                if dir.x.abs() > 1e-9 { 1.0 / dir.x } else { 1e9 },
                if dir.y.abs() > 1e-9 { 1.0 / dir.y } else { 1e9 },
                if dir.z.abs() > 1e-9 { 1.0 / dir.z } else { 1e9 },
            );

            // Ground plane y = 0 hit
            let mut best_t = f64::INFINITY;
            let mut hit_box: Option<(usize, i32)> = None;
            if dir.y > 1e-5 {
                let tg = -cam.eye.y / dir.y;
                if tg > 1e-3 && tg < 80.0 {
                    best_t = tg;
                }
            }

            // 3D parallax boxes
            for (bi, b) in boxes.iter().enumerate() {
                if let Some((tb, face)) = b.intersect(cam.eye, inv_dir)
                    && tb < best_t
                {
                    best_t = tb;
                    hit_box = Some((bi, face));
                }
            }

            let val = if let Some((bi, face)) = hit_box {
                let p = cam.eye + dir * best_t;
                let (u, v, shade) = match face {
                    0 | 1 => (p.z, p.y, 0.85),
                    2 | 3 => (p.x, p.z, 1.0),
                    _ => (p.x, p.y, 0.72),
                };
                let pat = procedural_pattern(u, v, 3.8, boxes[bi].seed);
                (pat * shade).clamp(0.05, 0.98)
            } else if best_t.is_finite() {
                let p = cam.eye + dir * best_t;
                let dist_fade = 1.0 / (1.0 + 0.001 * best_t * best_t);
                // Smooth anti-aliased ground-plane fiducial grid & circular dot markers on y = 0.
                let tx = (p.x * 1.4).sin();
                let tz = (p.z * 1.4).sin();
                let tiles = (tx * tz * 3.5).tanh();
                let mx = (p.x * 1.4 + 0.7).rem_euclid(1.0) - 0.5;
                let mz = (p.z * 1.4 + 0.7).rem_euclid(1.0) - 0.5;
                let dot = (-(mx * mx + mz * mz) / 0.025).exp();
                let pat = (0.58 + 0.28 * tiles - 0.36 * dot).clamp(0.05, 0.96);
                0.5 * (1.0 - dist_fade) + pat * dist_fade
            } else {
                // Textured sky backdrop wall at z = 25 for upper-frame features
                let t_sky = (25.0 - cam.eye.z) / dir.z.abs().max(0.2);
                let p = cam.eye + dir * t_sky;
                0.35 + 0.35 * procedural_pattern(p.x, p.y, 0.65, 11.0)
            };
            *pixel = val as f32;
        }
    }

    GrayFrame {
        width: w,
        height: h,
        data,
    }
}

/// Checks whether a camera-0 ray at pixel `uv` (and its 5 px patch neighborhood) hits the ground
/// plane `y = 0` cleanly without straddling a 3D box occlusion edge, returning the exact
/// ground-truth 3D hit point on `y = 0`.
fn raycast_ground_point(cam: &GtCamera, boxes: &[Box3D], uv: [f64; 2]) -> Option<DVec3> {
    let hit_ground_only = |pt_uv: [f64; 2]| -> Option<DVec3> {
        let r_c2w = cam.r_w2c.transpose();
        let dir = r_c2w
            * DVec3::new(
                (pt_uv[0] - cam.cx) / cam.focal_px,
                (pt_uv[1] - cam.cy) / cam.focal_px,
                1.0,
            );
        if dir.y <= 1e-4 {
            return None;
        }
        let tg = -cam.eye.y / dir.y;
        if tg <= 1e-3 || tg > 25.0 {
            return None;
        }
        let inv_dir = DVec3::new(
            if dir.x.abs() > 1e-9 { 1.0 / dir.x } else { 1e9 },
            if dir.y.abs() > 1e-9 { 1.0 / dir.y } else { 1e9 },
            if dir.z.abs() > 1e-9 { 1.0 / dir.z } else { 1e9 },
        );
        for b in boxes {
            if let Some((tb, _)) = b.intersect(cam.eye, inv_dir)
                && tb < tg - 1e-3
            {
                return None;
            }
        }
        let p = cam.eye + dir * tg;
        (p.x.abs() < 6.0 && p.z.abs() < 6.0).then_some(DVec3::new(p.x, 0.0, p.z))
    };

    let center = hit_ground_only(uv)?;
    for [dx, dy] in [[-5.0, -5.0], [5.0, -5.0], [-5.0, 5.0], [5.0, 5.0]] {
        hit_ground_only([uv[0] + dx, uv[1] + dy])?;
    }
    Some(center)
}

fn build_orbit_cameras(num_frames: usize, w: u32, h: u32, focal_mm: f64) -> Vec<GtCamera> {
    let focal_px = f64::from(w) * focal_mm / 36.0;
    let target = DVec3::new(0.0, -0.45, 0.3);
    (0..num_frames)
        .map(|i| {
            let t = i as f64 / (num_frames - 1).max(1) as f64;
            let yaw = -0.30 + 0.62 * t; // ~35.5 deg smooth orbit
            let radius = 9.0 - 0.8 * (t * std::f64::consts::PI).sin();
            let height = 3.6 + 0.35 * (t * std::f64::consts::TAU).sin();
            let eye = DVec3::new(
                radius * yaw.sin() + 0.5 * t,
                -height,
                -radius * yaw.cos() + 0.3 * t,
            );
            let roll = 0.03 * (t * std::f64::consts::PI).sin();
            GtCamera::look_at(eye, target, roll, focal_px, w, h)
        })
        .collect()
}

/// Computes exact proper Sim(3) alignment `(scale, R_sim in SO(3), t_sim)` aligning solved
/// camera poses `(R_w2c_solved, C_solved)` to ground-truth `(R_w2c_gt, C_gt)`.
///
/// Using the chordal mean of `R_gt^T * R_solved` projected onto `SO(3)` avoids the planar-arc
/// reflection ambiguity of position-only Procrustes while enforcing a single global similarity
/// transform across both rotations and translations.
fn align_trajectory_sim3(
    solved_rot_w2c: &[DMat3],
    solved_centers: &[DVec3],
    gt_rot_w2c: &[DMat3],
    gt_centers: &[DVec3],
) -> (f64, DMat3, DVec3) {
    assert_eq!(solved_centers.len(), gt_centers.len());
    let mut m = DMat3::ZERO;
    for (rs, rg) in solved_rot_w2c.iter().zip(gt_rot_w2c.iter()) {
        // R_solved * R_sim^T = R_gt  =>  R_sim = R_gt^T * R_solved
        m += rg.transpose() * *rs;
    }

    // Project `m` onto SO(3) via polar SVD (M = U * S * V^T => R_sim = U * diag(1, 1, sign) * V^T).
    let mtm = m.transpose() * m;
    let mut a_sym = [
        [mtm.x_axis.x, mtm.y_axis.x, mtm.z_axis.x],
        [mtm.x_axis.y, mtm.y_axis.y, mtm.z_axis.y],
        [mtm.x_axis.z, mtm.y_axis.z, mtm.z_axis.z],
    ];
    let mut v_mat = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..50 {
        for p in 0..3 {
            for q in (p + 1)..3 {
                let apq = a_sym[p][q];
                if apq.abs() < 1e-15 {
                    continue;
                }
                let tau = (a_sym[q][q] - a_sym[p][p]) / (2.0 * apq);
                let t = if tau >= 0.0 {
                    1.0 / (tau + (1.0 + tau * tau).sqrt())
                } else {
                    -1.0 / (-tau + (1.0 + tau * tau).sqrt())
                };
                let c = 1.0 / (1.0 + t * t).sqrt();
                let s = t * c;
                a_sym[p][p] -= t * apq;
                a_sym[q][q] += t * apq;
                a_sym[p][q] = 0.0;
                a_sym[q][p] = 0.0;
                for r in 0..3 {
                    if r != p && r != q {
                        let arp = a_sym[r][p];
                        let arq = a_sym[r][q];
                        a_sym[r][p] = c * arp - s * arq;
                        a_sym[p][r] = a_sym[r][p];
                        a_sym[r][q] = s * arp + c * arq;
                        a_sym[q][r] = a_sym[r][q];
                    }
                    let vrp = v_mat[r][p];
                    let vrq = v_mat[r][q];
                    v_mat[r][p] = c * vrp - s * vrq;
                    v_mat[r][q] = s * vrp + c * vrq;
                }
            }
        }
    }
    let mut order = [0usize, 1, 2];
    order.sort_by(|&i, &j| a_sym[j][j].total_cmp(&a_sym[i][i]));
    let v0 = DVec3::new(v_mat[0][order[0]], v_mat[1][order[0]], v_mat[2][order[0]]).normalize();
    let v1 = DVec3::new(v_mat[0][order[1]], v_mat[1][order[1]], v_mat[2][order[1]]).normalize();
    let v2 = v0.cross(v1).normalize();
    let v = DMat3::from_cols(v0, v1, v2);

    let u0 = (m * v0).normalize();
    let u1_raw = m * v1;
    let u1 = (u1_raw - u0 * u1_raw.dot(u0)).normalize();
    let u2 = u0.cross(u1).normalize();
    // Both det(U) = +1 and det(V) = +1, so R_sim = U * V^T is guaranteed in SO(3).
    let r_sim = DMat3::from_cols(u0, u1, u2) * v.transpose();

    let n = solved_centers.len() as f64;
    let ms = solved_centers
        .iter()
        .copied()
        .fold(DVec3::ZERO, |a, b| a + b)
        / n;
    let md = gt_centers.iter().copied().fold(DVec3::ZERO, |a, b| a + b) / n;

    let mut num = 0.0;
    let mut den = 0.0;
    for (s, d) in solved_centers.iter().zip(gt_centers.iter()) {
        let rs = r_sim * (*s - ms);
        num += (*d - md).dot(rs);
        den += (*s - ms).length_squared();
    }
    let scale = (num / den.max(1e-12)).abs().max(1e-9);
    let t_sim = md - r_sim * (ms * scale);
    (scale, r_sim, t_sim)
}

fn rotation_angle_deg(a: DMat3, b: DMat3) -> f64 {
    let diff = a.transpose() * b;
    let tr = diff.x_axis.x + diff.y_axis.y + diff.z_axis.z;
    (((tr - 1.0) * 0.5).clamp(-1.0, 1.0)).acos().to_degrees()
}

fn row_major_to_mat3(a: [f64; 9]) -> DMat3 {
    DMat3::from_cols(
        DVec3::new(a[0], a[3], a[6]),
        DVec3::new(a[1], a[4], a[7]),
        DVec3::new(a[2], a[5], a[8]),
    )
}

#[test]
fn synthetic_3d_orbit_oracle_solves_subpixel_trajectory_ground_plane_and_session_roundtrip() {
    let width = 640u32;
    let height = 360u32;
    let num_frames = 61usize;
    let focal_mm = 35.0;
    let boxes = synthetic_boxes();
    let gt_cams = build_orbit_cameras(num_frames, width, height, focal_mm);

    let frames: Vec<GrayFrame> = gt_cams
        .iter()
        .map(|cam| render_synthetic_frame(cam, &boxes, width, height))
        .collect();

    let config = CameraSolveConfig {
        focal_mode: FocalLengthMode::FixedMm {
            focal_length_mm: focal_mm,
        },
        max_features: 220,
        ..CameraSolveConfig::default()
    };

    let mut stages_seen = Vec::new();
    let solve =
        solve_camera_track_frames(&frames, 0, &config, &MemoryBudget::default(), None, |p| {
            assert!((0.0..=1.0).contains(&p.progress));
            if stages_seen.last().map(String::as_str) != Some(p.stage.as_str()) {
                stages_seen.push(p.stage);
            }
        })
        .expect("SfM solve should succeed on textured 3D orbit");

    assert_eq!(solve.poses.len(), num_frames);
    assert!(
        solve.points_3d.len() >= 40,
        "expected dense 3D point cloud, got {}",
        solve.points_3d.len()
    );
    assert!(
        solve.rms_reprojection_error_px < 1.0,
        "global RMS reprojection error {:.4} px must be < 1.0 px",
        solve.rms_reprojection_error_px
    );
    for pose in &solve.poses {
        assert!(
            pose.reprojection_rms_px < 1.0,
            "frame {} RMS {:.4} px must be < 1.0 px",
            pose.frame,
            pose.reprojection_rms_px
        );
    }

    // Compare solved camera trajectory against ground truth up to Sim(3) similarity gauge.
    let solved_rots: Vec<DMat3> = solve
        .poses
        .iter()
        .map(|p| row_major_to_mat3(p.rotation_w2c))
        .collect();
    let gt_rots: Vec<DMat3> = gt_cams.iter().map(|c| c.r_w2c).collect();
    let solved_centers: Vec<DVec3> = solve
        .poses
        .iter()
        .map(|p| DVec3::from_array(p.position))
        .collect();
    let gt_centers: Vec<DVec3> = gt_cams.iter().map(|c| c.eye).collect();
    let (sim_scale, sim_r, sim_t) =
        align_trajectory_sim3(&solved_rots, &solved_centers, &gt_rots, &gt_centers);

    let mut traj_span = 0.0f64;
    for i in 0..gt_centers.len() {
        for j in (i + 1)..gt_centers.len() {
            traj_span = traj_span.max((gt_centers[i] - gt_centers[j]).length());
        }
    }

    let gt_sweep = rotation_angle_deg(gt_rots[0], gt_rots[num_frames - 1]);
    let solved_sweep = rotation_angle_deg(solved_rots[0], solved_rots[num_frames - 1]);
    let gt_0_30 = rotation_angle_deg(gt_rots[0], gt_rots[30]);
    let solved_0_30 = rotation_angle_deg(solved_rots[0], solved_rots[30]);
    println!(
        "  sweep 0->60: gt={gt_sweep:.2}deg solved={solved_sweep:.2}deg | 0->30: gt={gt_0_30:.2}deg solved={solved_0_30:.2}deg | det(sim_r)={:.3}",
        sim_r.determinant()
    );
    let mut max_rot_err_deg = 0.0f64;
    let mut trans_sq_sum = 0.0f64;
    for i in 0..num_frames {
        let c_aligned = sim_r * (solved_centers[i] * sim_scale) + sim_t;
        let t_err = (c_aligned - gt_centers[i]).length();
        trans_sq_sum += t_err * t_err;

        // Solved R_w2c maps solved-world -> cam; under X_gt = s*R_sim*X_solved + t_sim,
        // R_w2c_aligned = R_w2c_solved * R_sim^T should match gt_cams[i].r_w2c.
        let r_solved = row_major_to_mat3(solve.poses[i].rotation_w2c);
        let r_aligned = r_solved * sim_r.transpose();
        let rot_err = rotation_angle_deg(r_aligned, gt_cams[i].r_w2c);
        if i % 10 == 0 {
            println!(
                "  frame {i:2}: rot_err={rot_err:.4}deg t_err={t_err:.4} inliers={} rms={:.3}",
                solve.poses[i].inlier_count, solve.poses[i].reprojection_rms_px
            );
        }
        max_rot_err_deg = max_rot_err_deg.max(rot_err);
    }
    let norm_trans_err = (trans_sq_sum / num_frames as f64).sqrt() / traj_span.max(1e-6);

    println!(
        "[camera_solver_oracle 61f 360p] rms={:.4}px max_frame_rms={:.4}px max_rot_err={:.4}deg norm_trans_err={:.4}% points_3d={}",
        solve.rms_reprojection_error_px,
        solve
            .poses
            .iter()
            .map(|p| p.reprojection_rms_px)
            .fold(0.0f64, f64::max),
        max_rot_err_deg,
        norm_trans_err * 100.0,
        solve.points_3d.len()
    );

    assert!(
        max_rot_err_deg < 1.0,
        "max camera rotation error {max_rot_err_deg:.4} deg must be < 1.0 deg"
    );
    assert!(
        norm_trans_err < 0.02,
        "normalized translation error {:.4}% must be < 2%",
        norm_trans_err * 100.0
    );

    // Select 3 well-spread reconstructed track points lying cleanly on the true ground plane (y = 0).
    let mut ground_candidates: Vec<([f64; 3], DVec3, usize)> = Vec::new();
    for pt in &solve.points_3d {
        if pt.observations.len() < 25 || pt.mean_reprojection_error_px > 0.6 {
            continue;
        }
        if let Some(first_obs) = pt.observations.first()
            && let Some(cam) = gt_cams.get(first_obs.frame as usize)
            && let Some(gt_ground) = raycast_ground_point(cam, &boxes, first_obs.position)
            && gt_ground.x.abs() < 4.5
            && gt_ground.z.abs() < 4.5
        {
            ground_candidates.push((pt.position, gt_ground, pt.observations.len()));
        }
    }
    ground_candidates.sort_by_key(|a| std::cmp::Reverse(a.2));
    assert!(
        ground_candidates.len() >= 3,
        "expected >= 3 long-lived ground-plane track points, got {}",
        ground_candidates.len()
    );

    // Pick 3 of the longest-lived ground points maximizing triangle area for stable plane normal recovery.
    let mut best_tri = (0usize, 1usize, 2usize);
    let mut best_area = 0.0f64;
    let lim = ground_candidates.len().min(14);
    for i in 0..lim {
        for j in (i + 1)..lim {
            for k in (j + 1)..lim {
                let a = ground_candidates[i].1;
                let b = ground_candidates[j].1;
                let c = ground_candidates[k].1;
                let area = (b - a).cross(c - a).length();
                if area > best_area {
                    best_area = area;
                    best_tri = (i, j, k);
                }
            }
        }
    }
    let selected_solved = [
        ground_candidates[best_tri.0].0,
        ground_candidates[best_tri.1].0,
        ground_candidates[best_tri.2].0,
    ];

    let aligned = align_solve_to_ground_plane(&solve, &selected_solved, Some(1000.0))
        .expect("ground plane alignment");

    // Verify recovered ground-plane normal matches true Y-up (AE -Y) within < 1.0 deg.
    let solved_normal_gt = (sim_r * DVec3::from_array(aligned.plane.normal)).normalize();
    let true_up = DVec3::NEG_Y;
    let normal_err_deg = solved_normal_gt
        .dot(true_up)
        .clamp(-1.0, 1.0)
        .acos()
        .to_degrees();
    println!(
        "[camera_solver_oracle ground] candidates={} area={best_area:.3} normal_err={normal_err_deg:.4}deg",
        ground_candidates.len()
    );
    assert!(
        normal_err_deg < 1.0,
        "ground plane normal error {normal_err_deg:.4} deg must be < 1.0 deg"
    );

    // Anchor the ground-truth floor point directly beneath the placed 3D target at frame 0,
    // then verify the solved 3D target stays locked onto that physical ground point with
    // < 1.0 px slide across frames 0, 30, and 60.
    let target_uv0 = project_solved_point(
        &aligned.aligned_solve.poses[0],
        aligned.plane.null_3d.position,
        aligned.aligned_solve.focal_length_px,
        aligned.aligned_solve.principal_point,
    )
    .expect("aligned target visible at frame 0");
    let gt_floor_anchor =
        raycast_ground_point(&gt_cams[0], &boxes, target_uv0).unwrap_or_else(|| {
            let r_c2w = gt_cams[0].r_w2c.transpose();
            let dir = r_c2w
                * DVec3::new(
                    (target_uv0[0] - gt_cams[0].cx) / gt_cams[0].focal_px,
                    (target_uv0[1] - gt_cams[0].cy) / gt_cams[0].focal_px,
                    1.0,
                );
            let tg = -gt_cams[0].eye.y / dir.y;
            let p = gt_cams[0].eye + dir * tg;
            DVec3::new(p.x, 0.0, p.z)
        });

    for &check_frame in &[0usize, 30, 60] {
        let gt_uv = gt_cams[check_frame]
            .project(gt_floor_anchor)
            .expect("gt visible");
        let solved_uv = project_solved_point(
            &aligned.aligned_solve.poses[check_frame],
            aligned.plane.null_3d.position,
            aligned.aligned_solve.focal_length_px,
            aligned.aligned_solve.principal_point,
        )
        .expect("aligned visible");
        let slide_px = (solved_uv[0] - gt_uv[0]).hypot(solved_uv[1] - gt_uv[1]);
        println!("  ground target slide frame {check_frame:2}: {slide_px:.4} px");
        assert!(
            slide_px < 1.0,
            "ground-plane target slide at frame {check_frame} was {slide_px:.4} px (must be < 1.0 px)"
        );
    }

    // Bake into an editor-core Session via atomic ApplyCameraSolve and verify scene3d projection + undo/redo!
    let proj_json = format!(
        r#"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": {width}, "height": {height}, "fps": 30}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                "items": [],
                "transitions": [],
                "keyframes": []
            }}
        }}"#
    );
    let project = Project::parse(&proj_json).expect("parse");
    let mut session = Session::new(project, 0);

    let keyframes: Vec<SolvedCameraKeyframe> = aligned
        .aligned_solve
        .poses
        .iter()
        .map(|p| SolvedCameraKeyframe {
            frame: p.frame,
            position: p.position,
            orientation: p.orientation,
            zoom_px: Some(aligned.aligned_solve.focal_length_px),
        })
        .collect();

    session
        .apply(
            Command::ApplyCameraSolve {
                composition_id: None,
                camera_id: "cam-sfm-oracle".into(),
                camera_name: Some("Solved Orbit Camera".into()),
                track_id: Some("t0".into()),
                from: 0,
                duration_in_frames: num_frames as i64,
                focal_length_mm: aligned.aligned_solve.focal_length_mm,
                film_size_mm: Some(aligned.aligned_solve.film_size_mm),
                zoom_px: Some(aligned.aligned_solve.focal_length_px),
                keyframes,
                spawn_target: Some(Box::new(GroundPlaneSpawnSpec {
                    id: "ground-null-oracle".into(),
                    track_id: Some("t0".into()),
                    kind: GroundPlaneSpawnKind::Null,
                    position: aligned.plane.null_3d.position,
                    orientation: aligned.plane.null_3d.orientation,
                    scale: aligned.plane.null_3d.scale,
                })),
                timeline_frames: true,
            },
            None,
        )
        .expect("applyCameraSolve");

    let scene = Scene::root(session.project());
    let cam3d = &session.project().timeline.cameras()[0];
    for &check_frame in &[0usize, 30, 60] {
        let state = evaluate_camera_3d(&scene, cam3d, check_frame as i64);
        let vp = Mat4::from_cols_array(&state.view_proj);
        let projected = project_point_to_viewport(vp, Vec3::ZERO, (width as f32, height as f32))
            .expect("scene3d projects origin");
        let gt_uv = gt_cams[check_frame]
            .project(gt_floor_anchor)
            .expect("gt visible");
        let slide_px =
            (f64::from(projected[0]) - gt_uv[0]).hypot(f64::from(projected[1]) - gt_uv[1]);
        assert!(
            slide_px < 1.0,
            "scene3d Camera3D projection slide at frame {check_frame} was {slide_px:.4} px"
        );
    }

    // Exact single-step undo & redo round-trip.
    session.undo(None).expect("undo");
    assert!(session.project().timeline.cameras().is_empty());
    assert!(session.project().timeline.layers().is_empty());
    session.redo(None).expect("redo");
    assert_eq!(session.project().timeline.cameras().len(), 1);
    assert_eq!(session.project().timeline.layers().len(), 1);
}

#[test]
fn auto_focal_length_bundle_adjustment_converges_subpixel() {
    let width = 480u32;
    let height = 270u32;
    let num_frames = 31usize;
    let true_focal_mm = 32.0;
    let boxes = synthetic_boxes();
    let gt_cams = build_orbit_cameras(num_frames, width, height, true_focal_mm);
    let frames: Vec<GrayFrame> = gt_cams
        .iter()
        .map(|cam| render_synthetic_frame(cam, &boxes, width, height))
        .collect();

    // Start from an intentionally offset 45mm guess and let Auto BA refine focal length.
    let config = CameraSolveConfig {
        focal_mode: FocalLengthMode::Auto,
        initial_focal_px_hint: Some(f64::from(width) * 45.0 / 36.0),
        max_features: 180,
        ..CameraSolveConfig::default()
    };

    let solve =
        solve_camera_track_frames(&frames, 0, &config, &MemoryBudget::default(), None, |_| {})
            .expect("auto focal solve");

    assert!(
        solve.rms_reprojection_error_px < 1.0,
        "auto-focal RMS {:.4} px must be < 1.0 px",
        solve.rms_reprojection_error_px
    );
    let focal_err_pct = (solve.focal_length_mm - true_focal_mm).abs() / true_focal_mm;
    assert!(
        focal_err_pct < 0.12,
        "auto-estimated focal {:.2} mm too far from true {true_focal_mm:.2} mm ({:.1}%)",
        solve.focal_length_mm,
        focal_err_pct * 100.0
    );
}

#[test]
#[ignore = "needs --release and an uncontended machine"]
fn benchmark_120_frame_1080p_3d_camera_solve() {
    let width = 1920u32;
    let height = 1080u32;
    let num_frames = 120usize;
    let focal_mm = 35.0;
    let boxes = synthetic_boxes();
    let gt_cams = build_orbit_cameras(num_frames, width, height, focal_mm);

    let t_render = Instant::now();
    let frames: Vec<GrayFrame> = gt_cams
        .iter()
        .map(|cam| render_synthetic_frame(cam, &boxes, width, height))
        .collect();
    let render_secs = t_render.elapsed().as_secs_f64();

    let config = CameraSolveConfig {
        focal_mode: FocalLengthMode::FixedMm {
            focal_length_mm: focal_mm,
        },
        max_features: 220,
        ..CameraSolveConfig::default()
    };
    let budget = MemoryBudget::default();

    let t_solve = Instant::now();
    let solve = solve_camera_track_frames(&frames, 0, &config, &budget, None, |_| {})
        .expect("120-frame 1080p camera solve");
    let solve_secs = t_solve.elapsed().as_secs_f64();

    println!(
        "[camera_solver_oracle 120f 1080p] render={render_secs:.2}s solve={solve_secs:.2}s \
         rms={:.4}px points_3d={} extracted_tracks={} est_mem={:.1}MiB",
        solve.rms_reprojection_error_px,
        solve.points_3d.len(),
        solve.extracted_track_count,
        solve.estimated_memory_bytes as f64 / (1024.0 * 1024.0),
    );

    assert_eq!(solve.poses.len(), num_frames);
    assert!(
        solve.rms_reprojection_error_px < 1.0,
        "120f 1080p RMS {:.4} px must be < 1.0 px",
        solve.rms_reprojection_error_px
    );
    assert!(
        solve_secs < 30.0,
        "120f 1080p solve took {solve_secs:.2}s, exceeding 30s target"
    );
    assert!(
        solve.estimated_memory_bytes <= budget.ram_cache_bytes as u64,
        "estimated memory {} exceeded budget {}",
        solve.estimated_memory_bytes,
        budget.ram_cache_bytes
    );
}
