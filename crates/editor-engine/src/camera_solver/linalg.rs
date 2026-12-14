use glam::{DMat3, DQuat, DVec3, EulerRot};

/// Exact cyclic Jacobi eigendecomposition for a small symmetric `N x N` matrix.
/// Returns `(eigenvalues, eigenvectors)` sorted in **ascending** eigenvalue order,
/// where column `k` of `eigenvectors` (`v[row][k]`) is the unit eigenvector for `eigenvalues[k]`.
pub(super) fn jacobi_symmetric_eigen<const N: usize>(
    mut a: [[f64; N]; N],
) -> ([f64; N], [[f64; N]; N]) {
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
/// and `det(U) = +1`, `det(V) = +1`.
pub(super) fn svd_3x3(m: DMat3) -> (DMat3, DVec3, DMat3) {
    let mtm = m.transpose() * m;
    let a = [
        [mtm.x_axis.x, mtm.y_axis.x, mtm.z_axis.x],
        [mtm.x_axis.y, mtm.y_axis.y, mtm.z_axis.y],
        [mtm.x_axis.z, mtm.y_axis.z, mtm.z_axis.z],
    ];
    let (evals_asc, v_asc) = jacobi_symmetric_eigen::<3>(a);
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
pub(super) fn rodrigues_exp(w: DVec3) -> DMat3 {
    let theta2 = w.length_squared();
    let (a, b) = if theta2 < 1e-12 {
        (1.0 - theta2 / 6.0, 0.5 - theta2 / 24.0)
    } else {
        let theta = theta2.sqrt();
        (theta.sin() / theta, (1.0 - theta.cos()) / theta2)
    };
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

pub(super) fn unwrap_euler_deg(prev: [f64; 3], cur: [f64; 3]) -> [f64; 3] {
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

pub(super) fn mat3_to_row_major(m: DMat3) -> [f64; 9] {
    [
        m.x_axis.x, m.y_axis.x, m.z_axis.x, m.x_axis.y, m.y_axis.y, m.z_axis.y, m.x_axis.z,
        m.y_axis.z, m.z_axis.z,
    ]
}

pub(super) fn row_major_to_mat3(a: [f64; 9]) -> DMat3 {
    DMat3::from_cols(
        DVec3::new(a[0], a[3], a[6]),
        DVec3::new(a[1], a[4], a[7]),
        DVec3::new(a[2], a[5], a[8]),
    )
}

/// Analytical inverse of a symmetric 3x3 matrix stored as `[a00, a01, a02, a11, a12, a22]`.
#[inline]
pub(super) fn inv_sym_3x3(m: [f64; 6]) -> Option<[f64; 6]> {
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
pub(super) fn cholesky_solve(a: &mut [f64], b: &[f64], n: usize) -> Option<Vec<f64>> {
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
pub(super) struct Rng64(u64);

impl Rng64 {
    pub(super) fn new(seed: u64) -> Self {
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

    pub(super) fn sample_unique<const K: usize>(&mut self, n: usize) -> Option<[usize; K]> {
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
