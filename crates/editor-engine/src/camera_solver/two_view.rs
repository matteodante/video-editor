use glam::{DMat3, DVec3};

use super::linalg::{
    Rng64, inv_sym_3x3, jacobi_symmetric_eigen, mat3_to_row_major, row_major_to_mat3, svd_3x3,
};
use super::types::CamPose;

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
pub(super) fn triangulate_multiview(
    obs: &[(CamPose, [f64; 2])],
    f: f64,
    cx: f64,
    cy: f64,
) -> Option<DVec3> {
    if obs.len() < 2 {
        return None;
    }
    let mut ata = [[0.0f64; 4]; 4];
    for &(pose, uv) in obs {
        let nx = (uv[0] - cx) / f;
        let ny = (uv[1] - cy) / f;
        let r = mat3_to_row_major(pose.r);
        let t = pose.t;
        let eq0 = [
            nx * r[6] - r[0],
            nx * r[7] - r[1],
            nx * r[8] - r[2],
            nx * t.z - t.x,
        ];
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

    let mut lambda = 1e-4;
    for _ in 0..6 {
        let mut h = [0.0f64; 6];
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
pub(super) fn max_triangulation_angle_rad(point: DVec3, poses: &[CamPose]) -> f64 {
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
pub(super) fn estimate_two_view_pose(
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
