#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

use editor_engine::multicam_sync::{TimecodeAngleInput, sync_audio_tracks, sync_by_timecode};
use editor_engine::render_graph::multicam::{
    MulticamAngleFrame, MulticamGridLayout, MulticamGridSpec, angle_at_normalized_point,
    render_multicam_grid_pooled,
};
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::working::WorkingFormat;
use std::time::Instant;

/// Deterministic xorshift64* PRNG for reproducible broadband audio + room noise synthesis.
struct LcgRng(u64);

impl LcgRng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next_f32(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        let bits = (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as u32;
        (bits as f32 / ((1_u32 << 24) as f32)) * 2.0 - 1.0
    }
}

/// Synthesizes a speech/clap-like broadband reference track (filtered impulses + modulated speech
/// formants + transient bursts) so cross-correlation resembles real multi-camera production audio.
fn synthesize_master_audio(len_samples: usize, sample_rate: u32, seed: u64) -> Vec<f32> {
    let mut rng = LcgRng::new(seed);
    let mut out = vec![0.0_f32; len_samples];
    let sr = sample_rate as f32;
    let mut lp = 0.0_f32;
    for (i, slot) in out.iter_mut().enumerate() {
        let t = (i as f32) / sr;
        // Speech-band envelope modulating low-passed noise + periodic slate claps.
        let syllable = (2.0 * std::f32::consts::PI * 2.3 * t).sin().max(0.0);
        let white = rng.next_f32();
        lp = 0.85 * lp + 0.15 * white;
        let formant = 0.25 * (2.0 * std::f32::consts::PI * 220.0 * t).sin()
            + 0.18 * (2.0 * std::f32::consts::PI * 510.0 * t).sin();
        let mut s = (0.65 * lp + 0.35 * formant) * (0.2 + 0.8 * syllable);

        // Occasional broadband slate/clap bursts every ~3.7 seconds.
        let clap_phase = (t % 3.7) * sr;
        if clap_phase < 120.0 {
            let decay = (-clap_phase / 30.0).exp();
            s += 0.9 * decay * rng.next_f32();
        }
        *slot = s;
    }
    out
}

/// Produces a shifted camera track where `shifted[t + offset_samples] ≈ gain * master[t] + noise`.
fn shift_with_noise_and_gain(
    master: &[f32],
    offset_samples: i64,
    gain: f32,
    noise_amp: f32,
    seed: u64,
) -> Vec<f32> {
    let mut rng = LcgRng::new(seed);
    let n = master.len();
    let mut out = vec![0.0_f32; n];
    for (dst_idx, slot) in out.iter_mut().enumerate() {
        let src_idx = (dst_idx as i64) - offset_samples;
        let clean = if src_idx >= 0 && (src_idx as usize) < n {
            master[src_idx as usize] * gain
        } else {
            0.0
        };
        *slot = clean + noise_amp * rng.next_f32();
    }
    out
}

fn readback_rgba8(gpu: &Gpu, texture: &wgpu::Texture) -> Vec<u8> {
    let w = texture.width();
    let h = texture.height();
    let unpadded_bpr = w * 4;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded_bpr = unpadded_bpr.div_ceil(align) * align;
    let buf_size = u64::from(padded_bpr) * u64::from(h);

    let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("multicam test readback"),
        size: buf_size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_bpr),
                rows_per_image: Some(h),
            },
        },
        texture.size(),
    );
    gpu.queue.submit([enc.finish()]);

    let slice = staging.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().expect("map recv").expect("map ok");

    let mapped = slice.get_mapped_range().expect("mapped range");
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for row in 0..h as usize {
        let start = row * padded_bpr as usize;
        rgba.extend_from_slice(&mapped[start..start + unpadded_bpr as usize]);
    }
    drop(mapped);
    staging.unmap();
    rgba
}

fn solid_rgba(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut buf = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..(w * h) {
        buf.extend_from_slice(&rgba);
    }
    buf
}

fn pixel_at(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * width + x) * 4) as usize;
    [rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]]
}

#[test]
fn audio_fft_sync_recovers_four_shifted_angles_within_one_frame_at_59_94fps() {
    let fps = 60_000.0 / 1001.0; // 59.94 fps
    let sample_rate = 16_000_u32;
    let duration_secs = 20;
    let master = synthesize_master_audio(duration_secs * sample_rate as usize, sample_rate, 42);

    let truth_frames = [0_i64, 47, -83, 211];
    let gains = [1.0_f32, 0.45, 1.85, 0.72];
    let noises = [0.02_f32, 0.14, 0.18, 0.12];

    let tracks: Vec<Vec<f32>> = truth_frames
        .iter()
        .enumerate()
        .map(|(i, &offset_f)| {
            let offset_samples = ((offset_f as f64 / fps) * f64::from(sample_rate)).round() as i64;
            shift_with_noise_and_gain(&master, offset_samples, gains[i], noises[i], 100 + i as u64)
        })
        .collect();

    let slices: Vec<&[f32]> = tracks.iter().map(Vec::as_slice).collect();
    let result = sync_audio_tracks(&slices, sample_rate, fps, 0).expect("sync audio");
    assert_eq!(result.offsets.len(), 4);

    for (i, &expected_f) in truth_frames.iter().enumerate() {
        let got = &result.offsets[i];
        let err = (got.offset_frames - expected_f).abs();
        assert!(
            err <= 1,
            "angle {i}: expected {expected_f} frames, got {} (error {err} frames, conf {:.3})",
            got.offset_frames,
            got.confidence
        );
        assert!(
            got.confidence > 0.5,
            "angle {i}: expected confident lock, got {:.3}",
            got.confidence
        );
    }
}

#[test]
fn audio_fft_sync_recovers_nine_angles_for_3x3_grid() {
    let fps = 60_000.0 / 1001.0;
    let sample_rate = 16_000_u32;
    let master = synthesize_master_audio(12 * sample_rate as usize, sample_rate, 777);

    let truth_frames = [0_i64, 15, -24, 62, -91, 118, -45, 79, -133];
    let tracks: Vec<Vec<f32>> = truth_frames
        .iter()
        .enumerate()
        .map(|(i, &offset_f)| {
            let offset_samples = ((offset_f as f64 / fps) * f64::from(sample_rate)).round() as i64;
            let gain = 0.5 + 0.15 * (i as f32);
            shift_with_noise_and_gain(&master, offset_samples, gain, 0.10, 500 + i as u64)
        })
        .collect();
    let slices: Vec<&[f32]> = tracks.iter().map(Vec::as_slice).collect();
    let result = sync_audio_tracks(&slices, sample_rate, fps, 0).expect("sync 9 angles");
    assert_eq!(result.offsets.len(), 9);
    for (i, &expected_f) in truth_frames.iter().enumerate() {
        let err = (result.offsets[i].offset_frames - expected_f).abs();
        assert!(
            err <= 1,
            "angle {i}: expected {expected_f}, got {}",
            result.offsets[i].offset_frames
        );
    }
}

#[test]
fn smpte_timecode_sync_is_exact_zero_frame_error_across_broadcast_rates() {
    // 23.976 fps NDF (nominal 24)
    let tc_23976 = [
        TimecodeAngleInput {
            timecode: "01:00:10:00".into(),
            fps: None,
        },
        TimecodeAngleInput {
            timecode: "01:00:08:01".into(), // 47 frames earlier -> offset +47
            fps: None,
        },
        TimecodeAngleInput {
            timecode: "01:00:13:11".into(), // 83 frames later -> offset -83
            fps: None,
        },
    ];
    let r24 = sync_by_timecode(&tc_23976, 24_000.0 / 1001.0, 0).expect("23.976 sync");
    assert_eq!(r24.offsets[0].offset_frames, 0);
    assert_eq!(r24.offsets[1].offset_frames, 47);
    assert_eq!(r24.offsets[2].offset_frames, -83);

    // 29.97 fps Drop-Frame across 1-minute boundary (drops 2 frames at 01:01:00;00..01)
    let tc_2997_df = [
        TimecodeAngleInput {
            timecode: "01:01:00;02".into(),
            fps: None,
        },
        TimecodeAngleInput {
            timecode: "01:00:59;29".into(), // exact 1 frame earlier in DF!
            fps: None,
        },
        TimecodeAngleInput {
            timecode: "01:01:01;02".into(), // 30 frames later
            fps: None,
        },
    ];
    let r29 = sync_by_timecode(&tc_2997_df, 30_000.0 / 1001.0, 0).expect("29.97 DF sync");
    assert_eq!(r29.offsets[0].offset_frames, 0);
    assert_eq!(r29.offsets[1].offset_frames, 1);
    assert_eq!(r29.offsets[2].offset_frames, -30);

    // 59.94 fps Drop-Frame across 1-minute boundary (drops 4 frames at 01:01:00;00..03)
    let tc_5994_df = [
        TimecodeAngleInput {
            timecode: "01:01:00;04".into(),
            fps: None,
        },
        TimecodeAngleInput {
            timecode: "01:00:59;59".into(), // exact 1 frame earlier in 59.94 DF!
            fps: None,
        },
        TimecodeAngleInput {
            timecode: "01:01:03;35".into(), // 211 frames later
            fps: None,
        },
    ];
    let r59 = sync_by_timecode(&tc_5994_df, 60_000.0 / 1001.0, 0).expect("59.94 DF sync");
    assert_eq!(r59.offsets[0].offset_frames, 0);
    assert_eq!(r59.offsets[1].offset_frames, 1);
    assert_eq!(r59.offsets[2].offset_frames, -211);
}

#[test]
fn gpu_multicam_grid_renders_2x2_and_3x3_distinct_angles_and_tally_border() {
    let gpu = Gpu::new(true).expect("GPU");
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);

    // --- 2x2 grid test ---
    let colors_2x2: [[u8; 4]; 4] = [
        [240, 40, 40, 255],  // Angle 0: Red (top-left)
        [40, 230, 60, 255],  // Angle 1: Green (top-right)
        [50, 90, 245, 255],  // Angle 2: Blue (bottom-left)
        [240, 220, 40, 255], // Angle 3: Yellow (bottom-right)
    ];
    let pics_2x2: Vec<Picture> = colors_2x2
        .iter()
        .map(|&c| Picture::upload(&gpu.device, &gpu.queue, &solid_rgba(64, 36, c), (64, 36)))
        .collect();
    let frames_2x2: Vec<MulticamAngleFrame<'_>> = pics_2x2
        .iter()
        .enumerate()
        .map(|(i, p)| MulticamAngleFrame {
            angle_index: i,
            picture: p,
            source_size: (64, 36),
        })
        .collect();

    let mut spec_2x2 = MulticamGridSpec::new(MulticamGridLayout::Grid2x2, (320, 180), 1);
    spec_2x2.gutter_px = 4.0;
    spec_2x2.border_px = 4.0;
    spec_2x2.active_border_color = [255, 0, 128];

    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let (target_2x2, cells_2x2) = render_multicam_grid_pooled(
        &gpu.device,
        &gpu.queue,
        &mut enc,
        &compositor,
        format,
        &spec_2x2,
        &frames_2x2,
    );
    gpu.queue.submit([enc.finish()]);
    let rgba_2x2 = readback_rgba8(&gpu, target_2x2.texture());

    assert_eq!(cells_2x2.len(), 4);
    for (i, cell) in cells_2x2.iter().enumerate() {
        let cx = (cell.content_rect[0] + cell.content_rect[2] * 0.5) as u32;
        let cy = (cell.content_rect[1] + cell.content_rect[3] * 0.5) as u32;
        let got = pixel_at(&rgba_2x2, 320, cx, cy);
        let exp = colors_2x2[i];
        for ch in 0..3 {
            assert!(
                got[ch].abs_diff(exp[ch]) <= 4,
                "2x2 cell {i} center ({cx},{cy}): expected {exp:?}, got {got:?}"
            );
        }
        let nx = (cx as f32) / 320.0;
        let ny = (cy as f32) / 180.0;
        assert_eq!(
            angle_at_normalized_point(MulticamGridLayout::Grid2x2, nx, ny),
            Some(i)
        );
    }
    // Verify active angle 1 outer border has the tally highlight color.
    let active_cell = &cells_2x2[1];
    let bx = (active_cell.outer_rect[0] + 1.5) as u32;
    let by = (active_cell.outer_rect[1] + 1.5) as u32;
    let border_px = pixel_at(&rgba_2x2, 320, bx, by);
    assert!(
        border_px[0] > 240 && border_px[1] < 15 && border_px[2] > 115,
        "expected active tally border [255,0,128], got {border_px:?}"
    );

    // --- 3x3 grid test ---
    let colors_3x3: [[u8; 4]; 9] = [
        [230, 30, 30, 255],
        [30, 230, 30, 255],
        [30, 30, 230, 255],
        [230, 230, 30, 255],
        [230, 30, 230, 255],
        [30, 230, 230, 255],
        [240, 140, 30, 255],
        [140, 60, 240, 255],
        [210, 210, 210, 255],
    ];
    let pics_3x3: Vec<Picture> = colors_3x3
        .iter()
        .map(|&c| Picture::upload(&gpu.device, &gpu.queue, &solid_rgba(48, 27, c), (48, 27)))
        .collect();
    let frames_3x3: Vec<MulticamAngleFrame<'_>> = pics_3x3
        .iter()
        .enumerate()
        .map(|(i, p)| MulticamAngleFrame {
            angle_index: i,
            picture: p,
            source_size: (48, 27),
        })
        .collect();

    let spec_3x3 = MulticamGridSpec::new(MulticamGridLayout::Grid3x3, (360, 204), 4);
    let mut enc2 = gpu.device.create_command_encoder(&Default::default());
    let (target_3x3, cells_3x3) = render_multicam_grid_pooled(
        &gpu.device,
        &gpu.queue,
        &mut enc2,
        &compositor,
        format,
        &spec_3x3,
        &frames_3x3,
    );
    gpu.queue.submit([enc2.finish()]);
    let rgba_3x3 = readback_rgba8(&gpu, target_3x3.texture());

    assert_eq!(cells_3x3.len(), 9);
    for (i, cell) in cells_3x3.iter().enumerate() {
        let cx = (cell.content_rect[0] + cell.content_rect[2] * 0.5) as u32;
        let cy = (cell.content_rect[1] + cell.content_rect[3] * 0.5) as u32;
        let got = pixel_at(&rgba_3x3, 360, cx, cy);
        let exp = colors_3x3[i];
        for ch in 0..3 {
            assert!(
                got[ch].abs_diff(exp[ch]) <= 4,
                "3x3 cell {i} center ({cx},{cy}): expected {exp:?}, got {got:?}"
            );
        }
        let nx = (cx as f32) / 360.0;
        let ny = (cy as f32) / 204.0;
        assert_eq!(
            angle_at_normalized_point(MulticamGridLayout::Grid3x3, nx, ny),
            Some(i)
        );
    }
}

#[test]
#[ignore = "needs --release and an uncontended machine"]
fn perf_four_five_minute_tracks_sync_under_five_seconds() {
    let fps = 60_000.0 / 1001.0; // 59.94 fps
    let sample_rate = 16_000_u32;
    let five_min_samples = 300 * sample_rate as usize; // 4,800,000 samples per track
    let master = synthesize_master_audio(five_min_samples, sample_rate, 2026);

    let truth_frames = [0_i64, 123, -245, 389];
    let tracks: Vec<Vec<f32>> = truth_frames
        .iter()
        .enumerate()
        .map(|(i, &offset_f)| {
            let offset_samples = ((offset_f as f64 / fps) * f64::from(sample_rate)).round() as i64;
            shift_with_noise_and_gain(
                &master,
                offset_samples,
                0.7 + 0.3 * i as f32,
                0.08,
                900 + i as u64,
            )
        })
        .collect();
    let slices: Vec<&[f32]> = tracks.iter().map(Vec::as_slice).collect();

    let started = Instant::now();
    let result = sync_audio_tracks(&slices, sample_rate, fps, 0).expect("4x5min sync");
    let elapsed_s = started.elapsed().as_secs_f64();

    println!(
        "multicam_sync_4x5min: elapsed_s={elapsed_s:.3} reported_ms={:.1} offsets={:?}",
        result.elapsed_ms,
        result
            .offsets
            .iter()
            .map(|o| (
                o.angle_index,
                o.offset_frames,
                format!("{:.3}", o.confidence)
            ))
            .collect::<Vec<_>>()
    );

    for (i, &expected_f) in truth_frames.iter().enumerate() {
        let err = (result.offsets[i].offset_frames - expected_f).abs();
        assert!(
            err <= 1,
            "4x5min angle {i}: expected {expected_f}, got {}",
            result.offsets[i].offset_frames
        );
    }
    assert!(
        elapsed_s < 5.0,
        "4x5min multicam sync took {elapsed_s:.3}s (target < 5.0 s)"
    );
}
