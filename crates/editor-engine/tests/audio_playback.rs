#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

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
use std::time::{Duration, Instant};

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
        "schemaVersion": "2.1",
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

    let mut mixer = AudioMixer::new(Arc::new(plan.clone()), files.clone());
    let mut block = vec![0.0_f32; BLOCK_FRAMES * 2];
    let m1 = mixer.mix_block(1024, &mut block, 1.0, false);
    assert!(m1.peak_l > 0.35 && m1.rms_l > 0.2, "meter {m1:?}");
    let out_peak = block.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
    assert!(out_peak > 0.35);

    let m2 = mixer.mix_block(1024 + BLOCK_FRAMES as u64, &mut block, 0.5, true);
    assert!(m2.peak_l > 0.35, "pre-monitor meter still active");
    assert_eq!(block.iter().map(|s| s.abs()).fold(0.0_f32, f32::max), 0.0);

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

/// Nothing waits on a headless worker's blocks, so it stays at the playback QoS class. Under the
/// time-constraint policy it ran past its declared computation (cold start, debug-build blocks) and went
/// behind every other real-time thread: beside eight of them it had mixed no block 120 ms after play.
#[test]
fn a_headless_worker_stays_off_the_time_constraint_policy() {
    let wav_path = std::env::temp_dir().join(format!(
        "dcs_headless_sched_{}_{}.wav",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    write_stereo_wav_s16(&wav_path, 48_000, 1.0, 0.5);
    let json = r#"{
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": { "width": 320, "height": 180, "fps": 24 },
        "timeline": {
            "masterBusDb": 0.0,
            "tracks": [{ "id": "t0", "order": 0, "muted": false, "solo": false, "volume": 0 }],
            "items": [{
                "id": "a0", "trackId": "t0", "from": 0, "durationInFrames": 24,
                "type": "audio", "mediaId": "m0", "volume": 0
            }]
        }
    }"#;
    let plan = Project::parse(json).expect("parse").audio().expect("plan");
    let files = HashMap::from([("m0".to_string(), wav_path.clone())]);

    let out = AudioOutput::spawn_headless(Arc::new(plan), files);
    out.play_from_frame(0);
    // The worker sets its scheduling before its first block: wait for one.
    let started = Instant::now();
    while out.telemetry().sample_position == 0 && started.elapsed() < Duration::from_secs(10) {
        thread::sleep(Duration::from_millis(5));
    }
    let t = out.telemetry();
    assert!(t.headless && t.sample_position > 0, "{t:?}");
    assert!(
        !out.clock().realtime(),
        "headless worker under the time-constraint policy"
    );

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
        "schemaVersion": "2.1",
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

fn write_cosine_wav_s16(path: &Path, sample_rate: u32, seconds: f32, freq_hz: f32, amp: f32) {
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
        let v = (amp * (TAU * freq_hz * t).cos() * 32767.0).round() as i16;
        out.extend_from_slice(&v.to_le_bytes());
        out.extend_from_slice(&v.to_le_bytes());
    }
    fs::write(path, out).expect("write cosine wav");
}

#[test]
fn stretched_and_pitch_shifted_playback_has_no_93hz_click_train() {
    let wav_path = std::env::temp_dir().join(format!(
        "dcs_play1_clicks_{}_{}.wav",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    write_cosine_wav_s16(&wav_path, 48_000, 2.0, 220.0, 0.6);

    for (label, speed, pitch) in [("half_speed", 0.5_f64, 0.0_f64), ("pitch_up", 1.0, 5.0)] {
        let json = format!(
            r#"{{
            "schemaVersion": "2.1",
            "id": "p",
            "name": "p",
            "metadata": {{ "width": 320, "height": 180, "fps": 24 }},
            "timeline": {{
                "masterBusDb": 0.0,
                "tracks": [{{ "id": "t0", "order": 0, "muted": false, "solo": false, "volume": 0 }}],
                "items": [{{
                    "id": "a0", "trackId": "t0", "from": 0, "durationInFrames": 48,
                    "type": "audio", "mediaId": "m0", "volume": 0,
                    "speed": {speed}, "audioPitchSemitones": {pitch}
                }}]
            }}
        }}"#
        );
        let project = Project::parse(&json).expect("parse project");
        let plan = project.audio().expect("audio plan");
        let files = HashMap::from([("m0".into(), wav_path.clone())]);
        let mut mixer = AudioMixer::new(Arc::new(plan), files);

        let num_blocks = 32usize;
        let mut stream = Vec::with_capacity(num_blocks * BLOCK_FRAMES);
        let mut block = vec![0.0_f32; BLOCK_FRAMES * 2];
        for b in 0..num_blocks {
            mixer.mix_block((b * BLOCK_FRAMES) as u64, &mut block, 1.0, false);
            for i in 0..BLOCK_FRAMES {
                stream.push(block[i * 2]);
            }
        }

        let mut max_boundary_jump = 0.0_f32;
        let mut zero_dropouts = 0usize;
        for b in 2..num_blocks {
            let idx = b * BLOCK_FRAMES;
            let prev = stream[idx - 1];
            let curr = stream[idx];
            let next = stream[idx + 1];
            let jump = (curr - prev).abs();
            max_boundary_jump = max_boundary_jump.max(jump);
            if curr.abs() < 1e-4 && prev.abs() > 0.05 && next.abs() > 0.05 {
                zero_dropouts += 1;
            }
        }
        assert_eq!(
            zero_dropouts, 0,
            "{label}: detected {zero_dropouts} zero-sample dropouts at 512-sample block boundaries"
        );
        assert!(
            max_boundary_jump < 0.12,
            "{label}: severe discontinuity at block boundary (max jump={max_boundary_jump:.4})"
        );
    }

    let _ = fs::remove_file(&wav_path);
}

#[test]
fn cut_centered_transition_crossfades_without_splice_dip() {
    let wav_path = std::env::temp_dir().join(format!(
        "dcs_play6_xfade_{}_{}.wav",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    write_cosine_wav_s16(&wav_path, 48_000, 4.0, 440.0, 0.5);

    let json = r#"{
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": { "width": 320, "height": 180, "fps": 30 },
        "timeline": {
            "masterBusDb": 0.0,
            "tracks": [{ "id": "t0", "order": 0, "muted": false, "solo": false, "volume": 0 }],
            "items": [
                {
                    "id": "v0", "trackId": "t0", "from": 0, "durationInFrames": 60,
                    "type": "video", "mediaId": "m0", "src": "a.mp4",
                    "sourceWidth": 320, "sourceHeight": 180, "sourceFps": 30,
                    "sourceStart": 0, "sourceDuration": 180, "speed": 1, "volume": 0
                },
                {
                    "id": "v1", "trackId": "t0", "from": 60, "durationInFrames": 60,
                    "type": "video", "mediaId": "m0", "src": "a.mp4",
                    "sourceWidth": 320, "sourceHeight": 180, "sourceFps": 30,
                    "sourceStart": 60, "sourceDuration": 180, "speed": 1, "volume": 0
                }
            ],
            "transitions": [{
                "id": "tr0", "type": "crossfade", "presentation": "dissolve",
                "timing": "linear", "leftClipId": "v0", "rightClipId": "v1",
                "trackId": "t0", "durationInFrames": 30
            }]
        }
    }"#;
    let project = Project::parse(json).expect("parse");
    let plan = project.audio().expect("audio");
    let files = HashMap::from([("m0".into(), wav_path.clone())]);
    let mut mixer = AudioMixer::new(Arc::new(plan), files);

    let mut steady_block = vec![0.0_f32; BLOCK_FRAMES * 2];
    mixer.mix_block(48_000, &mut steady_block, 1.0, false);
    mixer.mix_block(48_000 + BLOCK_FRAMES as u64, &mut steady_block, 1.0, false);
    let rms_of = |buf: &[f32]| -> f64 {
        let sum: f64 = buf
            .iter()
            .step_by(2)
            .map(|&s| (s as f64) * (s as f64))
            .sum();
        (sum / (buf.len() / 2) as f64).sqrt()
    };
    let steady_rms = rms_of(&steady_block);

    let mut pre = vec![0.0_f32; BLOCK_FRAMES * 2];
    let mut cut = vec![0.0_f32; BLOCK_FRAMES * 2];
    mixer.mix_block(95_232, &mut pre, 1.0, false);
    mixer.mix_block(95_744, &mut cut, 1.0, false);
    let cut_rms = rms_of(&cut);

    assert!(
        cut_rms >= steady_rms * 0.95,
        "cut-centered transition dipped at cut: steady_rms={steady_rms:.4}, cut_rms={cut_rms:.4}"
    );

    let _ = fs::remove_file(&wav_path);
}

#[test]
fn headless_output_publishes_strip_meters_and_loudness_and_follows_a_live_fader() {
    let wav_path = std::env::temp_dir().join(format!(
        "dcs_live_fader_{}_{}.wav",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    write_stereo_wav_s16(&wav_path, 48_000, 4.0, 0.5);
    let json = r#"{
        "schemaVersion": "2.1", "id": "p", "name": "p",
        "metadata": { "width": 320, "height": 180, "fps": 24 },
        "timeline": {
            "tracks": [{ "id": "t0", "order": 0, "outputBusId": "dx" }],
            "audioBuses": [{ "id": "dx", "name": "Dialogue" }],
            "items": [{ "id": "a0", "trackId": "t0", "from": 0, "durationInFrames": 96,
                        "type": "audio", "mediaId": "m0" }]
        }
    }"#;
    let plan = Project::parse(json).unwrap().audio().unwrap();
    let files = HashMap::from([("m0".into(), wav_path.clone())]);
    let out = AudioOutput::spawn_headless(Arc::new(plan), files);
    out.play_from_frame(0);
    thread::sleep(Duration::from_millis(700));
    let t = out.telemetry();
    let ids: Vec<&str> = t.strips.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["t0", "dx"]);
    assert!(t.strips[0].meter.peak_l > 0.4, "{t:?}");
    assert!(t.strips[1].meter.peak_l > 0.4, "the bus carries the track");
    // A 0.5 sine at 440 Hz on both channels: about -6.7 LUFS.
    assert!(
        (-8.0..-5.5).contains(&t.loudness.momentary),
        "momentary {}",
        t.loudness.momentary
    );
    assert_eq!(t.output_rate, 0, "headless has no device");

    out.set_live("t0", Some(-20.0), None);
    thread::sleep(Duration::from_millis(250));
    let moved = out.telemetry();
    assert!(
        moved.strips[0].meter.peak_l < 0.08,
        "the live fader at -20 dB: {:?}",
        moved.strips[0].meter
    );

    // Released without a committing plan: the strip goes back to its own 0 dB after the latch.
    out.release_live("t0");
    thread::sleep(Duration::from_millis(900));
    let back = out.telemetry();
    assert!(
        back.strips[0].meter.peak_l > 0.4,
        "{:?}",
        back.strips[0].meter
    );

    out.pause();
    thread::sleep(Duration::from_millis(40));
    let paused = out.telemetry();
    assert_eq!(paused.strips[0].meter.peak_l, 0.0);
    assert!(
        paused.loudness.integrated.is_finite(),
        "the integrated loudness stays"
    );
    assert_eq!(paused.underruns, 0);

    drop(out);
    let _ = fs::remove_file(&wav_path);
}

#[test]
fn audio_output_worker_never_opens_decoders_inline_across_play_seek_and_clip_edit() {
    let dir = std::env::temp_dir().join(format!(
        "dcs_worker_no_inline_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).expect("dir");
    let wav_a = dir.join("a.wav");
    let wav_b = dir.join("b.wav");
    write_stereo_wav_s16(&wav_a, 48_000, 2.0, 0.5);
    write_stereo_wav_s16(&wav_b, 48_000, 2.0, 0.25);

    let make_plan = |late_media: &str| {
        let json = format!(
            r#"{{
                "schemaVersion": "2.1", "id": "p", "name": "p",
                "metadata": {{ "width": 320, "height": 180, "fps": 24 }},
                "timeline": {{
                    "tracks": [{{ "id": "t0", "order": 0 }}],
                    "items": [
                        {{ "id": "c0", "trackId": "t0", "from": 0, "durationInFrames": 48,
                           "type": "audio", "mediaId": "ma" }},
                        {{ "id": "c1", "trackId": "t0", "from": 240, "durationInFrames": 48,
                           "type": "audio", "mediaId": "{late_media}" }}
                    ]
                }}
            }}"#
        );
        Arc::new(Project::parse(&json).unwrap().audio().unwrap())
    };
    let files = HashMap::from([("ma".to_string(), wav_a), ("mb".to_string(), wav_b)]);

    let out = AudioOutput::spawn_headless(make_plan("ma"), files.clone());
    out.play_from_frame(0);
    let deadline = Instant::now() + Duration::from_secs(5);
    while out.telemetry().peak_l < 0.3 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(out.telemetry().peak_l >= 0.3, "initial clip played");

    // Seek directly into the uncached clip at frame 240 (10 s): worker waits for opener and plays.
    out.seek_frame(240);
    let deadline = Instant::now() + Duration::from_secs(5);
    while (out.telemetry().frame < 240 || out.telemetry().peak_l < 0.3) && Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        out.telemetry().frame >= 240 && out.telemetry().peak_l >= 0.3,
        "seeked clip played: {:?}",
        out.telemetry()
    );

    // Edit the playing clip's media file mid-playback: opener opens mb, mix worker stays inline=0.
    out.update(make_plan("mb"), files);
    let deadline = Instant::now() + Duration::from_secs(5);
    while (out.telemetry().peak_l > 0.35 || out.telemetry().peak_l < 0.15)
        && Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(5));
    }
    let edited = out.telemetry();
    assert!(
        (0.15..=0.35).contains(&edited.peak_l),
        "edited clip plays new file level (~0.25): {edited:?}"
    );

    let timing = out.clock().mix_timing();
    assert_eq!(
        timing.inline_opens, 0,
        "real-time audio worker must never open decoders inline: {timing:?}"
    );
    assert!(
        timing.ahead_opens >= 3,
        "opener handled initial, seeked, and edited clips: {timing:?}"
    );

    drop(out);
    let _ = fs::remove_dir_all(&dir);
}
