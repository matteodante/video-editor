//! 2D Point Tracking (multi-scale pyramidal Lucas-Kanade + 6-DOF affine reference lock),
//! 4-Corner Planar Homography Tracking (KLT correspondences + RANSAC normalized DLT +
//! multi-scale inverse-compositional Levenberg-Marquardt alignment), and Closed Mask
//! Polygon Tracking.
//!
//! Memory usage is strictly bounded: at most three grayscale pyramids (reference, previous,
//! current) are kept alive during a tracking run, with zero GPU resource allocations or leaks.

use std::path::Path;

use editor_core::track::{
    IDENTITY_HOMOGRAPHY, MaskTrackCurve, MaskTrackSample, PlanarTrackConfig, PlanarTrackCurve,
    PlanarTrackSample, PointTrackConfig, PointTrackCurve, TrackDirection, TrackPathVertex,
    TrackPointSample, TwoPointTrackCurve, homography_from_quads, invert_homography, mul_homography,
    normalize_homography, project_point, solve_linear_8x8, warp_mask_vertices,
};
use editor_gpu::effects::flow::{FlowSize, downsample_luma_2x, tracker_pyramid_levels};
use editor_media::decode::{MemoryFrame, SoftwareDecoder};
use editor_types::PixelFormat;
use editor_types::layer::PathVertex;

/// Contiguous row-major grayscale luma image with values normalized to `[0.0, 1.0]`.
#[derive(Clone, Debug)]
pub struct GrayFrame {
    pub width: u32,
    pub height: u32,
    pub data: Vec<f32>,
}

impl GrayFrame {
    pub fn from_luma_f32(width: u32, height: u32, data: Vec<f32>) -> Result<Self, String> {
        let expected = (width as usize).saturating_mul(height as usize);
        if width == 0 || height == 0 {
            return Err("frame dimensions must be positive".into());
        }
        if data.len() != expected {
            return Err(format!(
                "luma buffer length {} does not match {}x{} ({expected})",
                data.len(),
                width,
                height
            ));
        }
        Ok(Self {
            width,
            height,
            data,
        })
    }

    pub fn from_luma_u8(width: u32, height: u32, luma: &[u8]) -> Result<Self, String> {
        let expected = (width as usize).saturating_mul(height as usize);
        if width == 0 || height == 0 {
            return Err("frame dimensions must be positive".into());
        }
        if luma.len() < expected {
            return Err(format!(
                "luma u8 buffer length {} is smaller than {}x{} ({expected})",
                luma.len(),
                width,
                height
            ));
        }
        let inv = 1.0f32 / 255.0;
        let data = luma[..expected]
            .iter()
            .map(|&v| f32::from(v) * inv)
            .collect();
        Ok(Self {
            width,
            height,
            data,
        })
    }

    pub fn from_rgba_u8(width: u32, height: u32, rgba: &[u8]) -> Result<Self, String> {
        let expected = (width as usize).saturating_mul(height as usize);
        if width == 0 || height == 0 {
            return Err("frame dimensions must be positive".into());
        }
        if rgba.len() < expected.saturating_mul(4) {
            return Err(format!(
                "rgba buffer length {} is smaller than {}x{}x4",
                rgba.len(),
                width,
                height
            ));
        }
        let inv = 1.0f32 / 255.0;
        let mut data = Vec::with_capacity(expected);
        for px in rgba[..expected * 4].as_chunks::<4>().0 {
            let y =
                0.2126 * f32::from(px[0]) + 0.7152 * f32::from(px[1]) + 0.0722 * f32::from(px[2]);
            data.push(y * inv);
        }
        Ok(Self {
            width,
            height,
            data,
        })
    }

    /// Extracts the Y (luma) plane directly from a decoded FFmpeg [`MemoryFrame`].
    pub fn from_memory_frame(frame: &MemoryFrame) -> Result<Self, String> {
        let w = frame.info.width;
        let h = frame.info.height;
        let count = (w as usize).saturating_mul(h as usize);
        let plane = &frame.planes[0];
        match frame.info.format {
            PixelFormat::Nv12 => Self::from_luma_u8(w, h, plane),
            PixelFormat::P010 | PixelFormat::P210 => {
                if plane.len() < count.saturating_mul(2) {
                    return Err("10-bit luma plane truncated".into());
                }
                let inv = 1.0f32 / 65535.0;
                let mut data = Vec::with_capacity(count);
                for &bytes in plane[..count * 2].as_chunks::<2>().0 {
                    let word = u16::from_le_bytes(bytes);
                    data.push(f32::from(word) * inv);
                }
                Self::from_luma_f32(w, h, data)
            }
        }
    }

    #[inline]
    pub fn sample_bilinear(&self, x: f64, y: f64) -> Option<f64> {
        let w = self.width as i64;
        let h = self.height as i64;
        if w < 2 || h < 2 || !x.is_finite() || !y.is_finite() {
            return None;
        }
        if x < 0.0 || y < 0.0 || x > (w - 1) as f64 || y > (h - 1) as f64 {
            return None;
        }
        let x0 = (x.floor() as i64).clamp(0, w - 2) as usize;
        let y0 = (y.floor() as i64).clamp(0, h - 2) as usize;
        let fx = x - x0 as f64;
        let fy = y - y0 as f64;
        let stride = self.width as usize;
        let row0 = y0 * stride + x0;
        let row1 = row0 + stride;
        let v00 = f64::from(self.data[row0]);
        let v10 = f64::from(self.data[row0 + 1]);
        let v01 = f64::from(self.data[row1]);
        let v11 = f64::from(self.data[row1 + 1]);
        let top = v00 + (v10 - v00) * fx;
        let bot = v01 + (v11 - v01) * fx;
        Some(top + (bot - top) * fy)
    }

    #[inline]
    fn sample_bilinear_clamped(&self, x: f64, y: f64) -> f64 {
        let max_x = (self.width.saturating_sub(1)) as f64;
        let max_y = (self.height.saturating_sub(1)) as f64;
        let cx = x.clamp(0.0, max_x);
        let cy = y.clamp(0.0, max_y);
        self.sample_bilinear(cx, cy).unwrap_or(0.0)
    }

    #[inline]
    fn sample_grad(&self, x: f64, y: f64) -> Option<(f64, f64, f64)> {
        let val = self.sample_bilinear(x, y)?;
        let xm = self.sample_bilinear(x - 1.0, y)?;
        let xp = self.sample_bilinear(x + 1.0, y)?;
        let ym = self.sample_bilinear(x, y - 1.0)?;
        let yp = self.sample_bilinear(x, y + 1.0)?;
        Some((val, 0.5 * (xp - xm), 0.5 * (yp - ym)))
    }
}

/// Multi-scale grayscale image pyramid backed by reusable buffers.
#[derive(Clone, Debug)]
pub struct GrayPyramid {
    pub levels: Vec<GrayFrame>,
}

impl GrayPyramid {
    pub fn build(base: GrayFrame, max_levels: u32) -> Self {
        let sizes = tracker_pyramid_levels(
            FlowSize {
                width: base.width,
                height: base.height,
            },
            max_levels,
        );
        let mut levels = Vec::with_capacity(sizes.len());
        levels.push(base);
        for _ in 1..sizes.len() {
            let prev = &levels[levels.len() - 1];
            let mut dst = Vec::new();
            let sz = downsample_luma_2x(&prev.data, prev.width, prev.height, &mut dst);
            levels.push(GrayFrame {
                width: sz.width,
                height: sz.height,
                data: dst,
            });
        }
        Self { levels }
    }

    /// Rebuilds the pyramid in-place, reusing existing level allocations when dimensions match.
    pub fn rebuild_from(&mut self, base: &GrayFrame, max_levels: u32) {
        let sizes = tracker_pyramid_levels(
            FlowSize {
                width: base.width,
                height: base.height,
            },
            max_levels,
        );
        if self.levels.len() != sizes.len() {
            self.levels.resize_with(sizes.len(), || GrayFrame {
                width: 1,
                height: 1,
                data: vec![0.0],
            });
        }
        self.levels[0].width = base.width;
        self.levels[0].height = base.height;
        self.levels[0].data.clear();
        self.levels[0].data.extend_from_slice(&base.data);

        for idx in 1..sizes.len() {
            let (left, right) = self.levels.split_at_mut(idx);
            let prev = &left[idx - 1];
            let cur = &mut right[0];
            let sz = downsample_luma_2x(&prev.data, prev.width, prev.height, &mut cur.data);
            cur.width = sz.width;
            cur.height = sz.height;
        }
    }

    #[inline]
    pub fn num_levels(&self) -> usize {
        self.levels.len()
    }
}

/// Computes Zero-Mean Normalized Cross-Correlation mapped to `[0.0, 1.0]`.
fn zncc_confidence(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len().min(b.len());
    if n < 4 {
        return 0.0;
    }
    let inv_n = 1.0 / n as f64;
    let mean_a = a[..n].iter().sum::<f64>() * inv_n;
    let mean_b = b[..n].iter().sum::<f64>() * inv_n;
    let mut num = 0.0;
    let mut den_a = 0.0;
    let mut den_b = 0.0;
    for i in 0..n {
        let da = a[i] - mean_a;
        let db = b[i] - mean_b;
        num += da * db;
        den_a += da * da;
        den_b += db * db;
    }
    let denom = (den_a * den_b).sqrt();
    if !denom.is_finite() || denom < 1e-9 {
        return 0.0;
    }
    ((num / denom).clamp(-1.0, 1.0) * 0.5 + 0.5).clamp(0.0, 1.0)
}

/// Tracks a single 2D point from `prev` pyramid to `cur` pyramid using multi-scale
/// pyramidal Lucas-Kanade (KLT) with sub-pixel Newton-Raphson refinement.
pub fn klt_track_point(
    prev: &GrayPyramid,
    cur: &GrayPyramid,
    pos: [f64; 2],
    initial_guess: [f64; 2],
    config: &PointTrackConfig,
) -> ([f64; 2], f64) {
    let levels = prev.num_levels().min(cur.num_levels());
    if levels == 0 {
        return (initial_guess, 0.0);
    }

    let mut dx = initial_guess[0] - pos[0];
    let mut dy = initial_guess[1] - pos[1];

    // Coarse-to-fine pyramidal LK refinement
    for lvl in (0..levels).rev() {
        let scale = (1u32 << lvl) as f64;
        let inv_scale = 1.0 / scale;
        let p_img = &prev.levels[lvl];
        let c_img = &cur.levels[lvl];
        let px = pos[0] * inv_scale;
        let py = pos[1] * inv_scale;
        let mut ldx = dx * inv_scale;
        let mut ldy = dy * inv_scale;

        let radius = ((config.pattern_radius as f64 * inv_scale).round() as i32).clamp(4, 16);

        // Coarse search at coarsest level to catch fast inter-frame jumps
        if lvl == levels - 1 && config.search_radius > 0 {
            let search = ((config.search_radius as f64 * inv_scale).ceil() as i32).clamp(2, 12);
            let step = if search > 6 { 2 } else { 1 };
            let mut best_sad = f64::INFINITY;
            let mut best_d = (ldx, ldy);
            let probe_r = radius.min(5);
            let mut sy = -search;
            while sy <= search {
                let mut sx = -search;
                while sx <= search {
                    let cand_x = px + ldx + sx as f64;
                    let cand_y = py + ldy + sy as f64;
                    let mut sad = 0.0;
                    let mut cnt = 0usize;
                    for oy in (-probe_r..=probe_r).step_by(2) {
                        for ox in (-probe_r..=probe_r).step_by(2) {
                            if let (Some(a), Some(b)) = (
                                p_img.sample_bilinear(px + ox as f64, py + oy as f64),
                                c_img.sample_bilinear(cand_x + ox as f64, cand_y + oy as f64),
                            ) {
                                sad += (a - b).abs();
                                cnt += 1;
                            }
                        }
                    }
                    if cnt >= 9 {
                        let mean_sad = sad / cnt as f64;
                        if mean_sad < best_sad {
                            best_sad = mean_sad;
                            best_d = (ldx + sx as f64, ldy + sy as f64);
                        }
                    }
                    sx += step;
                }
                sy += step;
            }
            ldx = best_d.0;
            ldy = best_d.1;
        }

        // Precompute template patch & structure tensor on `prev` at `(px, py)`
        let side = (2 * radius + 1) as usize;
        let mut t_vals = Vec::with_capacity(side * side);
        let mut gxx = 0.0;
        let mut gxy = 0.0;
        let mut gyy = 0.0;
        for oy in -radius..=radius {
            for ox in -radius..=radius {
                if let Some((v, gx, gy)) = p_img.sample_grad(px + ox as f64, py + oy as f64) {
                    t_vals.push((ox as f64, oy as f64, v, gx, gy));
                    gxx += gx * gx;
                    gxy += gx * gy;
                    gyy += gy * gy;
                }
            }
        }
        if t_vals.len() < 9 {
            dx = ldx * scale;
            dy = ldy * scale;
            continue;
        }

        // Damped 2x2 Hessian inverse
        let damp = 1e-4 * (gxx + gyy).max(1e-3);
        let h00 = gxx + damp;
        let h11 = gyy + damp;
        let det = h00 * h11 - gxy * gxy;
        if det.abs() < 1e-12 {
            dx = ldx * scale;
            dy = ldy * scale;
            continue;
        }
        let inv_det = 1.0 / det;

        // Inverse-compositional Gauss-Newton / Newton-Raphson iterations
        let max_iters = config.max_iterations.clamp(4, 40);
        for _ in 0..max_iters {
            let mut bx = 0.0;
            let mut by = 0.0;
            let mut valid = 0usize;
            for &(ox, oy, tv, gx, gy) in &t_vals {
                if let Some(cv) = c_img.sample_bilinear(px + ldx + ox, py + ldy + oy) {
                    let err = tv - cv;
                    bx += gx * err;
                    by += gy * err;
                    valid += 1;
                }
            }
            if valid < 9 {
                break;
            }
            let step_x = (h11 * bx - gxy * by) * inv_det;
            let step_y = (-gxy * bx + h00 * by) * inv_det;
            if !step_x.is_finite() || !step_y.is_finite() {
                break;
            }
            // Clamp per-iteration step to avoid overshoot
            let step_x = step_x.clamp(-3.0, 3.0);
            let step_y = step_y.clamp(-3.0, 3.0);
            ldx += step_x;
            ldy += step_y;
            if step_x * step_x + step_y * step_y < 1e-6 {
                break;
            }
        }

        dx = ldx * scale;
        dy = ldy * scale;
    }

    let tracked = [pos[0] + dx, pos[1] + dy];
    let conf = patch_zncc(
        &prev.levels[0],
        pos,
        &cur.levels[0],
        tracked,
        config.pattern_radius,
    );
    (tracked, conf)
}

fn patch_zncc(a: &GrayFrame, pos_a: [f64; 2], b: &GrayFrame, pos_b: [f64; 2], radius: u32) -> f64 {
    let r = (radius as i32).clamp(4, 16);
    let side = (2 * r + 1) as usize;
    let mut va = Vec::with_capacity(side * side);
    let mut vb = Vec::with_capacity(side * side);
    for oy in -r..=r {
        for ox in -r..=r {
            if let (Some(sa), Some(sb)) = (
                a.sample_bilinear(pos_a[0] + ox as f64, pos_a[1] + oy as f64),
                b.sample_bilinear(pos_b[0] + ox as f64, pos_b[1] + oy as f64),
            ) {
                va.push(sa);
                vb.push(sb);
            }
        }
    }
    zncc_confidence(&va, &vb)
}

/// 6-DOF Inverse-Compositional Affine patch template for drift-free reference locking
/// of a 2D point under translation, rotation, and scale.
struct AffinePatchTemplate {
    radius: i32,
    samples: Vec<(f64, f64, f64, [f64; 6])>, // (ox, oy, norm_val, jacobian)
    hessian: [[f64; 6]; 6],
}

impl AffinePatchTemplate {
    fn build(ref_frame: &GrayFrame, center: [f64; 2], radius: u32) -> Option<Self> {
        let r = (radius as i32).clamp(6, 18);
        let mut raw = Vec::with_capacity(((2 * r + 1) * (2 * r + 1)) as usize);
        let mut sum = 0.0;
        for oy in -r..=r {
            for ox in -r..=r {
                let (v, gx, gy) =
                    ref_frame.sample_grad(center[0] + ox as f64, center[1] + oy as f64)?;
                raw.push((ox as f64, oy as f64, v, gx, gy));
                sum += v;
            }
        }
        if raw.len() < 25 {
            return None;
        }
        let n = raw.len() as f64;
        let mean = sum / n;
        let var = raw.iter().map(|s| (s.2 - mean).powi(2)).sum::<f64>() / n;
        let std = var.sqrt();
        if !std.is_finite() || std < 1e-4 {
            return None;
        }
        let inv_std = 1.0 / std;
        let mut samples = Vec::with_capacity(raw.len());
        let mut hessian = [[0.0f64; 6]; 6];
        for (ox, oy, v, gx, gy) in raw {
            let nv = (v - mean) * inv_std;
            let ngx = gx * inv_std;
            let ngy = gy * inv_std;
            // Warp W(ox, oy; p) = [(1+p0)*ox + p1*oy + p2, p3*ox + (1+p4)*oy + p5]
            let j = [ngx * ox, ngx * oy, ngx, ngy * ox, ngy * oy, ngy];
            for row in 0..6 {
                for col in 0..6 {
                    hessian[row][col] += j[row] * j[col];
                }
            }
            samples.push((ox, oy, nv, j));
        }
        Some(Self {
            radius: r,
            samples,
            hessian,
        })
    }

    /// Refines a 2x3 affine warp `[a00, a01, tx, a10, a11, ty]` (mapping patch local `(ox, oy)`
    /// to absolute coordinates in `cur_frame`) via inverse-compositional Levenberg-Marquardt.
    fn refine(&self, cur_frame: &GrayFrame, init: [f64; 6], max_iters: u32) -> ([f64; 6], f64) {
        let mut w = init;
        let mut lambda = 1e-3;
        let mut vals = vec![0.0f64; self.samples.len()];

        let eval_cost = |warp: &[f64; 6], buf: &mut [f64]| -> Option<(f64, f64, f64)> {
            let mut sum = 0.0;
            for (i, &(ox, oy, _, _)) in self.samples.iter().enumerate() {
                let x = warp[0] * ox + warp[1] * oy + warp[2];
                let y = warp[3] * ox + warp[4] * oy + warp[5];
                let v = cur_frame.sample_bilinear(x, y)?;
                buf[i] = v;
                sum += v;
            }
            let n = buf.len() as f64;
            let mean = sum / n;
            let var = buf.iter().map(|v| (*v - mean).powi(2)).sum::<f64>() / n;
            let std = var.sqrt();
            if !std.is_finite() || std < 1e-4 {
                return None;
            }
            let inv_std = 1.0 / std;
            let mut cost = 0.0;
            for (i, (_, _, tv, _)) in self.samples.iter().enumerate() {
                let nv = (buf[i] - mean) * inv_std;
                buf[i] = nv;
                let r = nv - tv;
                cost += r * r;
            }
            Some((cost, mean, inv_std))
        };

        let Some((mut cur_cost, _, _)) = eval_cost(&w, &mut vals) else {
            return (init, 0.0);
        };

        for _ in 0..max_iters.clamp(4, 24) {
            let mut b = [0.0f64; 6];
            for (i, (_, _, tv, j)) in self.samples.iter().enumerate() {
                let r = vals[i] - tv;
                for k in 0..6 {
                    b[k] += j[k] * r;
                }
            }
            let mut a = self.hessian;
            for (k, row) in a.iter_mut().enumerate() {
                row[k] += lambda * row[k].max(1.0);
            }
            let Some(dp) = solve_linear_6x6(a, b) else {
                lambda *= 10.0;
                continue;
            };
            // dW(dp) = [[1+p0, p1, p2], [p3, 1+p4, p5]]
            let dw00 = 1.0 + dp[0];
            let dw01 = dp[1];
            let dw02 = dp[2];
            let dw10 = dp[3];
            let dw11 = 1.0 + dp[4];
            let dw12 = dp[5];
            let det = dw00 * dw11 - dw01 * dw10;
            if !det.is_finite() || det.abs() < 1e-6 {
                lambda *= 10.0;
                continue;
            }
            let inv_det = 1.0 / det;
            let i00 = dw11 * inv_det;
            let i01 = -dw01 * inv_det;
            let i10 = -dw10 * inv_det;
            let i11 = dw00 * inv_det;
            let i02 = -(i00 * dw02 + i01 * dw12);
            let i12 = -(i10 * dw02 + i11 * dw12);

            // Compose cand = w * inv(dW)
            let cand = [
                w[0] * i00 + w[1] * i10,
                w[0] * i01 + w[1] * i11,
                w[0] * i02 + w[1] * i12 + w[2],
                w[3] * i00 + w[4] * i10,
                w[3] * i01 + w[4] * i11,
                w[3] * i02 + w[4] * i12 + w[5],
            ];

            // Reject degenerate scale/shear
            let cand_det = cand[0] * cand[4] - cand[1] * cand[3];
            if !cand_det.is_finite() || !(0.15..=6.0).contains(&cand_det) {
                lambda *= 10.0;
                continue;
            }

            let mut cand_vals = vec![0.0f64; self.samples.len()];
            if let Some((cand_cost, _, _)) = eval_cost(&cand, &mut cand_vals) {
                if cand_cost < cur_cost {
                    let move_px = (cand[2] - w[2]).hypot(cand[5] - w[5]);
                    w = cand;
                    vals = cand_vals;
                    cur_cost = cand_cost;
                    lambda = (lambda * 0.5).max(1e-6);
                    if move_px < 1e-4
                        && (dp[0].abs() + dp[1].abs() + dp[3].abs() + dp[4].abs())
                            * f64::from(self.radius)
                            < 1e-4
                    {
                        break;
                    }
                } else {
                    lambda = (lambda * 4.0).min(1e6);
                }
            } else {
                lambda = (lambda * 4.0).min(1e6);
            }
        }

        let t_vec: Vec<f64> = self.samples.iter().map(|s| s.2).collect();
        let conf = zncc_confidence(&t_vec, &vals);
        (w, conf)
    }
}

fn solve_linear_6x6(mut a: [[f64; 6]; 6], mut b: [f64; 6]) -> Option<[f64; 6]> {
    for col in 0..6 {
        let mut pivot_row = col;
        let mut pivot_val = a[col][col].abs();
        for (row, a_row) in a.iter().enumerate().skip(col + 1) {
            let v = a_row[col].abs();
            if v > pivot_val {
                pivot_val = v;
                pivot_row = row;
            }
        }
        if !pivot_val.is_finite() || pivot_val < 1e-12 {
            return None;
        }
        if pivot_row != col {
            a.swap(col, pivot_row);
            b.swap(col, pivot_row);
        }
        let inv_diag = 1.0 / a[col][col];
        for r in (col + 1)..6 {
            let factor = a[r][col] * inv_diag;
            if factor == 0.0 {
                continue;
            }
            a[r][col] = 0.0;
            for c in (col + 1)..6 {
                a[r][c] -= factor * a[col][c];
            }
            b[r] -= factor * b[col];
        }
    }
    let mut x = [0.0f64; 6];
    for r in (0..6).rev() {
        let mut sum = b[r];
        for c in (r + 1)..6 {
            sum -= a[r][c] * x[c];
        }
        let val = sum / a[r][r];
        if !val.is_finite() {
            return None;
        }
        x[r] = val;
    }
    Some(x)
}

/// Tracks a single 2D point across an in-memory sequence of grayscale frames.
///
/// `start_frame` is the timeline/clip frame number corresponding to `frames[0]`.
pub fn track_point_sequence(
    frames: &[GrayFrame],
    start_frame: i64,
    reference_index: usize,
    reference_position: [f64; 2],
    direction: TrackDirection,
    config: &PointTrackConfig,
) -> Result<PointTrackCurve, String> {
    if frames.is_empty() {
        return Err("cannot track an empty frame sequence".into());
    }
    if reference_index >= frames.len() {
        return Err(format!(
            "reference frame index {reference_index} out of range (len {})",
            frames.len()
        ));
    }

    let ref_pyr = GrayPyramid::build(frames[reference_index].clone(), config.pyramid_levels);
    let affine_tpl = if !config.update_template {
        AffinePatchTemplate::build(
            &ref_pyr.levels[0],
            reference_position,
            config.pattern_radius,
        )
    } else {
        None
    };

    let mut samples = Vec::with_capacity(frames.len());
    samples.push(TrackPointSample {
        frame: start_frame + reference_index as i64,
        position: reference_position,
        confidence: 1.0,
        occluded: false,
    });

    let mut track_sweep = |indices: &[usize]| {
        if indices.is_empty() {
            return;
        }
        let mut prev_pyr = ref_pyr.clone();
        let mut cur_pyr = ref_pyr.clone();
        let mut prev_pos = reference_position;
        let mut prev_vel = [0.0, 0.0];
        let mut affine_warp = [
            1.0,
            0.0,
            reference_position[0],
            0.0,
            1.0,
            reference_position[1],
        ];

        for &idx in indices {
            cur_pyr.rebuild_from(&frames[idx], config.pyramid_levels);
            let guess = [prev_pos[0] + prev_vel[0], prev_pos[1] + prev_vel[1]];
            let (f2f_pos, f2f_conf) = klt_track_point(&prev_pyr, &cur_pyr, prev_pos, guess, config);

            // Forward-backward drift/occlusion consistency check
            let (back_pos, _) = klt_track_point(&cur_pyr, &prev_pyr, f2f_pos, prev_pos, config);
            let fb_err = (back_pos[0] - prev_pos[0]).hypot(back_pos[1] - prev_pos[1]);

            let (mut final_pos, mut final_conf) = (f2f_pos, f2f_conf);
            if let Some(tpl) = &affine_tpl {
                let mut init = affine_warp;
                init[2] = f2f_pos[0];
                init[5] = f2f_pos[1];
                let (refined, aff_conf) =
                    tpl.refine(&cur_pyr.levels[0], init, config.max_iterations);
                let shift = (refined[2] - f2f_pos[0]).hypot(refined[5] - f2f_pos[1]);
                if aff_conf >= 0.55 && aff_conf + 0.08 >= f2f_conf && shift <= 8.0 {
                    affine_warp = refined;
                    final_pos = [refined[2], refined[5]];
                    final_conf = aff_conf;
                } else {
                    affine_warp[2] = f2f_pos[0];
                    affine_warp[5] = f2f_pos[1];
                }
            }

            let in_bounds = final_pos[0] >= 1.0
                && final_pos[1] >= 1.0
                && final_pos[0] <= (cur_pyr.levels[0].width.saturating_sub(2)) as f64
                && final_pos[1] <= (cur_pyr.levels[0].height.saturating_sub(2)) as f64;
            let occluded = !in_bounds
                || final_conf < config.min_confidence
                || fb_err > config.forward_backward_threshold;

            samples.push(TrackPointSample {
                frame: start_frame + idx as i64,
                position: final_pos,
                confidence: final_conf,
                occluded,
            });

            if !occluded {
                prev_vel = [final_pos[0] - prev_pos[0], final_pos[1] - prev_pos[1]];
                prev_pos = final_pos;
            }
            std::mem::swap(&mut prev_pyr, &mut cur_pyr);
        }
    };

    if matches!(
        direction,
        TrackDirection::Forward | TrackDirection::Bidirectional
    ) {
        let fwd: Vec<usize> = ((reference_index + 1)..frames.len()).collect();
        track_sweep(&fwd);
    }
    if matches!(
        direction,
        TrackDirection::Backward | TrackDirection::Bidirectional
    ) {
        let bwd: Vec<usize> = (0..reference_index).rev().collect();
        track_sweep(&bwd);
    }

    samples.sort_by_key(|s| s.frame);
    Ok(PointTrackCurve {
        reference_frame: start_frame + reference_index as i64,
        reference_position,
        samples,
    })
}

/// Tracks two 2D points simultaneously and derives position + scale + rotation + 2D stabilize curves.
pub fn track_two_points_sequence(
    frames: &[GrayFrame],
    start_frame: i64,
    reference_index: usize,
    point_a: [f64; 2],
    point_b: [f64; 2],
    direction: TrackDirection,
    config: &PointTrackConfig,
) -> Result<TwoPointTrackCurve, String> {
    let curve_a = track_point_sequence(
        frames,
        start_frame,
        reference_index,
        point_a,
        direction,
        config,
    )?;
    let curve_b = track_point_sequence(
        frames,
        start_frame,
        reference_index,
        point_b,
        direction,
        config,
    )?;
    TwoPointTrackCurve::from_point_pair(&curve_a, &curve_b)
        .ok_or_else(|| "two tracking points must be separated by a non-zero distance".into())
}

// ============================================================================
// 4-Corner Planar Homography Tracker (Stage 1: KLT + RANSAC Normalized DLT;
// Stage 2: Multi-Scale Inverse-Compositional Levenberg-Marquardt Alignment)
// ============================================================================

const CANONICAL_QUAD: [[f64; 2]; 4] = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];

struct XorShift64(u64);

impl XorShift64 {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn gen_range(&mut self, upper: usize) -> usize {
        if upper == 0 {
            return 0;
        }
        (self.next_u64() as usize) % upper
    }
}

/// Hartley isotropic normalization for DLT point correspondences.
fn normalize_points_2d(pts: &[[f64; 2]]) -> Option<(Vec<[f64; 2]>, [f64; 9])> {
    if pts.is_empty() {
        return None;
    }
    let n = pts.len() as f64;
    let cx = pts.iter().map(|p| p[0]).sum::<f64>() / n;
    let cy = pts.iter().map(|p| p[1]).sum::<f64>() / n;
    let mean_dist = pts
        .iter()
        .map(|p| (p[0] - cx).hypot(p[1] - cy))
        .sum::<f64>()
        / n;
    if !mean_dist.is_finite() || mean_dist < 1e-6 {
        return None;
    }
    let s = std::f64::consts::SQRT_2 / mean_dist;
    let norm = pts
        .iter()
        .map(|p| [(p[0] - cx) * s, (p[1] - cy) * s])
        .collect();
    let t = [s, 0.0, -s * cx, 0.0, s, -s * cy, 0.0, 0.0, 1.0];
    Some((norm, t))
}

/// Normalized Direct Linear Transform (DLT) homography from >= 4 correspondences.
/// Uses normal equations `A^T A h = A^T b` (8x8) with `h[8] = 1` in Hartley-normalized space.
fn normalized_dlt_homography(src: &[[f64; 2]], dst: &[[f64; 2]]) -> Option<[f64; 9]> {
    let n = src.len().min(dst.len());
    if n < 4 {
        return None;
    }
    let (nsrc, t_src) = normalize_points_2d(&src[..n])?;
    let (ndst, t_dst) = normalize_points_2d(&dst[..n])?;
    let t_dst_inv = invert_homography(&t_dst)?;

    let h_norm = if n == 4 {
        homography_from_quads(
            &[nsrc[0], nsrc[1], nsrc[2], nsrc[3]],
            &[ndst[0], ndst[1], ndst[2], ndst[3]],
        )?
    } else {
        let mut ata = [[0.0f64; 8]; 8];
        let mut atb = [0.0f64; 8];
        for i in 0..n {
            let [sx, sy] = nsrc[i];
            let [dx, dy] = ndst[i];
            let r0 = [sx, sy, 1.0, 0.0, 0.0, 0.0, -dx * sx, -dx * sy];
            let r1 = [0.0, 0.0, 0.0, sx, sy, 1.0, -dy * sx, -dy * sy];
            for r in 0..8 {
                atb[r] += r0[r] * dx + r1[r] * dy;
                for c in 0..8 {
                    ata[r][c] += r0[r] * r0[c] + r1[r] * r1[c];
                }
            }
        }
        let sol = solve_linear_8x8(ata, atb)?;
        normalize_homography([
            sol[0], sol[1], sol[2], sol[3], sol[4], sol[5], sol[6], sol[7], 1.0,
        ])?
    };

    let tmp = mul_homography(&h_norm, &t_src);
    let h = mul_homography(&t_dst_inv, &tmp);
    normalize_homography(h)
}

fn is_collinear_3(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> bool {
    let area2 = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    area2.abs() < 4.0
}

fn has_degenerate_triple(pts: &[[f64; 2]; 4]) -> bool {
    is_collinear_3(pts[0], pts[1], pts[2])
        || is_collinear_3(pts[0], pts[1], pts[3])
        || is_collinear_3(pts[0], pts[2], pts[3])
        || is_collinear_3(pts[1], pts[2], pts[3])
}

/// Deterministic RANSAC homography estimation using Hartley-normalized DLT.
fn ransac_homography_dlt(
    src: &[[f64; 2]],
    dst: &[[f64; 2]],
    iterations: u32,
    threshold_px: f64,
) -> Option<([f64; 9], f64)> {
    let n = src.len().min(dst.len());
    if n < 4 {
        return None;
    }
    let thresh_sq = threshold_px * threshold_px;
    let mut rng = XorShift64(0x9E37_79B9_7F4A_7C15 ^ (n as u64).wrapping_mul(0xBF58_476D));

    let mut best_inliers: Vec<usize> = Vec::new();
    let mut best_err = f64::INFINITY;
    let mut best_h: Option<[f64; 9]> = None;

    let mut eval_candidate = |h: [f64; 9]| -> bool {
        let mut inliers = Vec::with_capacity(n);
        let mut err_sum = 0.0;
        for i in 0..n {
            if let Some(p) = project_point(&h, src[i]) {
                let dx = p[0] - dst[i][0];
                let dy = p[1] - dst[i][1];
                let d2 = dx * dx + dy * dy;
                if d2 <= thresh_sq {
                    inliers.push(i);
                    err_sum += d2;
                }
            }
        }
        if inliers.len() > best_inliers.len()
            || (inliers.len() == best_inliers.len() && err_sum < best_err)
        {
            best_inliers = inliers;
            best_err = err_sum;
            best_h = Some(h);
        }
        best_inliers.len() == n
    };

    // Always test full least-squares fit first (instant win when outlier-free)
    let mut all_inliers =
        normalized_dlt_homography(&src[..n], &dst[..n]).is_some_and(&mut eval_candidate);

    let max_iters = iterations.clamp(16, 512);
    for _ in 0..max_iters {
        if all_inliers {
            break;
        }
        let mut idxs = [0usize; 4];
        let mut k = 0usize;
        let mut guard = 0usize;
        while k < 4 && guard < 32 {
            guard += 1;
            let cand = rng.gen_range(n);
            if !idxs[..k].contains(&cand) {
                idxs[k] = cand;
                k += 1;
            }
        }
        if k < 4 {
            continue;
        }
        let s4 = [src[idxs[0]], src[idxs[1]], src[idxs[2]], src[idxs[3]]];
        let d4 = [dst[idxs[0]], dst[idxs[1]], dst[idxs[2]], dst[idxs[3]]];
        if has_degenerate_triple(&s4) || has_degenerate_triple(&d4) {
            continue;
        }
        if let Some(h) = normalized_dlt_homography(&s4, &d4) {
            all_inliers = eval_candidate(h);
        }
    }

    let inlier_ratio = best_inliers.len() as f64 / n as f64;
    if best_inliers.len() >= 4 {
        let in_src: Vec<[f64; 2]> = best_inliers.iter().map(|&i| src[i]).collect();
        let in_dst: Vec<[f64; 2]> = best_inliers.iter().map(|&i| dst[i]).collect();
        if let Some(refined) = normalized_dlt_homography(&in_src, &in_dst) {
            return Some((refined, inlier_ratio));
        }
    }
    best_h.map(|h| (h, inlier_ratio))
}

/// One scale of a precomputed canonical `[-1, 1]^2` inverse-compositional homography template.
struct PlanarIcStage {
    pyr_level: usize,
    uv: Vec<[f64; 2]>,
    t_norm: Vec<f64>,
    jacobian: Vec<[f64; 8]>,
    hessian: [[f64; 8]; 8],
}

struct PlanarIcTemplate {
    h_quad_to_ref: [f64; 9],
    h_ref_to_quad: [f64; 9],
    stages: Vec<PlanarIcStage>,
}

fn point_in_polygon(pt: [f64; 2], poly: &[[f64; 2]]) -> bool {
    if poly.len() < 3 {
        return true;
    }
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let xi = poly[i][0];
        let yi = poly[i][1];
        let xj = poly[j][0];
        let yj = poly[j][1];
        let intersect = ((yi > pt[1]) != (yj > pt[1]))
            && (pt[0] < (xj - xi) * (pt[1] - yi) / ((yj - yi) + 1e-18) + xi);
        if intersect {
            inside = !inside;
        }
        j = i;
    }
    inside
}

impl PlanarIcTemplate {
    fn build(
        ref_pyr: &GrayPyramid,
        ref_quad: &[[f64; 2]; 4],
        mask_poly_px: Option<&[[f64; 2]]>,
    ) -> Option<Self> {
        let h_quad_to_ref = homography_from_quads(&CANONICAL_QUAD, ref_quad)?;
        let h_ref_to_quad = invert_homography(&h_quad_to_ref)?;

        let quad_w = (ref_quad[1][0] - ref_quad[0][0])
            .hypot(ref_quad[1][1] - ref_quad[0][1])
            .max((ref_quad[2][0] - ref_quad[3][0]).hypot(ref_quad[2][1] - ref_quad[3][1]));
        let quad_h = (ref_quad[3][0] - ref_quad[0][0])
            .hypot(ref_quad[3][1] - ref_quad[0][1])
            .max((ref_quad[2][0] - ref_quad[1][0]).hypot(ref_quad[2][1] - ref_quad[1][1]));
        if !quad_w.is_finite() || !quad_h.is_finite() || quad_w < 8.0 || quad_h < 8.0 {
            return None;
        }

        let max_lvl = ref_pyr.num_levels().saturating_sub(1);
        // Coarse-to-fine pyramid schedule capped cleanly to available levels
        let specs: &[(usize, usize)] = match max_lvl {
            0 => &[(0, 32)],
            1 => &[(1, 20), (0, 32)],
            _ => &[(max_lvl.min(2), 18), (1, 24), (0, 34)],
        };

        let mut stages = Vec::with_capacity(specs.len());
        for &(pyr_level, grid_n) in specs {
            let img = &ref_pyr.levels[pyr_level];
            let scale = (1u32 << pyr_level) as f64;
            let inv_scale = 1.0 / scale;
            let eps_u = (2.0 / (quad_w * inv_scale).max(16.0)).clamp(1e-3, 0.15);
            let eps_v = (2.0 / (quad_h * inv_scale).max(16.0)).clamp(1e-3, 0.15);

            let build_stage = |use_mask: bool| -> Option<PlanarIcStage> {
                let mut raw = Vec::with_capacity(grid_n * grid_n);
                let mut sum = 0.0;
                for gy in 0..grid_n {
                    let v = -0.94 + 1.88 * (gy as f64 + 0.5) / grid_n as f64;
                    for gx in 0..grid_n {
                        let u = -0.94 + 1.88 * (gx as f64 + 0.5) / grid_n as f64;
                        let Some(p_ref) = project_point(&h_quad_to_ref, [u, v]) else {
                            continue;
                        };
                        if use_mask
                            && let Some(poly) = mask_poly_px
                            && !point_in_polygon(p_ref, poly)
                        {
                            continue;
                        }
                        let Some(pm_u) = project_point(&h_quad_to_ref, [u - eps_u, v]) else {
                            continue;
                        };
                        let Some(pp_u) = project_point(&h_quad_to_ref, [u + eps_u, v]) else {
                            continue;
                        };
                        let Some(pm_v) = project_point(&h_quad_to_ref, [u, v - eps_v]) else {
                            continue;
                        };
                        let Some(pp_v) = project_point(&h_quad_to_ref, [u, v + eps_v]) else {
                            continue;
                        };

                        let Some(val) =
                            img.sample_bilinear(p_ref[0] * inv_scale, p_ref[1] * inv_scale)
                        else {
                            continue;
                        };
                        let Some(v_mu) =
                            img.sample_bilinear(pm_u[0] * inv_scale, pm_u[1] * inv_scale)
                        else {
                            continue;
                        };
                        let Some(v_pu) =
                            img.sample_bilinear(pp_u[0] * inv_scale, pp_u[1] * inv_scale)
                        else {
                            continue;
                        };
                        let Some(v_mv) =
                            img.sample_bilinear(pm_v[0] * inv_scale, pm_v[1] * inv_scale)
                        else {
                            continue;
                        };
                        let Some(v_pv) =
                            img.sample_bilinear(pp_v[0] * inv_scale, pp_v[1] * inv_scale)
                        else {
                            continue;
                        };
                        let tu = (v_pu - v_mu) / (2.0 * eps_u);
                        let tv = (v_pv - v_mv) / (2.0 * eps_v);
                        raw.push(([u, v], val, tu, tv));
                        sum += val;
                    }
                }
                if raw.len() < 32 {
                    return None;
                }
                let n = raw.len() as f64;
                let mean = sum / n;
                let var = raw.iter().map(|r| (r.1 - mean).powi(2)).sum::<f64>() / n;
                let std = var.sqrt();
                if !std.is_finite() || std < 1e-4 {
                    return None;
                }
                let inv_std = 1.0 / std;
                let mut uv = Vec::with_capacity(raw.len());
                let mut t_norm = Vec::with_capacity(raw.len());
                let mut jacobian = Vec::with_capacity(raw.len());
                let mut hessian = [[0.0f64; 8]; 8];
                for ([u, v], val, tu, tv) in raw {
                    let nv = (val - mean) * inv_std;
                    let ntu = tu * inv_std;
                    let ntv = tv * inv_std;
                    let proj_term = -(ntu * u + ntv * v);
                    let j = [
                        ntu * u,
                        ntu * v,
                        ntu,
                        ntv * u,
                        ntv * v,
                        ntv,
                        proj_term * u,
                        proj_term * v,
                    ];
                    for r in 0..8 {
                        for c in 0..8 {
                            hessian[r][c] += j[r] * j[c];
                        }
                    }
                    uv.push([u, v]);
                    t_norm.push(nv);
                    jacobian.push(j);
                }
                Some(PlanarIcStage {
                    pyr_level,
                    uv,
                    t_norm,
                    jacobian,
                    hessian,
                })
            };

            if let Some(st) = build_stage(true).or_else(|| build_stage(false)) {
                stages.push(st);
            }
        }

        if stages.is_empty() {
            return None;
        }
        Some(Self {
            h_quad_to_ref,
            h_ref_to_quad,
            stages,
        })
    }

    /// Evaluates normalized patch residuals and Huber-robust cost for candidate `h_c` at `stage`.
    fn eval_stage(
        stage: &PlanarIcStage,
        img: &GrayFrame,
        inv_scale: f64,
        h_c: &[f64; 9],
        samples_out: &mut [f64],
    ) -> Option<(f64, f64)> {
        let mut sum = 0.0;
        let mut valid = 0usize;
        for (i, &[u, v]) in stage.uv.iter().enumerate() {
            let w = h_c[6] * u + h_c[7] * v + h_c[8];
            if !w.is_finite() || w.abs() < 1e-8 {
                samples_out[i] = f64::NAN;
                continue;
            }
            let x = ((h_c[0] * u + h_c[1] * v + h_c[2]) / w) * inv_scale;
            let y = ((h_c[3] * u + h_c[4] * v + h_c[5]) / w) * inv_scale;
            if let Some(val) = img.sample_bilinear(x, y) {
                samples_out[i] = val;
                sum += val;
                valid += 1;
            } else {
                samples_out[i] = f64::NAN;
            }
        }
        if valid * 2 < stage.uv.len() || valid < 16 {
            return None;
        }
        let mean = sum / valid as f64;
        let mut var = 0.0;
        for &v in samples_out.iter() {
            if v.is_finite() {
                var += (v - mean).powi(2);
            }
        }
        let std = (var / valid as f64).sqrt();
        if !std.is_finite() || std < 1e-4 {
            return None;
        }
        let inv_std = 1.0 / std;
        let huber_delta = 1.5;
        let mut cost = 0.0;
        let mut dot = 0.0;
        let mut norm_t = 0.0;
        let mut norm_i = 0.0;
        for i in 0..stage.uv.len() {
            let raw = samples_out[i];
            if raw.is_finite() {
                let ni = (raw - mean) * inv_std;
                samples_out[i] = ni;
                let t = stage.t_norm[i];
                let r = ni - t;
                let ar = r.abs();
                cost += if ar <= huber_delta {
                    0.5 * r * r
                } else {
                    huber_delta * (ar - 0.5 * huber_delta)
                };
                dot += ni * t;
                norm_t += t * t;
                norm_i += ni * ni;
            }
        }
        let denom = (norm_t * norm_i).sqrt();
        let conf = if denom > 1e-9 {
            ((dot / denom).clamp(-1.0, 1.0) * 0.5 + 0.5).clamp(0.0, 1.0)
        } else {
            0.0
        };
        Some((cost / valid as f64, conf))
    }

    /// Refines `h_ref_to_cur` using coarse-to-fine Inverse-Compositional Levenberg-Marquardt.
    fn refine(
        &self,
        cur_pyr: &GrayPyramid,
        init_h_ref_to_cur: [f64; 9],
        max_iters: u32,
    ) -> ([f64; 9], f64) {
        let Some(mut h_c) =
            normalize_homography(mul_homography(&init_h_ref_to_cur, &self.h_quad_to_ref))
        else {
            return (init_h_ref_to_cur, 0.0);
        };

        let mut final_conf = 0.0;
        let iters_per_stage = max_iters.clamp(4, 30);

        for stage in &self.stages {
            let img = &cur_pyr.levels[stage.pyr_level];
            let inv_scale = 1.0 / (1u32 << stage.pyr_level) as f64;
            let n = stage.uv.len();
            let mut cur_buf = vec![0.0f64; n];
            let mut cand_buf = vec![0.0f64; n];

            let Some((mut cur_cost, mut conf)) =
                Self::eval_stage(stage, img, inv_scale, &h_c, &mut cur_buf)
            else {
                continue;
            };
            final_conf = conf;
            let mut lambda = 1e-3;
            let huber_delta = 1.5;

            for _ in 0..iters_per_stage {
                let mut b = [0.0f64; 8];
                let mut has_outliers = false;
                for i in 0..n {
                    let v = cur_buf[i];
                    if !v.is_finite() {
                        has_outliers = true;
                        continue;
                    }
                    let r = v - stage.t_norm[i];
                    let ar = r.abs();
                    let w = if ar <= huber_delta {
                        1.0
                    } else {
                        has_outliers = true;
                        huber_delta / ar
                    };
                    let wr = w * r;
                    let j = &stage.jacobian[i];
                    for k in 0..8 {
                        b[k] += j[k] * wr;
                    }
                }

                // Reuse precomputed Hessian when all samples are inliers; otherwise build weighted Hessian.
                let mut a = if !has_outliers {
                    stage.hessian
                } else {
                    let mut wh = [[0.0f64; 8]; 8];
                    for i in 0..n {
                        let v = cur_buf[i];
                        if !v.is_finite() {
                            continue;
                        }
                        let ar = (v - stage.t_norm[i]).abs();
                        let w = if ar <= huber_delta {
                            1.0
                        } else {
                            huber_delta / ar
                        };
                        let j = &stage.jacobian[i];
                        for r in 0..8 {
                            let wjr = w * j[r];
                            for c in 0..8 {
                                wh[r][c] += wjr * j[c];
                            }
                        }
                    }
                    wh
                };

                for (k, row) in a.iter_mut().enumerate() {
                    row[k] += lambda * row[k].max(1.0);
                }

                let Some(dp) = solve_linear_8x8(a, b) else {
                    lambda = (lambda * 10.0).min(1e6);
                    continue;
                };

                let dh = [
                    1.0 + dp[0],
                    dp[1],
                    dp[2],
                    dp[3],
                    1.0 + dp[4],
                    dp[5],
                    dp[6],
                    dp[7],
                    1.0,
                ];
                let Some(dh_inv) = invert_homography(&dh) else {
                    lambda = (lambda * 10.0).min(1e6);
                    continue;
                };
                let Some(cand_hc) = normalize_homography(mul_homography(&h_c, &dh_inv)) else {
                    lambda = (lambda * 10.0).min(1e6);
                    continue;
                };

                // Reject self-intersecting / inverted quad updates
                if !is_convex_quad_from_hc(&cand_hc) {
                    lambda = (lambda * 10.0).min(1e6);
                    continue;
                }

                if let Some((cand_cost, cand_conf)) =
                    Self::eval_stage(stage, img, inv_scale, &cand_hc, &mut cand_buf)
                {
                    if cand_cost < cur_cost {
                        let max_corner_step = max_corner_delta(&h_c, &cand_hc);
                        h_c = cand_hc;
                        cur_cost = cand_cost;
                        conf = cand_conf;
                        final_conf = conf;
                        std::mem::swap(&mut cur_buf, &mut cand_buf);
                        lambda = (lambda * 0.5).max(1e-6);
                        if max_corner_step < 1e-3 {
                            break;
                        }
                    } else {
                        lambda = (lambda * 4.0).min(1e6);
                        if lambda >= 1e5 {
                            break;
                        }
                    }
                } else {
                    lambda = (lambda * 4.0).min(1e6);
                }
            }
        }

        let h_ref_to_cur = normalize_homography(mul_homography(&h_c, &self.h_ref_to_quad))
            .unwrap_or(init_h_ref_to_cur);
        (h_ref_to_cur, final_conf)
    }
}

fn is_convex_quad_from_hc(h_c: &[f64; 9]) -> bool {
    let mut q = [[0.0; 2]; 4];
    for i in 0..4 {
        let Some(p) = project_point(h_c, CANONICAL_QUAD[i]) else {
            return false;
        };
        q[i] = p;
    }
    let mut sign = 0.0f64;
    for i in 0..4 {
        let a = q[i];
        let b = q[(i + 1) % 4];
        let c = q[(i + 2) % 4];
        let cross = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
        if !cross.is_finite() || cross.abs() < 4.0 {
            return false;
        }
        if sign == 0.0 {
            sign = cross;
        } else if sign * cross <= 0.0 {
            return false;
        }
    }
    true
}

fn max_corner_delta(h_a: &[f64; 9], h_b: &[f64; 9]) -> f64 {
    let mut max_d = 0.0f64;
    for &c in &CANONICAL_QUAD {
        if let (Some(pa), Some(pb)) = (project_point(h_a, c), project_point(h_b, c)) {
            max_d = max_d.max((pa[0] - pb[0]).hypot(pa[1] - pb[1]));
        }
    }
    max_d
}

/// Picks well-textured interior feature seed points inside `ref_quad` (nudged to local peak
/// gradient energy within ±2 px so flat areas are avoided).
fn seed_planar_features(
    ref_frame: &GrayFrame,
    h_quad_to_ref: &[f64; 9],
    cols: u32,
    rows: u32,
) -> Vec<[f64; 2]> {
    let cols = cols.clamp(3, 10) as usize;
    let rows = rows.clamp(3, 10) as usize;
    let mut pts = Vec::with_capacity(cols * rows);
    for ry in 0..rows {
        let v = -0.82 + 1.64 * (ry as f64 + 0.5) / rows as f64;
        for rx in 0..cols {
            let u = -0.82 + 1.64 * (rx as f64 + 0.5) / cols as f64;
            let Some(base) = project_point(h_quad_to_ref, [u, v]) else {
                continue;
            };
            let mut best = base;
            let mut best_energy = -1.0;
            for oy in -2..=2 {
                for ox in -2..=2 {
                    let cx = base[0] + ox as f64;
                    let cy = base[1] + oy as f64;
                    if let Some((_, gx, gy)) = ref_frame.sample_grad(cx, cy) {
                        let e = gx * gx + gy * gy;
                        if e > best_energy {
                            best_energy = e;
                            best = [cx, cy];
                        }
                    }
                }
            }
            pts.push(best);
        }
    }
    pts
}

fn track_planar_internal(
    frames: &[GrayFrame],
    start_frame: i64,
    reference_index: usize,
    reference_quad: [[f64; 2]; 4],
    direction: TrackDirection,
    config: &PlanarTrackConfig,
    mask_poly_px: Option<&[[f64; 2]]>,
) -> Result<PlanarTrackCurve, String> {
    if frames.is_empty() {
        return Err("cannot planar-track an empty frame sequence".into());
    }
    if reference_index >= frames.len() {
        return Err(format!(
            "reference frame index {reference_index} out of range (len {})",
            frames.len()
        ));
    }

    let ref_pyr = GrayPyramid::build(frames[reference_index].clone(), config.pyramid_levels);
    let tpl = PlanarIcTemplate::build(&ref_pyr, &reference_quad, mask_poly_px)
        .ok_or_else(|| "planar quad is degenerate or lacks trackable image contrast".to_owned())?;
    let seed_pts = seed_planar_features(
        &ref_pyr.levels[0],
        &tpl.h_quad_to_ref,
        config.grid_cols,
        config.grid_rows,
    );

    let klt_cfg = PointTrackConfig {
        pattern_radius: 7,
        search_radius: 16,
        pyramid_levels: config.pyramid_levels.min(4),
        max_iterations: 10,
        min_confidence: 0.4,
        forward_backward_threshold: 2.0,
        update_template: true,
    };

    let mut samples = Vec::with_capacity(frames.len());
    samples.push(PlanarTrackSample {
        frame: start_frame + reference_index as i64,
        quad: reference_quad,
        homography: IDENTITY_HOMOGRAPHY,
        confidence: 1.0,
        inlier_ratio: 1.0,
        occluded: false,
    });

    let mut track_sweep = |indices: &[usize]| {
        if indices.is_empty() {
            return;
        }
        let mut prev_pyr = ref_pyr.clone();
        let mut cur_pyr = ref_pyr.clone();
        let mut prev_h = IDENTITY_HOMOGRAPHY;
        let mut prev_dh = IDENTITY_HOMOGRAPHY;
        let mut prev_src = Vec::with_capacity(seed_pts.len());
        let mut cur_dst = Vec::with_capacity(seed_pts.len());

        for &idx in indices {
            cur_pyr.rebuild_from(&frames[idx], config.pyramid_levels);

            // Stage 1: Predict interior correspondences via previous velocity & KLT, solve RANSAC DLT
            prev_src.clear();
            cur_dst.clear();
            let predicted_h =
                normalize_homography(mul_homography(&prev_dh, &prev_h)).unwrap_or(prev_h);
            for &sp in &seed_pts {
                let Some(p_prev) = project_point(&prev_h, sp) else {
                    continue;
                };
                let p_guess = project_point(&predicted_h, sp).unwrap_or(p_prev);
                let (p_cur, conf) = klt_track_point(&prev_pyr, &cur_pyr, p_prev, p_guess, &klt_cfg);
                if conf < klt_cfg.min_confidence {
                    continue;
                }
                let (p_back, _) = klt_track_point(&cur_pyr, &prev_pyr, p_cur, p_prev, &klt_cfg);
                if (p_back[0] - p_prev[0]).hypot(p_back[1] - p_prev[1])
                    <= klt_cfg.forward_backward_threshold
                {
                    prev_src.push(p_prev);
                    cur_dst.push(p_cur);
                }
            }

            let (init_h, inlier_ratio) = if let Some((dh, ratio)) = ransac_homography_dlt(
                &prev_src,
                &cur_dst,
                config.ransac_iterations,
                config.ransac_threshold_px,
            ) {
                let composed = normalize_homography(mul_homography(&dh, &prev_h)).unwrap_or(prev_h);
                (composed, ratio)
            } else {
                (predicted_h, 0.0)
            };

            // Stage 2: Multi-scale Inverse-Compositional LM refinement against reference template
            let (mut best_h, mut best_conf) =
                tpl.refine(&cur_pyr, init_h, config.max_ic_iterations);

            // Fallback check from constant-velocity prediction if Stage 1 had low inliers
            if best_conf < 0.75 || inlier_ratio < 0.5 {
                let (alt_h, alt_conf) = tpl.refine(&cur_pyr, predicted_h, config.max_ic_iterations);
                if alt_conf > best_conf {
                    best_h = alt_h;
                    best_conf = alt_conf;
                }
            }

            let mut quad = reference_quad;
            let mut quad_ok = true;
            for i in 0..4 {
                if let Some(p) = project_point(&best_h, reference_quad[i]) {
                    quad[i] = p;
                } else {
                    quad_ok = false;
                }
            }
            let occluded = !quad_ok || best_conf < config.min_confidence;

            samples.push(PlanarTrackSample {
                frame: start_frame + idx as i64,
                quad,
                homography: best_h,
                confidence: best_conf,
                inlier_ratio,
                occluded,
            });

            if !occluded {
                if let Some(prev_inv) = invert_homography(&prev_h)
                    && let Some(step_dh) = normalize_homography(mul_homography(&best_h, &prev_inv))
                {
                    prev_dh = step_dh;
                }
                prev_h = best_h;
            }
            std::mem::swap(&mut prev_pyr, &mut cur_pyr);
        }
    };

    if matches!(
        direction,
        TrackDirection::Forward | TrackDirection::Bidirectional
    ) {
        let fwd: Vec<usize> = ((reference_index + 1)..frames.len()).collect();
        track_sweep(&fwd);
    }
    if matches!(
        direction,
        TrackDirection::Backward | TrackDirection::Bidirectional
    ) {
        let bwd: Vec<usize> = (0..reference_index).rev().collect();
        track_sweep(&bwd);
    }

    samples.sort_by_key(|s| s.frame);
    Ok(PlanarTrackCurve {
        reference_frame: start_frame + reference_index as i64,
        reference_quad,
        samples,
    })
}

/// Tracks a 4-corner planar quad across an in-memory sequence of grayscale frames.
pub fn track_planar_sequence(
    frames: &[GrayFrame],
    start_frame: i64,
    reference_index: usize,
    reference_quad: [[f64; 2]; 4],
    direction: TrackDirection,
    config: &PlanarTrackConfig,
) -> Result<PlanarTrackCurve, String> {
    track_planar_internal(
        frames,
        start_frame,
        reference_index,
        reference_quad,
        direction,
        config,
        None,
    )
}

/// Tracks a closed Bézier mask polygon (normalized `[0..1]` vertex coordinates) across
/// an in-memory frame sequence by solving per-frame planar homographies and warping every
/// vertex and handle.
pub fn track_mask_sequence(
    frames: &[GrayFrame],
    start_frame: i64,
    reference_index: usize,
    base_vertices: &[PathVertex],
    direction: TrackDirection,
    config: &PlanarTrackConfig,
) -> Result<MaskTrackCurve, String> {
    if frames.is_empty() {
        return Err("cannot mask-track an empty frame sequence".into());
    }
    if base_vertices.len() < 3 {
        return Err("mask polygon requires at least 3 vertices".into());
    }
    let w = f64::from(frames[0].width);
    let h = f64::from(frames[0].height);
    let poly_px: Vec<[f64; 2]> = base_vertices
        .iter()
        .map(|v| [v.position[0] * w, v.position[1] * h])
        .collect();

    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &[x, y] in &poly_px {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    let pad = 6.0;
    let x0 = (min_x - pad).clamp(2.0, (w - 4.0).max(2.0));
    let y0 = (min_y - pad).clamp(2.0, (h - 4.0).max(2.0));
    let x1 = (max_x + pad).clamp(x0 + 8.0, (w - 2.0).max(x0 + 8.0));
    let y1 = (max_y + pad).clamp(y0 + 8.0, (h - 2.0).max(y0 + 8.0));
    let ref_quad = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];

    let planar = track_planar_internal(
        frames,
        start_frame,
        reference_index,
        ref_quad,
        direction,
        config,
        Some(&poly_px),
    )?;

    let samples = planar
        .samples
        .into_iter()
        .map(|s| {
            let warped = warp_mask_vertices(&s.homography, base_vertices, w, h)
                .into_iter()
                .map(TrackPathVertex::from)
                .collect();
            MaskTrackSample {
                frame: s.frame,
                vertices: warped,
                homography: s.homography,
                confidence: s.confidence,
                occluded: s.occluded,
            }
        })
        .collect();

    Ok(MaskTrackCurve {
        reference_frame: start_frame + reference_index as i64,
        width: w,
        height: h,
        samples,
    })
}

/// Decodes a bounded span of video frames `[start_frame, end_frame]` (inclusive) into grayscale
/// luma frames using FFmpeg's [`SoftwareDecoder`]. Drops decoded YUV buffers immediately.
pub fn decode_video_luma_span(
    path: &Path,
    start_frame: i64,
    end_frame: i64,
) -> Result<Vec<GrayFrame>, String> {
    if end_frame < start_frame {
        return Err("end_frame must be >= start_frame".into());
    }
    let mut decoder = SoftwareDecoder::open(path).map_err(|e| format!("open video: {e}"))?;
    let info = decoder.info().clone();
    let fps = info
        .frame_rate
        .map(editor_types::Rational::as_f64)
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(30.0);
    let count = (end_frame - start_frame + 1) as usize;
    let mut frames = Vec::with_capacity(count);
    for offset in 0..count {
        let f = start_frame + offset as i64;
        let t_sec = (f.max(0) as f64) / fps;
        let Some(mem) = decoder
            .frame_at(t_sec)
            .map_err(|e| format!("decode frame {f}: {e}"))?
        else {
            break;
        };
        frames.push(GrayFrame::from_memory_frame(&mem)?);
    }
    if frames.is_empty() {
        return Err("no video frames decoded in requested span".into());
    }
    Ok(frames)
}

pub fn track_point_video(
    path: &Path,
    start_frame: i64,
    end_frame: i64,
    reference_frame: i64,
    reference_position: [f64; 2],
    direction: TrackDirection,
    config: &PointTrackConfig,
) -> Result<PointTrackCurve, String> {
    let frames = decode_video_luma_span(path, start_frame, end_frame)?;
    let ref_idx =
        (reference_frame - start_frame).clamp(0, (frames.len().saturating_sub(1)) as i64) as usize;
    track_point_sequence(
        &frames,
        start_frame,
        ref_idx,
        reference_position,
        direction,
        config,
    )
}

pub fn track_planar_video(
    path: &Path,
    start_frame: i64,
    end_frame: i64,
    reference_frame: i64,
    reference_quad: [[f64; 2]; 4],
    direction: TrackDirection,
    config: &PlanarTrackConfig,
) -> Result<PlanarTrackCurve, String> {
    let frames = decode_video_luma_span(path, start_frame, end_frame)?;
    let ref_idx =
        (reference_frame - start_frame).clamp(0, (frames.len().saturating_sub(1)) as i64) as usize;
    track_planar_sequence(
        &frames,
        start_frame,
        ref_idx,
        reference_quad,
        direction,
        config,
    )
}

pub fn track_mask_video(
    path: &Path,
    start_frame: i64,
    end_frame: i64,
    reference_frame: i64,
    base_vertices: &[PathVertex],
    direction: TrackDirection,
    config: &PlanarTrackConfig,
) -> Result<MaskTrackCurve, String> {
    let frames = decode_video_luma_span(path, start_frame, end_frame)?;
    let ref_idx =
        (reference_frame - start_frame).clamp(0, (frames.len().saturating_sub(1)) as i64) as usize;
    track_mask_sequence(
        &frames,
        start_frame,
        ref_idx,
        base_vertices,
        direction,
        config,
    )
}

/// Warps a source `GrayFrame` by a forward homography `h_src_to_dst` (using inverse mapping
/// with bilinear sampling) to synthesize exact ground-truth frames for verification & tests.
pub fn warp_frame_homography(src: &GrayFrame, h_src_to_dst: &[f64; 9]) -> Option<GrayFrame> {
    let h_inv = invert_homography(h_src_to_dst)?;
    let w = src.width as usize;
    let h = src.height as usize;
    let mut out = vec![0.0f32; w * h];
    for y in 0..h {
        let yf = y as f64;
        let row = &mut out[y * w..(y + 1) * w];
        for (x, pixel) in row.iter_mut().enumerate() {
            let xf = x as f64;
            let pw = h_inv[6] * xf + h_inv[7] * yf + h_inv[8];
            if pw.abs() > 1e-10 {
                let sx = (h_inv[0] * xf + h_inv[1] * yf + h_inv[2]) / pw;
                let sy = (h_inv[3] * xf + h_inv[4] * yf + h_inv[5]) / pw;
                *pixel = src.sample_bilinear_clamped(sx, sy) as f32;
            }
        }
    }
    Some(GrayFrame {
        width: src.width,
        height: src.height,
        data: out,
    })
}
