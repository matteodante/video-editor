use std::path::Path;
use std::sync::atomic::AtomicBool;

use glam::DVec3;

use super::bundle::{
    BaLandmark, BaObservation, compute_ba_rms, prune_ba_outliers, run_bundle_adjustment,
};
use super::features::{Tracklet, extract_tracklets_from_source};
use super::linalg::{mat3_to_row_major, rotation_w2c_to_camera_orientation_deg, unwrap_euler_deg};
use super::pnp::resect_frame_pnp;
use super::two_view::{estimate_two_view_pose, max_triangulation_angle_rad, triangulate_multiview};
use super::types::{
    CamPose, CameraSolveConfig, CameraSolveError, CameraSolveProgress, CameraSolveResult,
    FocalLengthMode, SolvedCameraPose, SolvedTrackPoint3D, TrackObservation2D, check_cancelled,
    estimate_solve_memory_bytes,
};
use crate::ram_cache::MemoryBudget;
use crate::tracker::GrayFrame;
use editor_media::decode::SoftwareDecoder;

fn initial_focal_px(width: u32, config: &CameraSolveConfig) -> (f64, bool) {
    let w = f64::from(width);
    match config.focal_mode {
        FocalLengthMode::FixedPx { focal_length_px } => (focal_length_px.max(10.0), false),
        FocalLengthMode::FixedMm { focal_length_mm } => {
            let f = w * focal_length_mm.max(1.0) / config.film_size_mm.max(1.0);
            (f, false)
        }
        FocalLengthMode::Auto => {
            let f = config
                .initial_focal_px_hint
                .filter(|v| v.is_finite() && *v > 10.0)
                .unwrap_or_else(|| w * 50.0 / config.film_size_mm.max(1.0));
            (f, true)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn solve_sfm_from_tracklets(
    tracklets: &[Tracklet],
    frame_count: usize,
    width: u32,
    height: u32,
    start_frame: i64,
    config: &CameraSolveConfig,
    estimated_memory_bytes: u64,
    cancel: Option<&AtomicBool>,
    on_progress: &mut impl FnMut(CameraSolveProgress),
) -> Result<CameraSolveResult, CameraSolveError> {
    if tracklets.len() < 12 {
        return Err(CameraSolveError::InsufficientParallax(format!(
            "only {} multi-frame tracklets found (need at least 12)",
            tracklets.len()
        )));
    }

    let cx = f64::from(width) * 0.5;
    let cy = f64::from(height) * 0.5;
    let (mut focal_px, optimize_focal) = initial_focal_px(width, config);

    let mut frame_tracks: Vec<Vec<(usize, [f64; 2])>> = vec![Vec::new(); frame_count];
    for (t_idx, tr) in tracklets.iter().enumerate() {
        for &(f_idx, uv) in &tr.obs {
            if f_idx < frame_count {
                frame_tracks[f_idx].push((t_idx, uv));
            }
        }
    }

    on_progress(CameraSolveProgress {
        progress: 0.36,
        stage: "initializing".into(),
        track_count: tracklets.len(),
        solved_frames: 0,
        total_frames: frame_count,
        rms_error_px: 0.0,
    });

    let init_a = 0usize;
    let mut candidate_bs: Vec<usize> = Vec::new();
    let max_span = frame_count.saturating_sub(1);
    for frac in [0.30, 0.45, 0.20, 0.60, 0.15, 0.75] {
        let b = ((max_span as f64 * frac).round() as usize).clamp(1, max_span);
        if !candidate_bs.contains(&b) {
            candidate_bs.push(b);
        }
    }
    if !candidate_bs.contains(&max_span) {
        candidate_bs.push(max_span);
    }

    let collect_pair_corrs = |fa: usize, fb: usize| -> Vec<(usize, [f64; 2], [f64; 2])> {
        let mut out = Vec::new();
        for &(t_idx, uva) in &frame_tracks[fa] {
            if let Ok(pos) = tracklets[t_idx].obs.binary_search_by_key(&fb, |&(f, _)| f) {
                out.push((t_idx, uva, tracklets[t_idx].obs[pos].1));
            }
        }
        out
    };

    type TwoViewInit = (usize, CamPose, Vec<(usize, DVec3)>, f64);
    let mut best_init: Option<TwoViewInit> = None;
    for &fb in &candidate_bs {
        check_cancelled(cancel)?;
        let corrs = collect_pair_corrs(init_a, fb);
        if corrs.len() < 16 {
            continue;
        }
        let mut disps: Vec<f64> = corrs
            .iter()
            .map(|&(_, a, b)| (a[0] - b[0]).hypot(a[1] - b[1]))
            .collect();
        disps.sort_by(f64::total_cmp);
        let median_disp = disps[disps.len() / 2];
        if median_disp < 4.0 && best_init.is_some() {
            continue;
        }
        if let Some((pose_b, pts)) = estimate_two_view_pose(&corrs, focal_px, cx, cy, 320) {
            let p0 = CamPose::identity();
            let good_angles = pts
                .iter()
                .filter(|(_, x)| max_triangulation_angle_rad(*x, &[p0, pose_b]) > 0.025)
                .count();
            let score = (good_angles as f64) * median_disp.sqrt().min(16.0);
            if good_angles >= 12
                && best_init
                    .as_ref()
                    .is_none_or(|(_, _, _, best_sc)| score > *best_sc)
            {
                best_init = Some((fb, pose_b, pts, score));
            }
        }
    }

    let Some((init_b, pose_b, init_pts, _)) = best_init else {
        return Err(CameraSolveError::InsufficientParallax(
            "unable to find a valid two-view stereo initialization pair with positive cheirality"
                .into(),
        ));
    };

    let mut poses = vec![CamPose::unsolved(); frame_count];
    poses[init_a] = CamPose::identity();
    poses[init_b] = pose_b;

    let mut track_to_lm: Vec<Option<usize>> = vec![None; tracklets.len()];
    let mut landmarks: Vec<BaLandmark> = Vec::with_capacity(tracklets.len());
    for (t_idx, pos3d) in init_pts {
        let mut obs = Vec::new();
        for &(fi, uv) in &tracklets[t_idx].obs {
            if fi == init_a || fi == init_b {
                obs.push(BaObservation { cam_idx: fi, uv });
            }
        }
        if obs.len() >= 2 {
            track_to_lm[t_idx] = Some(landmarks.len());
            landmarks.push(BaLandmark {
                track_idx: t_idx,
                pos: pos3d,
                obs,
            });
        }
    }

    let _ = run_bundle_adjustment(
        &mut poses,
        &mut landmarks,
        &mut focal_px,
        false,
        cx,
        cy,
        init_a,
        config.huber_delta_px,
        8,
        cancel,
    )?;

    let mut order = Vec::with_capacity(frame_count.saturating_sub(2));
    for f_idx in (init_a + 1)..init_b {
        order.push(f_idx);
    }
    for f_idx in (init_b + 1)..frame_count {
        order.push(f_idx);
    }

    let mut solved_count = 2usize;
    let mut since_last_ba = 0usize;

    for (step_idx, &f_idx) in order.iter().enumerate() {
        check_cancelled(cancel)?;

        let mut corrs_2d3d: Vec<(DVec3, [f64; 2])> = Vec::new();
        for &(t_idx, uv) in &frame_tracks[f_idx] {
            if let Some(lm_idx) = track_to_lm[t_idx] {
                corrs_2d3d.push((landmarks[lm_idx].pos, uv));
            }
        }

        let mut priors = Vec::with_capacity(3);
        if f_idx > 0 && poses[f_idx - 1].solved {
            let prev1 = poses[f_idx - 1];
            priors.push(prev1);
            if f_idx > 1 && poses[f_idx - 2].solved {
                let prev2 = poses[f_idx - 2];
                let dr = prev1.r * prev2.r.transpose();
                let r_extrap = dr * prev1.r;
                let c1 = prev1.center();
                let c2 = prev2.center();
                let c_extrap = c1 + (c1 - c2);
                priors.push(CamPose {
                    r: r_extrap,
                    t: -(r_extrap * c_extrap),
                    solved: true,
                });
            }
        }
        if f_idx + 1 < frame_count && poses[f_idx + 1].solved {
            priors.push(poses[f_idx + 1]);
        }

        let solved_pose = if corrs_2d3d.len() >= 4 {
            resect_frame_pnp(&corrs_2d3d, &priors, focal_px, cx, cy, 80)
        } else {
            None
        };

        let pose_k = match solved_pose {
            Some(p) => p,
            None => priors.first().copied().ok_or_else(|| {
                CameraSolveError::SolveFailed(format!(
                    "failed to resect camera pose at frame {}",
                    start_frame + f_idx as i64
                ))
            })?,
        };
        poses[f_idx] = pose_k;
        solved_count += 1;
        since_last_ba += 1;

        for &(t_idx, uv) in &frame_tracks[f_idx] {
            if let Some(lm_idx) = track_to_lm[t_idx] {
                let lm = &mut landmarks[lm_idx];
                if let Some(proj) = pose_k.project(lm.pos, focal_px, cx, cy)
                    && (proj[0] - uv[0]).hypot(proj[1] - uv[1]) < 6.0
                {
                    lm.obs.push(BaObservation { cam_idx: f_idx, uv });
                }
            } else {
                let mut solved_obs: Vec<(CamPose, [f64; 2])> = Vec::new();
                let mut solved_cams: Vec<CamPose> = Vec::new();
                let mut ba_obs: Vec<BaObservation> = Vec::new();
                for &(fi, uvi) in &tracklets[t_idx].obs {
                    if poses[fi].solved {
                        solved_obs.push((poses[fi], uvi));
                        solved_cams.push(poses[fi]);
                        ba_obs.push(BaObservation {
                            cam_idx: fi,
                            uv: uvi,
                        });
                    }
                }
                if solved_obs.len() >= 2
                    && let Some(pt3d) = triangulate_multiview(&solved_obs, focal_px, cx, cy)
                {
                    let angle = max_triangulation_angle_rad(pt3d, &solved_cams);
                    let all_ok = angle > 0.015
                        && solved_obs.iter().all(|&(p, uvi)| {
                            let pc = p.r * pt3d + p.t;
                            pc.z > 1e-3
                                && pc.z < 1000.0
                                && p.project(pt3d, focal_px, cx, cy)
                                    .is_some_and(|pr| (pr[0] - uvi[0]).hypot(pr[1] - uvi[1]) < 3.5)
                        });
                    if all_ok {
                        track_to_lm[t_idx] = Some(landmarks.len());
                        landmarks.push(BaLandmark {
                            track_idx: t_idx,
                            pos: pt3d,
                            obs: ba_obs,
                        });
                    }
                }
            }
        }

        if since_last_ba >= 18 && step_idx + 4 < order.len() {
            since_last_ba = 0;
            let _ = run_bundle_adjustment(
                &mut poses,
                &mut landmarks,
                &mut focal_px,
                optimize_focal,
                cx,
                cy,
                init_a,
                config.huber_delta_px,
                5,
                cancel,
            )?;
        }

        if step_idx % 4 == 0 || step_idx + 1 == order.len() {
            let frac = (step_idx + 1) as f64 / order.len().max(1) as f64;
            on_progress(CameraSolveProgress {
                progress: 0.40 + 0.30 * frac,
                stage: "resectioning".into(),
                track_count: landmarks.len(),
                solved_frames: solved_count,
                total_frames: frame_count,
                rms_error_px: compute_ba_rms(&poses, &landmarks, focal_px, cx, cy),
            });
        }
    }

    on_progress(CameraSolveProgress {
        progress: 0.72,
        stage: "bundleAdjustment".into(),
        track_count: landmarks.len(),
        solved_frames: solved_count,
        total_frames: frame_count,
        rms_error_px: compute_ba_rms(&poses, &landmarks, focal_px, cx, cy),
    });

    let first_pass_iters = if optimize_focal {
        config.max_ba_iterations.max(40)
    } else {
        (config.max_ba_iterations * 2 / 3).max(8)
    };
    let _ = run_bundle_adjustment(
        &mut poses,
        &mut landmarks,
        &mut focal_px,
        optimize_focal,
        cx,
        cy,
        init_a,
        config.huber_delta_px,
        first_pass_iters,
        cancel,
    )?;

    prune_ba_outliers(&poses, &mut landmarks, focal_px, cx, cy, 2.0);

    let polish_iters = (config.max_ba_iterations / 2).max(6);
    let _ = run_bundle_adjustment(
        &mut poses,
        &mut landmarks,
        &mut focal_px,
        optimize_focal,
        cx,
        cy,
        init_a,
        config.huber_delta_px.min(1.5),
        polish_iters,
        cancel,
    )?;

    prune_ba_outliers(&poses, &mut landmarks, focal_px, cx, cy, 1.2);

    let final_rms = run_bundle_adjustment(
        &mut poses,
        &mut landmarks,
        &mut focal_px,
        optimize_focal,
        cx,
        cy,
        init_a,
        0.8,
        8,
        cancel,
    )?;

    on_progress(CameraSolveProgress {
        progress: 0.96,
        stage: "finalizing".into(),
        track_count: landmarks.len(),
        solved_frames: solved_count,
        total_frames: frame_count,
        rms_error_px: final_rms,
    });

    let mut frame_err_sq = vec![0.0f64; frame_count];
    let mut frame_inliers = vec![0usize; frame_count];
    let mut points_3d = Vec::with_capacity(landmarks.len());

    for lm in &landmarks {
        let mut obs_out = Vec::with_capacity(lm.obs.len());
        let mut err_sum = 0.0;
        for o in &lm.obs {
            let err = poses[o.cam_idx]
                .project(lm.pos, focal_px, cx, cy)
                .map_or(0.0, |p| (p[0] - o.uv[0]).hypot(p[1] - o.uv[1]));
            frame_err_sq[o.cam_idx] += err * err;
            frame_inliers[o.cam_idx] += 1;
            err_sum += err;
            obs_out.push(TrackObservation2D {
                frame: start_frame + o.cam_idx as i64,
                position: o.uv,
                reprojection_error_px: err,
            });
        }
        obs_out.sort_by_key(|o| o.frame);
        let mean_err = if obs_out.is_empty() {
            0.0
        } else {
            err_sum / obs_out.len() as f64
        };
        points_3d.push(SolvedTrackPoint3D {
            id: tracklets[lm.track_idx].id,
            position: lm.pos.to_array(),
            mean_reprojection_error_px: mean_err,
            observations: obs_out,
        });
    }

    let mut solved_poses = Vec::with_capacity(frame_count);
    let mut prev_orient: Option<[f64; 3]> = None;
    for (fi, pose) in poses.iter().enumerate() {
        let mut orient = rotation_w2c_to_camera_orientation_deg(pose.r);
        if let Some(prev) = prev_orient {
            orient = unwrap_euler_deg(prev, orient);
        }
        prev_orient = Some(orient);
        let rms = if frame_inliers[fi] > 0 {
            (frame_err_sq[fi] / frame_inliers[fi] as f64).sqrt()
        } else {
            0.0
        };
        solved_poses.push(SolvedCameraPose {
            frame: start_frame + fi as i64,
            position: pose.center().to_array(),
            orientation: orient,
            rotation_w2c: mat3_to_row_major(pose.r),
            translation_w2c: pose.t.to_array(),
            reprojection_rms_px: rms,
            inlier_count: frame_inliers[fi],
        });
    }

    let focal_length_mm = focal_px * config.film_size_mm / f64::from(width).max(1.0);
    on_progress(CameraSolveProgress {
        progress: 1.0,
        stage: "finalizing".into(),
        track_count: points_3d.len(),
        solved_frames: solved_poses.len(),
        total_frames: frame_count,
        rms_error_px: final_rms,
    });

    Ok(CameraSolveResult {
        width,
        height,
        start_frame,
        focal_length_px: focal_px,
        focal_length_mm,
        film_size_mm: config.film_size_mm,
        principal_point: [cx, cy],
        rms_reprojection_error_px: final_rms,
        extracted_track_count: tracklets.len(),
        poses: solved_poses,
        points_3d,
        estimated_memory_bytes,
    })
}

/// Solves a 3D camera trajectory and sparse 3D point cloud from an in-memory sequence of grayscale frames.
pub fn solve_camera_track_frames(
    frames: &[GrayFrame],
    start_frame: i64,
    config: &CameraSolveConfig,
    budget: &MemoryBudget,
    cancel: Option<&AtomicBool>,
    mut on_progress: impl FnMut(CameraSolveProgress),
) -> Result<CameraSolveResult, CameraSolveError> {
    if frames.len() < 2 {
        return Err(CameraSolveError::InvalidInput(
            "camera solve requires at least 2 frames".into(),
        ));
    }
    let width = frames[0].width;
    let height = frames[0].height;
    let needed = estimate_solve_memory_bytes(width, height, frames.len(), config.max_features);
    let ceiling = budget.ram_cache_bytes as u64;
    if needed > ceiling {
        return Err(CameraSolveError::MemoryBudgetExceeded {
            needed_bytes: needed,
            budget_bytes: ceiling,
        });
    }

    let tracklets = extract_tracklets_from_source(
        frames.len(),
        width,
        height,
        |idx| Ok(frames[idx].clone()),
        config,
        cancel,
        &mut on_progress,
    )?;

    solve_sfm_from_tracklets(
        &tracklets,
        frames.len(),
        width,
        height,
        start_frame,
        config,
        needed,
        cancel,
        &mut on_progress,
    )
}

/// Streams a video span `[start_frame, end_frame]` (inclusive) frame-by-frame with `SoftwareDecoder`
/// so only two grayscale pyramids stay resident in memory, then runs the full SfM + BA solver.
pub fn solve_camera_track_video(
    path: &Path,
    start_frame: i64,
    end_frame: i64,
    config: &CameraSolveConfig,
    budget: &MemoryBudget,
    cancel: Option<&AtomicBool>,
    mut on_progress: impl FnMut(CameraSolveProgress),
) -> Result<CameraSolveResult, CameraSolveError> {
    if end_frame <= start_frame {
        return Err(CameraSolveError::InvalidInput(
            "end_frame must be greater than start_frame".into(),
        ));
    }
    let mut decoder = SoftwareDecoder::open(path)
        .map_err(|e| CameraSolveError::InvalidInput(format!("open video: {e}")))?;
    let info = decoder.info().clone();
    let width = info.width;
    let height = info.height;
    let fps = info
        .frame_rate
        .map(editor_types::Rational::as_f64)
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(30.0);
    let frame_count = (end_frame - start_frame + 1) as usize;

    let needed = estimate_solve_memory_bytes(width, height, frame_count, config.max_features);
    let ceiling = budget.ram_cache_bytes as u64;
    if needed > ceiling {
        return Err(CameraSolveError::MemoryBudgetExceeded {
            needed_bytes: needed,
            budget_bytes: ceiling,
        });
    }

    let tracklets = extract_tracklets_from_source(
        frame_count,
        width,
        height,
        |idx| {
            let f = start_frame + idx as i64;
            let t_sec = (f.max(0) as f64) / fps;
            let mem = decoder
                .frame_at(t_sec)
                .map_err(|e| CameraSolveError::SolveFailed(format!("decode frame {f}: {e}")))?
                .ok_or_else(|| {
                    CameraSolveError::SolveFailed(format!("video ended before frame {f}"))
                })?;
            GrayFrame::from_memory_frame(&mem).map_err(CameraSolveError::SolveFailed)
        },
        config,
        cancel,
        &mut on_progress,
    )?;

    solve_sfm_from_tracklets(
        &tracklets,
        frame_count,
        width,
        height,
        start_frame,
        config,
        needed,
        cancel,
        &mut on_progress,
    )
}
