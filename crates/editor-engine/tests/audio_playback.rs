use editor_core::audio::AudioPlan;
use editor_core::project::Project;
use editor_engine::audio_mixer::{AudioMixer, BLOCK_FRAMES};
use editor_engine::audio_out::AudioOutput;
use editor_engine::schedule::Span;
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

fn write_stereo_wav_s16(path: &Path, sample_rate: u32, seconds: f32, amp: f32) {
    let total_frames = (sample_rate as f32 * seconds) as usize;
    let data_bytes = (total_frames * 2 * 2) as u32;
    let byte_rate = sample_rate * 4;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..total_frames {
        let t = i as f32 / sample_rate as f32;
        let v = (amp * (TAU * 440.0 * t).sin() * 32767.0).round() as i16;
        out.extend_from_slice(&v.to_le_bytes());
        out.extend_from_slice(&v.to_le_bytes());
    }
    fs::write(path, out).expect("write test wav");
}

#[test]
fn real_time_audio_mixer_and_headless_output_advance_clock_and_meters() {
    let wav_path = std::env::temp_dir().join(format!(
        "dcs_m9_engine_audio_{}_{}.wav",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    write_stereo_wav_s16(&wav_path, 48_000, 2.0, 0.5);

    let json = r#"{
        "schemaVersion": 15,
        "id": "p",
        "name": "p",
        "metadata": { "width": 320, "height": 180, "fps": 24 },
        "timeline": {
            "masterBusDb": 0.0,
            "tracks": [{ "id": "t0", "order": 0, "muted": false, "solo": false, "volume": 0 }],
            "items": [{
                "id": "a0", "trackId": "t0", "from": 0, "durationInFrames": 48,
                "type": "audio", "mediaId": "m0", "volume": 0
            }]
        }
    }"#;
    let project = Project::parse(json).expect("parse project");
    let plan: AudioPlan = project.audio().expect("audio plan");
    let mut files: HashMap<String, PathBuf> = HashMap::new();
    files.insert("m0".into(), wav_path.clone());

    // Direct block mixer check: active audio gives non-zero stereo meters & speaker monitor mute zeros output.
    let mut mixer = AudioMixer::new(Arc::new(plan.clone()), files.clone());
    let mut block = vec![0.0_f32; BLOCK_FRAMES * 2];
    let m1 = mixer.mix_block(1024, &mut block, 1.0, false);
    assert!(m1.peak_l > 0.35 && m1.rms_l > 0.2, "meter {m1:?}");
    let out_peak = block.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
    assert!(out_peak > 0.35);

    let m2 = mixer.mix_block(1024 + BLOCK_FRAMES as u64, &mut block, 0.5, true);
    assert!(m2.peak_l > 0.35, "pre-monitor meter still active");
    assert_eq!(block.iter().map(|s| s.abs()).fold(0.0_f32, f32::max), 0.0);

    // Real-time thread output check under headless timer clock (deterministic without host device).
    let out = AudioOutput::spawn_headless(Arc::new(plan), files);
    out.set_monitor(0.8, false);
    out.play_from_frame(0);
    thread::sleep(Duration::from_millis(120));
    let t = out.telemetry();
    assert!(t.playing, "should be playing");
    assert!(t.headless, "forced headless clock");
    assert!(t.sample_position > 0, "clock advanced: {t:?}");
    assert!(t.peak_l > 0.25 && t.rms_l > 0.15, "telemetry meters {t:?}");

    out.seek_frame(24);
    thread::sleep(Duration::from_millis(40));
    let t_seek = out.telemetry();
    assert!(t_seek.sample_position >= 48_000, "seeked to 1s: {t_seek:?}");

    out.pause();
    thread::sleep(Duration::from_millis(30));
    let t_pause = out.telemetry();
    assert!(!t_pause.playing);
    assert_eq!(t_pause.peak_l, 0.0);

    drop(out);
    let _ = fs::remove_file(&wav_path);
}

#[test]
fn play_span_pauses_at_end_loops_at_repeat_and_scales_rate() {
    let wav_path = std::env::temp_dir().join(format!(
        "dcs_span_audio_{}_{}.wav",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    write_stereo_wav_s16(&wav_path, 48_000, 2.0, 0.5);

    let json = r#"{
        "schemaVersion": 15,
        "id": "p",
        "name": "p",
        "metadata": { "width": 320, "height": 180, "fps": 24 },
        "timeline": {
            "masterBusDb": 0.0,
            "tracks": [{ "id": "t0", "order": 0, "muted": false, "solo": false, "volume": 0 }],
            "items": [{
                "id": "a0", "trackId": "t0", "from": 0, "durationInFrames": 48,
                "type": "audio", "mediaId": "m0", "volume": 0
            }]
        }
    }"#;
    let project = Project::parse(json).expect("parse project");
    let plan: AudioPlan = project.audio().expect("audio plan");
    let files = HashMap::from([("m0".into(), wav_path.clone())]);

    let out = AudioOutput::spawn_headless(Arc::new(plan), files);

    // 1. Out point without repeat: 6 frames @ 24fps = 0.25s = 12_000 samples, then pauses.
    out.play_span(&Span {
        from: 0,
        end: Some(6),
        rate: (1, 1),
        repeat: None,
    });
    thread::sleep(Duration::from_millis(360));
    let t_end = out.telemetry();
    assert!(!t_end.playing, "should pause at out point: {t_end:?}");
    assert_eq!(t_end.sample_position, 12_000);

    // 2. Loop span [2..6) @ 24fps (4_000..12_000 samples): keeps playing and wraps.
    out.play_span(&Span {
        from: 0,
        end: Some(6),
        rate: (1, 1),
        repeat: Some(2),
    });
    thread::sleep(Duration::from_millis(340));
    let t_loop = out.telemetry();
    assert!(t_loop.playing, "looping span should stay playing");
    assert!(
        (4_000..=12_000).contains(&t_loop.sample_position),
        "loop sample_position must wrap within [4000, 12000]: {t_loop:?}"
    );

    // 3. Single-frame loop [2..3) must ignore repeat and stop cleanly at frame 3 (6_000 samples).
    out.play_span(&Span {
        from: 2,
        end: Some(3),
        rate: (1, 1),
        repeat: Some(2),
    });
    thread::sleep(Duration::from_millis(120));
    let t_single = out.telemetry();
    assert!(
        !t_single.playing,
        "single-frame loop must stop: {t_single:?}"
    );
    assert_eq!(t_single.sample_position, 6_000);

    // 4. Non-1x rate (2/1): advances sample_position at ~2x (96k samples/s).
    out.play_span(&Span {
        from: 0,
        end: None,
        rate: (2, 1),
        repeat: None,
    });
    thread::sleep(Duration::from_millis(140));
    let t_fast = out.telemetry();
    assert!(t_fast.playing);
    assert!(
        t_fast.sample_position > 9_000,
        "2x rate should advance well past 1x (~6720) in 140ms: {t_fast:?}"
    );

    drop(out);
    let _ = fs::remove_file(&wav_path);
}
