#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_arguments,
    reason = "integration test oracle"
)]
//! Differential oracle unit tests & 1080p throughput benchmark for 2D Point,
//! 4-Corner Planar Homography, and Closed Mask Polygon tracking.

use std::time::Instant;

use editor_core::commands::Command;
use editor_core::session::Session;
use editor_core::track::{
    PlanarTrackConfig, PointTrackConfig, TrackDirection, homography_from_quads, project_point,
    warp_mask_vertices,
};
use editor_engine::tracker::{
    GrayFrame, track_mask_sequence, track_planar_sequence, track_point_sequence,
    track_two_points_sequence, warp_frame_homography,
};
use editor_types::layer::PathVertex;
use editor_types::property::PropertyId;

/// Generates a rich, smooth, non-periodic procedural textured image with multi-scale contrast.
fn make_textured_frame(width: u32, height: u32) -> GrayFrame {
    let w = width as usize;
    let h = height as usize;
    let mut data = vec![0.0f32; w * h];
    let inv_w = 1.0 / width as f64;
    let inv_h = 1.0 / height as f64;

    for y in 0..h {
        let yf = y as f64;
        let ny = yf * inv_h;
        let row = &mut data[y * w..(y + 1) * w];
        for (x, px) in row.iter_mut().enumerate() {
            let xf = x as f64;
            let nx = xf * inv_w;
            // Multi-frequency bandlimited waves + smooth cross-hatch + localized Gaussian spots
            let w1 = (xf * 0.055 + yf * 0.032).sin() * (xf * 0.027 - yf * 0.061).cos();
            let w2 = (xf * 0.13 - yf * 0.095).sin() * 0.55;
            let w3 = ((xf * 0.019 + 0.7).cos() * (yf * 0.023 - 0.3).sin()) * 0.6;
            let w4 = ((nx * 19.0).sin() * (ny * 15.0).cos()) * 0.45;
            let r1 = ((nx - 0.42).powi(2) + (ny - 0.46).powi(2)) * 28.0;
            let r2 = ((nx - 0.62).powi(2) + (ny - 0.54).powi(2)) * 34.0;
            let spot = (-r1).exp() * 0.7 - (-r2).exp() * 0.65;
            let val = 0.5 + 0.17 * w1 + 0.13 * w2 + 0.11 * w3 + 0.10 * w4 + 0.16 * spot;
            *px = val.clamp(0.02, 0.98) as f32;
        }
    }
    GrayFrame::from_luma_f32(width, height, data).expect("valid textured frame")
}

/// Builds a similarity homography around `center` with translation `(tx, ty)`, `scale`, and `rot_deg`.
fn similarity_homography(center: [f64; 2], tx: f64, ty: f64, scale: f64, rot_deg: f64) -> [f64; 9] {
    let rad = rot_deg.to_radians();
    let (s, c) = rad.sin_cos();
    let a = scale * c;
    let b = -scale * s;
    let d = scale * s;
    let e = scale * c;
    let [cx, cy] = center;
    let ox = cx + tx - (a * cx + b * cy);
    let oy = cy + ty - (d * cx + e * cy);
    [a, b, ox, d, e, oy, 0.0, 0.0, 1.0]
}

/// Builds a true 3D projective homography by projecting a tilted 3D rectangle onto the image plane.
fn perspective_homography(
    ref_quad: &[[f64; 2]; 4],
    tx: f64,
    ty: f64,
    scale: f64,
    yaw_deg: f64,
    pitch_deg: f64,
    roll_deg: f64,
    focal: f64,
) -> ([f64; 9], [[f64; 2]; 4]) {
    let cx = 0.25 * (ref_quad[0][0] + ref_quad[1][0] + ref_quad[2][0] + ref_quad[3][0]);
    let cy = 0.25 * (ref_quad[0][1] + ref_quad[1][1] + ref_quad[2][1] + ref_quad[3][1]);
    let (sy, cy_a) = yaw_deg.to_radians().sin_cos();
    let (sp, cp) = pitch_deg.to_radians().sin_cos();
    let (sr, cr) = roll_deg.to_radians().sin_cos();

    // R = Rz(roll) * Rx(pitch) * Ry(yaw)
    let r00 = cr * cy_a - sr * sp * sy;
    let r01 = -sr * cp;
    let r10 = sr * cy_a + cr * sp * sy;
    let r11 = cr * cp;
    let r20 = -cp * sy;
    let r21 = sp;

    let mut dst_quad = [[0.0; 2]; 4];
    for i in 0..4 {
        let lx = (ref_quad[i][0] - cx) * scale;
        let ly = (ref_quad[i][1] - cy) * scale;
        let x3 = r00 * lx + r01 * ly;
        let y3 = r10 * lx + r11 * ly;
        let z3 = focal + (r20 * lx + r21 * ly);
        let proj = focal / z3;
        dst_quad[i] = [cx + tx + x3 * proj, cy + ty + y3 * proj];
    }
    let h = homography_from_quads(ref_quad, &dst_quad).expect("non-degenerate perspective quad");
    (h, dst_quad)
}

#[test]
fn oracle_2d_point_translation_rotation_scale_and_stabilize() {
    let (w, h) = (512, 384);
    let base = make_textured_frame(w, h);
    let center = [w as f64 * 0.5, h as f64 * 0.5];
    let pt_a0 = [210.0, 175.0];
    let pt_b0 = [305.0, 195.0];

    let num_frames = 60usize;
    let mut frames = Vec::with_capacity(num_frames);
    let mut gt_a = Vec::with_capacity(num_frames);
    let mut gt_b = Vec::with_capacity(num_frames);
    let mut gt_scale = Vec::with_capacity(num_frames);
    let mut gt_rot = Vec::with_capacity(num_frames);

    for f in 0..num_frames {
        let t = f as f64 / (num_frames - 1) as f64;
        let tx = 28.0 * (t * std::f64::consts::TAU * 0.75).sin() + 18.0 * t;
        let ty = -20.0 * (t * std::f64::consts::PI).sin() + 10.0 * t;
        let scale = 1.0 + 0.18 * t;
        let rot = 20.0 * t;
        let hm = similarity_homography(center, tx, ty, scale, rot);
        frames.push(warp_frame_homography(&base, &hm).expect("warp frame"));
        gt_a.push(project_point(&hm, pt_a0).expect("project A"));
        gt_b.push(project_point(&hm, pt_b0).expect("project B"));
        gt_scale.push(scale);
        gt_rot.push(rot);
    }

    let cfg = PointTrackConfig::default();

    // 1. Single-point forward tracking (60 frames)
    let curve_fwd =
        track_point_sequence(&frames, 0, 0, pt_a0, TrackDirection::Forward, &cfg).expect("fwd");
    assert_eq!(curve_fwd.samples.len(), num_frames);
    let mut sq_err_sum = 0.0;
    let mut max_err = 0.0f64;
    for (s, gt) in curve_fwd.samples.iter().zip(gt_a.iter()) {
        let err = (s.position[0] - gt[0]).hypot(s.position[1] - gt[1]);
        sq_err_sum += err * err;
        max_err = max_err.max(err);
    }
    let rms_fwd = (sq_err_sum / num_frames as f64).sqrt();
    println!("[oracle 2D point fwd] 60 frames: RMS={rms_fwd:.4} px, max={max_err:.4} px");
    assert!(rms_fwd < 1.5, "2D point forward RMS {rms_fwd:.4} >= 1.5 px");

    // 2. Single-point backward tracking (59 -> 0)
    let curve_bwd = track_point_sequence(
        &frames,
        0,
        num_frames - 1,
        gt_a[num_frames - 1],
        TrackDirection::Backward,
        &cfg,
    )
    .expect("bwd");
    assert_eq!(curve_bwd.samples.len(), num_frames);
    let rms_bwd = (curve_bwd
        .samples
        .iter()
        .zip(gt_a.iter())
        .map(|(s, gt)| (s.position[0] - gt[0]).powi(2) + (s.position[1] - gt[1]).powi(2))
        .sum::<f64>()
        / num_frames as f64)
        .sqrt();
    println!("[oracle 2D point bwd] 60 frames: RMS={rms_bwd:.4} px");
    assert!(
        rms_bwd < 1.5,
        "2D point backward RMS {rms_bwd:.4} >= 1.5 px"
    );

    // 3. Two-point position + scale + rotation + 2D stabilize inversion
    let two = track_two_points_sequence(&frames, 0, 0, pt_a0, pt_b0, TrackDirection::Forward, &cfg)
        .expect("two-point");
    assert_eq!(two.samples.len(), num_frames);
    let mut max_scale_err = 0.0f64;
    let mut max_rot_err = 0.0f64;
    for (i, s) in two.samples.iter().enumerate() {
        max_scale_err = max_scale_err.max((s.scale - gt_scale[i]).abs());
        max_rot_err = max_rot_err.max((s.rotation_deg - gt_rot[i]).abs());
    }
    println!("[oracle 2-point] max_scale_err={max_scale_err:.4}, max_rot_err={max_rot_err:.4} deg");
    assert!(
        max_scale_err < 0.03,
        "scale error too high: {max_scale_err}"
    );
    assert!(max_rot_err < 1.0, "rotation error too high: {max_rot_err}");

    let stab = two.stabilize_samples();
    assert_eq!(stab.len(), num_frames);
    let last_stab = stab.last().expect("last stabilize sample");
    assert!((last_stab.scale * gt_scale[num_frames - 1] - 1.0).abs() < 0.03);
    assert!((last_stab.rotation_deg + gt_rot[num_frames - 1]).abs() < 1.0);

    // 4. Occlusion detection when patch is blacked out on frames 20..24
    let mut occluded_frames = frames.clone();
    for f in 20..24 {
        let [gx, gy] = gt_a[f];
        let frame = &mut occluded_frames[f];
        for oy in -22..=22 {
            for ox in -22..=22 {
                let x = (gx as i32 + ox).clamp(0, w as i32 - 1) as usize;
                let y = (gy as i32 + oy).clamp(0, h as i32 - 1) as usize;
                frame.data[y * w as usize + x] = 0.0;
            }
        }
    }
    let occ_curve =
        track_point_sequence(&occluded_frames, 0, 0, pt_a0, TrackDirection::Forward, &cfg)
            .expect("occluded track");
    assert!(
        occ_curve.samples[20..24].iter().any(|s| s.occluded),
        "expected occlusion flag to trigger when tracked patch is fully blacked out"
    );
}

#[test]
fn oracle_4_corner_planar_perspective_homography() {
    let (w, h) = (640, 480);
    let base = make_textured_frame(w, h);
    let ref_quad = [
        [190.0, 130.0],
        [450.0, 130.0],
        [450.0, 350.0],
        [190.0, 350.0],
    ];

    let num_frames = 60usize;
    let mut frames = Vec::with_capacity(num_frames);
    let mut gt_quads = Vec::with_capacity(num_frames);

    for f in 0..num_frames {
        let t = f as f64 / (num_frames - 1) as f64;
        let tx = 36.0 * (t * std::f64::consts::PI).sin() + 14.0 * t;
        let ty = -22.0 * (t * std::f64::consts::TAU * 0.5).sin() + 8.0 * t;
        let scale = 1.0 + 0.14 * (t * std::f64::consts::PI).sin();
        let yaw = 22.0 * t;
        let pitch = -16.0 * (t * std::f64::consts::PI).sin();
        let roll = 12.0 * t;
        let (hm, q) = perspective_homography(&ref_quad, tx, ty, scale, yaw, pitch, roll, 650.0);
        frames.push(warp_frame_homography(&base, &hm).expect("warp perspective frame"));
        gt_quads.push(q);
    }

    let cfg = PlanarTrackConfig::default();
    let curve = track_planar_sequence(&frames, 0, 0, ref_quad, TrackDirection::Forward, &cfg)
        .expect("planar");
    assert_eq!(curve.samples.len(), num_frames);

    let mut sq_err_sum = 0.0;
    let mut max_corner_err = 0.0f64;
    let mut count = 0usize;
    for (s, gt_q) in curve.samples.iter().zip(gt_quads.iter()) {
        for c in 0..4 {
            let err = (s.quad[c][0] - gt_q[c][0]).hypot(s.quad[c][1] - gt_q[c][1]);
            sq_err_sum += err * err;
            max_corner_err = max_corner_err.max(err);
            count += 1;
        }
    }
    let rms = (sq_err_sum / count as f64).sqrt();
    println!(
        "[oracle 4-corner planar] 60 frames perspective: corner RMS={rms:.4} px, max={max_corner_err:.4} px"
    );
    assert!(
        rms < 1.5,
        "4-corner planar perspective RMS {rms:.4} px >= 1.5 px"
    );

    // Bidirectional tracking starting from middle frame 30
    let bidir = track_planar_sequence(
        &frames,
        0,
        30,
        gt_quads[30],
        TrackDirection::Bidirectional,
        &cfg,
    )
    .expect("planar bidir");
    assert_eq!(bidir.samples.len(), num_frames);
    let bidir_rms = (bidir
        .samples
        .iter()
        .zip(gt_quads.iter())
        .flat_map(|(s, gt_q)| {
            (0..4).map(move |c| {
                (s.quad[c][0] - gt_q[c][0]).powi(2) + (s.quad[c][1] - gt_q[c][1]).powi(2)
            })
        })
        .sum::<f64>()
        / (num_frames * 4) as f64)
        .sqrt();
    println!("[oracle 4-corner planar bidir] 60 frames: corner RMS={bidir_rms:.4} px");
    assert!(
        bidir_rms < 1.5,
        "4-corner planar bidirectional RMS {bidir_rms:.4} px >= 1.5 px"
    );
}

#[test]
fn oracle_mask_polygon_planar_tracking_and_session_bake() {
    let (w, h) = (640, 480);
    let base = make_textured_frame(w, h);
    let ref_quad = [
        [180.0, 120.0],
        [460.0, 120.0],
        [460.0, 360.0],
        [180.0, 360.0],
    ];

    // Closed 6-vertex curved Bézier mask polygon inside the textured plane (normalized [0..1])
    let base_vertices = vec![
        PathVertex {
            position: [0.34, 0.30],
            in_handle: [-0.03, 0.01],
            out_handle: [0.03, -0.01],
        },
        PathVertex {
            position: [0.52, 0.27],
            in_handle: [-0.02, 0.0],
            out_handle: [0.02, 0.0],
        },
        PathVertex {
            position: [0.68, 0.36],
            in_handle: [-0.01, -0.03],
            out_handle: [0.01, 0.03],
        },
        PathVertex {
            position: [0.65, 0.66],
            in_handle: [0.02, -0.02],
            out_handle: [-0.02, 0.02],
        },
        PathVertex {
            position: [0.46, 0.71],
            in_handle: [0.03, 0.0],
            out_handle: [-0.03, 0.0],
        },
        PathVertex {
            position: [0.31, 0.56],
            in_handle: [0.0, 0.03],
            out_handle: [0.0, -0.03],
        },
    ];

    let num_frames = 60usize;
    let mut frames = Vec::with_capacity(num_frames);
    let mut gt_verts = Vec::with_capacity(num_frames);
    for f in 0..num_frames {
        let t = f as f64 / (num_frames - 1) as f64;
        let tx = 26.0 * (t * std::f64::consts::PI).sin() + 12.0 * t;
        let ty = 18.0 * t - 14.0 * (t * std::f64::consts::PI).sin();
        let scale = 1.0 + 0.12 * t;
        let yaw = 18.0 * t;
        let pitch = 12.0 * (t * std::f64::consts::PI).sin();
        let roll = -10.0 * t;
        let (hm, _) = perspective_homography(&ref_quad, tx, ty, scale, yaw, pitch, roll, 650.0);
        frames.push(warp_frame_homography(&base, &hm).expect("warp mask frame"));
        gt_verts.push(warp_mask_vertices(&hm, &base_vertices, w as f64, h as f64));
    }

    let cfg = PlanarTrackConfig::default();
    let mask_curve =
        track_mask_sequence(&frames, 0, 0, &base_vertices, TrackDirection::Forward, &cfg)
            .expect("mask track");
    assert_eq!(mask_curve.samples.len(), num_frames);

    let mut sq_err_sum = 0.0;
    let mut max_err = 0.0f64;
    let mut count = 0usize;
    for (sample, gt) in mask_curve.samples.iter().zip(gt_verts.iter()) {
        assert_eq!(sample.vertices.len(), gt.len());
        for (v, g) in sample.vertices.iter().zip(gt.iter()) {
            let dx = (v.position[0] - g.position[0]) * w as f64;
            let dy = (v.position[1] - g.position[1]) * h as f64;
            let err = dx.hypot(dy);
            sq_err_sum += err * err;
            max_err = max_err.max(err);
            count += 1;
        }
    }
    let rms = (sq_err_sum / count as f64).sqrt();
    println!("[oracle mask polygon] 60 frames: vertex RMS={rms:.4} px, max={max_err:.4} px");
    assert!(rms < 1.5, "mask polygon vertex RMS {rms:.4} px >= 1.5 px");

    // Bake tracked mask curve into a real Session and verify atomic undo/redo
    let project_json = r##"{
        "schemaVersion": "2.1",
        "metadata": {"width": 640, "height": 480, "fps": 30, "backgroundColor": "#000000"},
        "media": {},
        "timeline": {
            "tracks": [{"id": "t1", "name": "V1", "kind": "video", "height": 80, "order": 0, "visible": true, "solo": false, "muted": false, "volume": 0, "items": []}],
            "items": [
                {"id": "mask1", "type": "shape", "isMask": true, "trackId": "t1", "from": 0, "durationInFrames": 60,
                 "transform": {"x": 0, "y": 0, "width": 640, "height": 480},
                 "shapeType": "rectangle"}
            ],
            "keyframes": [],
            "transitions": []
        }
    }"##;
    let mut session = Session::from_json(project_json, 1).expect("session");
    let before = session.project().clone();
    session
        .apply(
            Command::ApplyMaskTrack {
                composition_id: None,
                item_id: "mask1".into(),
                curve: mask_curve,
                timeline_frames: true,
            },
            Some(1),
        )
        .expect("apply mask track");
    let lane = session
        .project()
        .timeline
        .keyframes("mask1")
        .expect("mask1 keyframes")
        .lane(&PropertyId::MaskPath);
    assert_eq!(lane.len(), num_frames);

    let after = session.project().clone();
    session.undo(None).expect("undo");
    assert_eq!(session.project(), &before);
    session.redo(None).expect("redo");
    assert_eq!(session.project(), &after);
}

#[test]
fn perf_1080p_planar_tracking_throughput() {
    let (w, h) = (1920, 1080);
    let base = make_textured_frame(w, h);
    let ref_quad = [
        [560.0, 280.0],
        [1360.0, 280.0],
        [1360.0, 800.0],
        [560.0, 800.0],
    ];

    let num_frames = 30usize;
    let mut frames = Vec::with_capacity(num_frames);
    let mut gt_quads = Vec::with_capacity(num_frames);
    for f in 0..num_frames {
        let t = f as f64 / (num_frames - 1) as f64;
        let tx = 48.0 * t;
        let ty = -24.0 * (t * std::f64::consts::PI).sin();
        let scale = 1.0 + 0.08 * t;
        let yaw = 14.0 * t;
        let pitch = -10.0 * t;
        let roll = 6.0 * t;
        let (hm, q) = perspective_homography(&ref_quad, tx, ty, scale, yaw, pitch, roll, 1600.0);
        frames.push(warp_frame_homography(&base, &hm).expect("warp 1080p frame"));
        gt_quads.push(q);
    }

    let cfg = PlanarTrackConfig::default();
    let t0 = Instant::now();
    let curve = track_planar_sequence(&frames, 0, 0, ref_quad, TrackDirection::Forward, &cfg)
        .expect("1080p");
    let elapsed = t0.elapsed();
    let fps = num_frames as f64 / elapsed.as_secs_f64();

    let rms = (curve
        .samples
        .iter()
        .zip(gt_quads.iter())
        .flat_map(|(s, gt_q)| {
            (0..4).map(move |c| {
                (s.quad[c][0] - gt_q[c][0]).powi(2) + (s.quad[c][1] - gt_q[c][1]).powi(2)
            })
        })
        .sum::<f64>()
        / (num_frames * 4) as f64)
        .sqrt();
    println!(
        "[perf 1080p planar] {num_frames} frames in {:.2} ms ({fps:.1} fps), corner RMS={rms:.4} px",
        elapsed.as_secs_f64() * 1000.0
    );
    assert!(rms < 1.5, "1080p planar RMS {rms:.4} px >= 1.5 px");

    #[cfg(not(debug_assertions))]
    assert!(
        fps >= 20.0,
        "1080p planar tracking throughput {fps:.1} fps is below the 20 fps target"
    );
}
