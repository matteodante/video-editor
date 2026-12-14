use glam::{DMat3, DVec3};

use super::linalg::{Rng64, cholesky_solve, rodrigues_exp, svd_3x3};
use super::types::CamPose;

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
pub(super) fn solve_p3p_grunert(world_pts: [DVec3; 3], bearings: [DVec3; 3]) -> Vec<CamPose> {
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

    let n0 = k1 + 1.0;
    let n1 = -2.0 * k1 * cb;
    let n2 = k1 - 1.0;

    let d0 = 2.0 * cc;
    let d1 = -2.0 * ca;

    let q0 = 1.0 - c2_b2;
    let q1 = 2.0 * c2_b2 * cb;
    let q2 = -c2_b2;

    let dd0 = d0 * d0;
    let dd1 = 2.0 * d0 * d1;
    let dd2 = d1 * d1;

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
pub(super) fn resect_frame_pnp(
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

    for &prior in priors {
        let (cnt, cost) = score_pose(&prior);
        if cnt > best_count || (cnt == best_count && cost < best_cost) {
            best_count = cnt;
            best_cost = cost;
            best_pose = Some(prior);
        }
    }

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
