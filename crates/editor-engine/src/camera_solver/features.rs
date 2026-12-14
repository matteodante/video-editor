use std::sync::atomic::AtomicBool;

use super::types::{CameraSolveConfig, CameraSolveError, CameraSolveProgress, check_cancelled};
use crate::tracker::{GrayFrame, GrayPyramid};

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
    let use_level1 = base.width >= 1280 && pyr.levels.len() >= 2;
    let img = if use_level1 { &pyr.levels[1] } else { base };
    let scale = if use_level1 { 2.0 } else { 1.0 };

    let w = img.width as usize;
    let h = img.height as usize;
    let b = ((border as f64 / scale).ceil() as usize).max(4);
    if w <= 2 * b + 4 || h <= 2 * b + 4 {
        return Vec::new();
    }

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

struct KltScratch {
    samples: Vec<(f64, f64, f64, f64, f64)>,
}

impl KltScratch {
    fn new() -> Self {
        Self {
            samples: Vec::with_capacity(169),
        }
    }
}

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
pub(super) struct Tracklet {
    pub(super) id: u32,
    pub(super) obs: Vec<(usize, [f64; 2])>,
    last_vel: [f64; 2],
    active: bool,
}

pub(super) fn extract_tracklets_from_source(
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

    tracklets.retain(|t| t.obs.len() >= 2);
    Ok(tracklets)
}
