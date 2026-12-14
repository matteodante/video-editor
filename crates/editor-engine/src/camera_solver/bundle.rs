use std::sync::atomic::AtomicBool;

use glam::DVec3;

use super::linalg::{cholesky_solve, inv_sym_3x3, mat3_to_row_major, rodrigues_exp};
use super::types::{CamPose, CameraSolveError, check_cancelled};

#[derive(Clone)]
pub(super) struct BaObservation {
    pub(super) cam_idx: usize,
    pub(super) uv: [f64; 2],
}

#[derive(Clone)]
pub(super) struct BaLandmark {
    pub(super) track_idx: usize,
    pub(super) pos: DVec3,
    pub(super) obs: Vec<BaObservation>,
}

/// Runs global sparse Levenberg-Marquardt Bundle Adjustment via exact Schur complement point
/// elimination, jointly optimizing all solved camera poses, optional shared focal length, and
/// all 3D landmarks with Huber robust loss.
///
/// Camera `anchor_cam` is fixed to anchor 6 of the 7 similarity gauge DOFs; LM damping handles
/// the single global scale gauge smoothly.
#[allow(clippy::too_many_arguments)]
pub(super) fn run_bundle_adjustment(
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

    let mut s_mat = vec![0.0f64; n_cam * n_cam];
    let mut u_diag = vec![0.0f64; n_cam];
    let mut g_vec = vec![0.0f64; n_cam];

    struct PointElim {
        v_inv: [f64; 6],
        b_p: DVec3,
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

            let mut v_p = [0.0f64; 6];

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

                v_p[0] += w * (jx_u.x * jx_u.x + jx_v.x * jx_v.x);
                v_p[1] += w * (jx_u.x * jx_u.y + jx_v.x * jx_v.y);
                v_p[2] += w * (jx_u.x * jx_u.z + jx_v.x * jx_v.z);
                v_p[3] += w * (jx_u.y * jx_u.y + jx_v.y * jx_v.y);
                v_p[4] += w * (jx_u.y * jx_u.z + jx_v.y * jx_v.z);
                v_p[5] += w * (jx_u.z * jx_u.z + jx_v.z * jx_v.z);
                pe.b_p -= (jx_u * ru + jx_v * rv) * w;

                let jf_u = pc.x * inv_z;
                let jf_v = pc.y * inv_z;
                if optimize_focal {
                    let ff = w * (jf_u * jf_u + jf_v * jf_v);
                    s_mat[focal_col * n_cam + focal_col] += ff;
                    u_diag[focal_col] += ff;
                    g_vec[focal_col] -= w * (jf_u * ru + jf_v * rv);
                    pe.w_focal += (jx_u * jf_u + jx_v * jf_v) * w;
                }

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

            for i_idx in 0..pe.w_cams.len() {
                let (cam_i, ref w_i) = pe.w_cams[i_idx];
                let base_i = cam_i * 6;
                let mut y_i = [DVec3::ZERO; 6];
                for r in 0..6 {
                    y_i[r] = mul_vinv(w_i[r]);
                    g_vec[base_i + r] -= w_i[r].dot(vinv_bp);
                }

                for (r, yr) in y_i.iter().enumerate() {
                    let row_off = (base_i + r) * n_cam + base_i;
                    for (c, wc) in w_i.iter().enumerate().take(r + 1) {
                        s_mat[row_off + c] -= yr.dot(*wc);
                    }
                }

                for &(cam_j, ref w_j) in pe.w_cams.iter().take(i_idx) {
                    let (hi_base, lo_base, hi_y, lo_w) = if cam_i > cam_j {
                        (base_i, cam_j * 6, &y_i, w_j)
                    } else {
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

        // Apply Levenberg-Marquardt damping on pre-Schur camera diagonals so the reduced normal
        // matrix stays SPD: `(U + lambda * diag(U)) - W (V + lambda * diag(V))^-1 W^T`.
        for (i, &ud) in u_diag.iter().enumerate() {
            s_mat[i * n_cam + i] += lambda * ud.max(1e-3);
        }

        let Some(dc) = cholesky_solve(&mut s_mat, &g_vec, n_cam) else {
            lambda = (lambda * 10.0).min(1e9);
            continue;
        };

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

pub(super) fn compute_ba_rms(
    poses: &[CamPose],
    landmarks: &[BaLandmark],
    f: f64,
    cx: f64,
    cy: f64,
) -> f64 {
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

pub(super) fn prune_ba_outliers(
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
