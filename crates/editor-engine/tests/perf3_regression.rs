#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::audio::mixer::{MixStrip, StripKind};
use editor_core::audio::{AudioClip, AudioPlan, AudioTransition, Fade, MIX_RATE};
use editor_core::audio_dsp::{ChannelStripDsp, equal_power_gains};
use editor_core::time::Rate;
use editor_engine::audio_mixer::{AUDIO_MIX_RATE, AudioMixer, BLOCK_FRAMES};
use editor_engine::proxy::{ProxyOptions, generate_proxy};
use editor_engine::video::{PrefetchLayer, Videos};
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

// `editor_gpu::interop::live_leases()` is process-global; serialize GPU tests that assert `== 0`.
static GPU_LEASE_LOCK: Mutex<()> = Mutex::new(());

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn write_ramp_wav(path: &Path, total_frames: usize) {
    let data_bytes = (total_frames * 4) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&AUDIO_MIX_RATE.to_le_bytes());
    out.extend_from_slice(&(AUDIO_MIX_RATE * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..total_frames {
        let v = (((i as f64 / total_frames.max(1) as f64) * 2.0 - 1.0) * 28_000.0).round() as i16;
        out.extend_from_slice(&v.to_le_bytes());
        out.extend_from_slice(&(-v).to_le_bytes());
    }
    std::fs::write(path, out).expect("write ramp wav");
}

#[test]
fn proxy_cancel_cleans_temp_file_and_releases_all_gpu_leases() {
    let _gpu_guard = GPU_LEASE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let clip = fixture_path("scenes-320x180-30fps.mp4");
    let dir = std::env::temp_dir().join(format!("perf3-proxy-cancel-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let out = dir.join("cancelled-proxy.mp4");
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_cb = Arc::clone(&cancel);

    let res = generate_proxy(
        &clip,
        &out,
        &ProxyOptions {
            max_width: 320,
            max_height: 180,
            bit_rate: 1_000_000,
            gop_size: 15,
        },
        &cancel,
        move |p| {
            if p > 0.0 {
                cancel_cb.store(true, Ordering::Release);
            }
        },
    );
    // Short fixture may either cancel cleanly or finish before progress callback fires;
    // either way, zero stray temp files and zero live importer leases remain.
    if res.is_err() {
        assert!(!out.exists(), "cancelled proxy must not leave output file");
    }
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .expect("read dir")
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "proxy temp files leaked after cancel: {leftovers:?}"
    );
    assert_eq!(editor_gpu::interop::live_leases(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn proxy_normal_exit_releases_all_gpu_leases() {
    let _gpu_guard = GPU_LEASE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let clip = fixture_path("scenes-320x180-30fps.mp4");
    let dir = std::env::temp_dir().join(format!("perf3-proxy-normal-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let out = dir.join("normal-proxy.mp4");
    let cancel = AtomicBool::new(false);

    let summary = generate_proxy(
        &clip,
        &out,
        &ProxyOptions {
            max_width: 320,
            max_height: 180,
            bit_rate: 1_000_000,
            gop_size: 15,
        },
        &cancel,
        |_| {},
    )
    .expect("generate proxy");
    assert!(summary.frames > 0 && out.is_file());
    assert_eq!(
        editor_gpu::interop::live_leases(),
        0,
        "proxy normal exit must poll GPU and release all input leases before returning"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn prefetch_layers_backward_step_uses_compact_reverse_gop_cache_without_per_frame_reseeks() {
    let _gpu_guard = GPU_LEASE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let clip = fixture_path("scenes-320x180-30fps.mp4");
    let gpu = Gpu::new(false).expect("gpu");
    let importer = Importer::new(&gpu).expect("importer");

    // Export-like configuration: full RGBA frame_cache disabled, compact NV12/P010 reverse GOP enabled.
    let videos = Videos::new(
        &gpu.device,
        &gpu.queue,
        &importer,
        HashMap::from([("clip".into(), clip.clone())]),
    )
    .with_frame_cache_bytes(0)
    .with_reverse_gop_cache_bytes(16 * 1024 * 1024)
    .with_lookahead(false);

    for f in (0..30).rev() {
        let t = f as f64 / 30.0;
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let batch = [PrefetchLayer {
            layer_id: "v0".into(),
            cache_key: "clip".into(),
            path: clip.clone(),
            seconds: t,
        }];
        let _ = videos.prefetch_layers(&mut enc, &batch, &|| false);
        let vf = videos
            .frame(&mut enc, "v0", "clip", t)
            .expect("frame")
            .expect("some frame");
        assert_eq!(vf.size, (320, 180));
        gpu.queue.submit([enc.finish()]);
        videos.retire(&gpu.queue);
    }

    assert!(
        videos.seeks() <= 4,
        "backward prefetch over 30-frame clip must reuse reverse GOP cache (got {} seeks)",
        videos.seeks()
    );
    assert!(
        videos.cache_hits() >= 25,
        "expected >= 25 reverse GOP cache hits over 30 frames, got {}",
        videos.cache_hits()
    );
    drop(videos);
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    importer.flush();
    assert_eq!(editor_gpu::interop::live_leases(), 0);
}

#[test]
fn audio_mixer_preindexed_transitions_and_buffered_reverse_match_exact_samples() {
    let dir = std::env::temp_dir().join(format!("perf3-audio-reg-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let wav = dir.join("ramp.wav");
    // 2.0 seconds = 96,000 samples (> 3x the 24,576-sample reverse buffer chunk).
    let total_frames = 96_000usize;
    write_ramp_wav(&wav, total_frames);

    let no_fade = Fade {
        frames: 0,
        curve: 0.0,
        curve_x: 0.52,
    };
    let make_clip = |id: &str, from: i64, dur: i64, reversed: bool| AudioClip {
        id: id.into(),
        track_id: "a1".into(),
        media_id: "m0".into(),
        from,
        duration_in_frames: dur,
        source_start: 0,
        source_start_exact: 0.0,
        source_rate: Rate::new(30, 1),
        volume_db: 0.0,
        volume_keyframes: Vec::new(),
        fade_in: no_fade,
        fade_out: no_fade,
        muted: false,
        speed: 1.0,
        is_reversed: reversed,
        pitch_semitones: 0.0,
        eq: None,
        ducking: None,
        strip: 0,
        channel_map: None,
    };
    let strip = MixStrip {
        id: "a1".into(),
        kind: StripKind::Track,
        volume_db: 0.0,
        pan: 0.0,
        muted: false,
        output: None,
        sends: Vec::new(),
        volume_lane: Vec::new(),
        pan_lane: Vec::new(),
        dsp: ChannelStripDsp::default(),
        sidechain_source: None,
        plugins: Vec::new(),
    };

    // 1. Reversed 2s clip across multiple 24,576-sample refill boundaries must descend strictly monotonically.
    let rev_plan = AudioPlan {
        fps: 30.0,
        rate: Rate::new(30, 1),
        duration_in_frames: 60,
        master_db: 0.0,
        bus_audio_eq: None,
        clips: vec![make_clip("rev", 0, 60, true)],
        transitions: Vec::new(),
        strips: vec![strip.clone()],
    };
    let files = HashMap::from([("m0".into(), wav.clone())]);
    let mut mixer = AudioMixer::new(Arc::new(rev_plan), files.clone());
    mixer.set_start_ramp_enabled(false);
    let mut all_l = Vec::with_capacity(total_frames);
    let mut block = vec![0.0_f32; BLOCK_FRAMES * 2];
    let mut pos = 0u64;
    while (pos as usize) < total_frames {
        let take = (total_frames - pos as usize).min(BLOCK_FRAMES);
        mixer.mix_block(pos, &mut block[..take * 2], 1.0, false);
        for f in 0..take {
            all_l.push(block[f * 2]);
            assert!(
                (block[f * 2] + block[f * 2 + 1]).abs() < 1e-4,
                "reversed stereo L/R polarity broken at sample {}",
                pos as usize + f
            );
        }
        pos += take as u64;
    }
    assert!(all_l[0] > 0.8 && all_l[total_frames - 1] < -0.8);
    for w in all_l.windows(2) {
        assert!(
            w[1] <= w[0] + 1e-4,
            "reversed ramp jumped upward across reverse-buffer boundary: {} -> {}",
            w[0],
            w[1]
        );
    }

    // 2. Pre-indexed equal-power crossfade transition matches closed-form gain formula.
    let tr_plan = AudioPlan {
        fps: 30.0,
        rate: Rate::new(30, 1),
        duration_in_frames: 60,
        master_db: 0.0,
        bus_audio_eq: None,
        clips: vec![
            make_clip("c0", 0, 35, false),
            make_clip("c1", 25, 35, false),
        ],
        transitions: vec![AudioTransition {
            id: "tr0".into(),
            left_clip_id: "c0".into(),
            right_clip_id: "c1".into(),
            start_frame: 25.0,
            duration_frames: 10.0,
        }],
        strips: vec![strip],
    };
    let mut tr_mixer = AudioMixer::new(Arc::new(tr_plan), files);
    tr_mixer.set_start_ramp_enabled(false);
    // Sample midpoint of transition: frame 30 = sample 48,000.
    // c0 sample = 48,000 (val ≈ 0.0); c1 sample = 8,000 (val ≈ -0.71).
    let mid_sample = 48_000u64;
    let mut out = vec![0.0_f32; 4 * 2];
    tr_mixer.mix_block(mid_sample, &mut out, 1.0, false);
    let tr_start = (25.0 * (MIX_RATE as f64 / 30.0)).round() as i64;
    let tr_dur = 10.0 * (MIX_RATE as f64 / 30.0);
    let t = ((mid_sample as i64 - tr_start) as f64 / tr_dur).clamp(0.0, 1.0);
    let (out_g, in_g) = equal_power_gains(t);
    let sample_at =
        |i: usize| (((i as f64 / total_frames as f64) * 2.0 - 1.0) * 28_000.0).round() / 32768.0;
    let expected_l = sample_at(48_000) * out_g + sample_at(8_000) * in_g;
    assert!(
        (f64::from(out[0]) - expected_l).abs() < 1e-3,
        "transition midpoint mismatch: got {}, expected {expected_l}",
        out[0]
    );

    let _ = std::fs::remove_dir_all(&dir);
}
