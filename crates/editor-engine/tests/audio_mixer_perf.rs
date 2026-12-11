#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The mixer's real-time budget on a 16-track project with 4 submix buses: the project plays for a minute
//! through the default output device, the audio worker timing every 512-frame `mix_block` it runs, and
//! the device callback counting ring underruns. Without a device the output runs headless (same worker,
//! paced by a timer): the mix times stand, the underrun check does not.
//!
//! Ignored by default (it needs an optimized build and, for the second half, an output device):
//!
//! ```sh
//! EDITOR_FFMPEG_LIBDIR=$PWD/../vendor/ffmpeg/macos-arm64/lib EDITOR_PERF_OUT=perf.json \
//!   cargo test --release -p editor-engine --test audio_mixer_perf -- --ignored --nocapture
//! ```
//!
//! Every file is generated here, deterministically: an 8-channel 48 kHz recording, a 4-channel 44.1 kHz
//! recording (so four tracks resample), and two stereo beds, all tones and seeded noise.
//!
//! The project: tracks 0-7 take one channel each of the 8-channel file, tracks 8-11 one channel each of
//! the 4-channel file, tracks 12-15 the stereo beds (one at 0.75x and one at 1.25x speed through the
//! time-stretcher, one ducked under track 0, one with EQ). Every track has a volume automation lane and
//! half have a pan lane; dialogue and ambience tracks send to a stems bus (pre-fader) and an effects bus
//! (post-fader); the four buses are `dx` and `amb` into `stems`, then `stems` and `fx` to the master.
//! Each track holds three 20-second clips with different source offsets, so sixteen clips start together
//! at 20 s and 40 s; their decoders open ahead on the opener thread, and any the worker had to open
//! itself are counted.

use editor_core::project::Project;
use editor_engine::audio_mixer::BLOCK_FRAMES;
use editor_engine::audio_out::AudioOutput;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SECONDS: f64 = 60.0;
const FPS: f64 = 30.0;
/// The limit for the 99th percentile of the per-block mix time: 3.5 ms of a 512-frame block's
/// 10.7 ms at 48 kHz.
const P99_LIMIT_MS: f64 = 3.5;

/// A 16-bit WAV whose channel `k` at frame `i` is `sample(k, i)` (clamped to [-1, 1]).
fn write_wav(
    path: &Path,
    rate: u32,
    channels: u16,
    seconds: f64,
    sample: impl Fn(u16, usize) -> f64,
) {
    let frames = (f64::from(rate) * seconds) as usize;
    let data_bytes = (frames * channels as usize * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
    out.extend_from_slice(&(channels * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..frames {
        for k in 0..channels {
            let v = (sample(k, i).clamp(-1.0, 1.0) * 32767.0).round() as i16;
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    fs::write(path, out).unwrap();
}

/// Seeded white noise in [-1, 1] (a 64-bit LCG, so every run writes the same file).
fn noise(seed: u64, i: usize) -> f64 {
    let x = seed
        .wrapping_add(i as u64)
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    ((x >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0
}

fn tone(freq: f64, rate: u32, i: usize) -> f64 {
    (2.0 * std::f64::consts::PI * freq * i as f64 / f64::from(rate)).sin()
}

struct Media {
    dir: PathBuf,
    files: HashMap<String, PathBuf>,
}

impl Drop for Media {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn media() -> Media {
    let dir = std::env::temp_dir().join(format!("audio_mixer_perf_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mut files = HashMap::new();
    let long = SECONDS + 5.0;
    let eight = dir.join("eight.wav");
    write_wav(&eight, 48_000, 8, long, |k, i| {
        0.2 * tone(180.0 + 70.0 * f64::from(k), 48_000, i) + 0.02 * noise(u64::from(k), i)
    });
    files.insert("eight".to_string(), eight);
    let four = dir.join("four.wav");
    write_wav(&four, 44_100, 4, long, |k, i| {
        0.1 * noise(100 + u64::from(k), i) + 0.1 * tone(90.0 * f64::from(k + 1), 44_100, i)
    });
    files.insert("four".to_string(), four);
    let music = dir.join("music.wav");
    write_wav(&music, 48_000, 2, long, |k, i| {
        let root = if k == 0 { 220.0 } else { 277.18 };
        0.15 * (tone(root, 48_000, i) + tone(root * 1.5, 48_000, i))
    });
    files.insert("music".to_string(), music);
    let bed = dir.join("bed.wav");
    write_wav(&bed, 44_100, 2, long, |k, i| {
        0.2 * noise(200 + u64::from(k), i)
    });
    files.insert("bed".to_string(), bed);
    Media { dir, files }
}

/// A smooth lane of `points` keyframes over the minute, swinging between `lo` and `hi`.
fn lane(points: usize, lo: f64, hi: f64, phase: f64) -> String {
    let total = SECONDS * FPS;
    let keys: Vec<String> = (0..points)
        .map(|p| {
            let frame = total * p as f64 / (points - 1) as f64;
            let v = lo + (hi - lo) * 0.5 * (1.0 + (phase + p as f64 * 0.9).sin());
            format!(r#"{{"frame": {frame:.3}, "value": {v:.4}, "easing": "linear"}}"#)
        })
        .collect();
    format!("[{}]", keys.join(","))
}

fn project() -> Project {
    let mut tracks = Vec::new();
    let mut items = Vec::new();
    for t in 0..16_usize {
        let (output, sends) = match t {
            0..=7 => (
                r#""outputBusId": "dx""#,
                r#""sends": [{"busId": "stems", "levelDb": -12, "preFader": true}, {"busId": "fx", "levelDb": -18}]"#,
            ),
            8..=11 => (
                r#""outputBusId": "amb""#,
                r#""sends": [{"busId": "fx", "levelDb": -10}]"#,
            ),
            _ => (r#""outputBusId": "stems""#, r#""sends": []"#),
        };
        let pan = if t % 2 == 0 {
            format!(r#", "pan": {}"#, lane(12, -0.8, 0.8, t as f64))
        } else {
            String::new()
        };
        tracks.push(format!(
            r#"{{"id": "t{t}", "order": {t}, "volume": -6, {output}, {sends},
                "automation": {{"volume": {}{pan}}}}}"#,
            lane(24, -18.0, 0.0, t as f64 * 0.37)
        ));
        let (media, map, extra) = match t {
            0..=7 => ("eight", format!(r#", "audioChannelMap": [{t}]"#), ""),
            8..=11 => ("four", format!(r#", "audioChannelMap": [{}]"#, t - 8), ""),
            12 => ("music", String::new(), r#", "speed": 0.75"#),
            13 => (
                "music",
                String::new(),
                r#", "speed": 1.25, "audioDucking": {"enabled": true, "triggerTrackIds": ["t0"]}"#,
            ),
            14 => (
                "bed",
                String::new(),
                r#", "audioEqLowCutEnabled": true, "audioEqLowCutFrequencyHz": 120"#,
            ),
            _ => ("music", r#", "audioChannelMap": [1, 0]"#.to_string(), ""),
        };
        let clip_frames = (20.0 * FPS) as i64;
        for c in 0..3_i64 {
            let source_start = (t as i64 * 7 + c * 31) % 90;
            items.push(format!(
                r#"{{"id": "c{t}_{c}", "trackId": "t{t}", "from": {}, "durationInFrames": {clip_frames},
                    "type": "audio", "mediaId": "{media}", "sourceStart": {source_start}{map}{extra}}}"#,
                c * clip_frames
            ));
        }
    }
    let buses = r#"[{"id": "dx", "outputBusId": "stems"}, {"id": "amb", "outputBusId": "stems", "pan": 0.2},
                    {"id": "stems", "volume": -3}, {"id": "fx", "volume": -9}]"#;
    let p = Project::parse(&format!(
        r#"{{"schemaVersion": "2.1", "id": "perf", "name": "perf",
            "metadata": {{ "width": 320, "height": 180, "fps": {FPS} }},
            "timeline": {{ "tracks": [{}], "items": [{}], "audioBuses": {buses} }} }}"#,
        tracks.join(","),
        items.join(",")
    ))
    .unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    p
}

#[test]
#[ignore = "perf: run in release with --ignored; underruns need an output device"]
fn sixteen_tracks_and_four_buses_mix_within_budget_and_play_without_underruns() {
    let m = media();
    let p = project();
    let plan = Arc::new(p.audio().unwrap());
    assert_eq!(plan.strips.len(), 20, "16 tracks and 4 buses");

    // The minute through the default output device, mixed by the real worker (monitor muted: the mix,
    // the ring and the callback run as when audible, the device plays zeros). The worker times every
    // `mix_block` it runs.
    let out = AudioOutput::spawn(Arc::clone(&plan), m.files.clone());
    out.set_monitor(1.0, true);
    std::thread::sleep(Duration::from_millis(500));
    out.play_from_frame(0);
    let started = Instant::now();
    let mut headless_seen = false;
    let mut max_frame = 0_usize;
    let mut first = out.telemetry();
    while started.elapsed() < Duration::from_secs_f64(SECONDS) {
        std::thread::sleep(Duration::from_millis(100));
        let t = out.telemetry();
        headless_seen |= t.headless;
        max_frame = max_frame.max(t.frame);
        if first.output_rate == 0 {
            first = t;
        }
    }
    let end = out.telemetry();
    let timing = out.clock().mix_timing();
    out.pause();
    drop(out);

    let block_budget_ms = BLOCK_FRAMES as f64 / 48.0;
    let json = format!(
        r#"{{
  "test": "editor-engine tests/audio_mixer_perf.rs",
  "build": "release (cargo test --release)",
  "project": {{ "tracks": 16, "submixBuses": 4, "strips": {}, "clips": 48, "seconds": {SECONDS},
    "content": "deterministic generated WAVs: 8-ch 48 kHz, 4-ch 44.1 kHz (resampled), two stereo beds",
    "active": "volume lanes on 16 tracks, pan lanes on 8, pre- and post-fader sends on 12, two time-stretched clips (0.75x, 1.25x), ducking, EQ, channel maps, 16 clips starting together every 20 s" }},
  "mix": {{ "measuredIn": "the audio worker during the device run (AudioClock::mix_timing, 50 us histogram)",
    "blockFrames": {BLOCK_FRAMES}, "blocks": {}, "blockBudgetMs": {block_budget_ms:.3},
    "p50Ms": {:.3}, "p95Ms": {:.3}, "p99Ms": {:.3}, "maxMs": {:.3}, "p99LimitMs": {P99_LIMIT_MS},
    "decodersOpenedOnMixThread": {}, "decodersOpenedAhead": {}, "note": "maxMs is the first block, which opens the 16 decoders under the play head before any audio plays" }},
  "mixCpu": {{ "measuredIn": "the worker thread's own CPU time over the same blocks (CLOCK_THREAD_CPUTIME_ID; 0 blocks where the platform has none)",
    "blocks": {}, "p50Ms": {:.3}, "p95Ms": {:.3}, "p99Ms": {:.3}, "maxMs": {:.3} }},
  "device": {{ "headless": {}, "outputRate": {}, "outputChannels": {}, "playedSeconds": {SECONDS},
    "lastFrame": {max_frame}, "underruns": {}, "monitorMuted": true, "integratedLufs": {:.3} }}
}}"#,
        plan.strips.len(),
        timing.blocks,
        timing.p50_ms,
        timing.p95_ms,
        timing.p99_ms,
        timing.max_ms,
        timing.inline_opens,
        timing.ahead_opens,
        timing.cpu_blocks,
        timing.cpu_p50_ms,
        timing.cpu_p95_ms,
        timing.cpu_p99_ms,
        timing.cpu_max_ms,
        headless_seen || end.headless,
        first.output_rate,
        first.output_channels,
        end.underruns,
        end.loudness.integrated,
    );
    println!("{json}");
    if let Ok(path) = std::env::var("EDITOR_PERF_OUT") {
        fs::write(path, &json).unwrap();
    }

    assert!(
        timing.blocks as f64 > (SECONDS - 3.0) * 48_000.0 / BLOCK_FRAMES as f64,
        "the worker mixed {} blocks only",
        timing.blocks
    );
    assert_eq!(
        timing.inline_opens, 0,
        "with the opener active, no clip opens inline on the mix worker"
    );
    assert_eq!(
        timing.ahead_opens, 48,
        "the opener is asked once for each of the 48 clips (0 s, 20 s, and 40 s)"
    );
    assert!(
        timing.p99_ms <= P99_LIMIT_MS,
        "p99 {:.3} ms over {P99_LIMIT_MS} ms",
        timing.p99_ms
    );
    assert!(
        max_frame as f64 > (SECONDS - 3.0) * FPS,
        "playback reached frame {max_frame} only"
    );
    assert!(
        !headless_seen && !end.headless,
        "no output device: underruns were not measured"
    );
    assert_eq!(end.underruns, 0, "ring underruns while playing");
}

#[test]
#[ignore = "needs --release and an uncontended machine"]
fn sixteen_tracks_with_eight_active_dsp_strips_and_voice_isolation_mix_within_budget() {
    use editor_core::audio_dsp::{
        ChannelStripDsp, CompressorConfig, DeEsserConfig, EqBandType, LimiterConfig,
        LoudnessNormalizerConfig, NoiseGateConfig, ParametricEqBandConfig, ParametricEqConfig,
        VoiceIsolationConfig,
    };
    use editor_engine::audio_mixer::AudioMixer;

    const PR19_P99_LIMIT_MS: f64 = 5.0;
    const MEASURED_BLOCKS: usize = 600;

    let m = media();
    let active_dsp = ChannelStripDsp {
        bypass: false,
        voice_isolation: VoiceIsolationConfig {
            enabled: true,
            amount: 0.85,
        },
        parametric_eq: ParametricEqConfig {
            enabled: true,
            output_gain_db: 0.5,
            bands: vec![
                ParametricEqBandConfig {
                    enabled: true,
                    kind: EqBandType::HighPass,
                    freq_hz: 85.0,
                    gain_db: 0.0,
                    q: 0.707,
                },
                ParametricEqBandConfig {
                    enabled: true,
                    kind: EqBandType::LowShelf,
                    freq_hz: 150.0,
                    gain_db: -2.0,
                    q: 0.707,
                },
                ParametricEqBandConfig {
                    enabled: true,
                    kind: EqBandType::Peaking,
                    freq_hz: 1_800.0,
                    gain_db: 2.5,
                    q: 1.4,
                },
                ParametricEqBandConfig {
                    enabled: true,
                    kind: EqBandType::HighShelf,
                    freq_hz: 9_000.0,
                    gain_db: 1.5,
                    q: 0.707,
                },
            ],
        },
        compressor: CompressorConfig {
            enabled: true,
            threshold_db: -22.0,
            ratio: 3.5,
            attack_ms: 8.0,
            release_ms: 110.0,
            knee_db: 4.0,
            makeup_gain_db: 2.0,
            sidechain_strip_id: None,
        },
        limiter: LimiterConfig {
            enabled: true,
            ceiling_dbtp: -1.0,
            release_ms: 50.0,
            lookahead_ms: 5.0,
        },
        noise_gate: NoiseGateConfig {
            enabled: true,
            threshold_db: -48.0,
            range_db: -36.0,
            attack_ms: 2.0,
            hold_ms: 40.0,
            release_ms: 120.0,
            hysteresis_db: 4.0,
        },
        de_esser: DeEsserConfig {
            enabled: true,
            frequency_hz: 6_500.0,
            q: 2.0,
            threshold_db: -26.0,
            max_reduction_db: 8.0,
            attack_ms: 1.0,
            release_ms: 60.0,
        },
        loudness_normalizer: LoudnessNormalizerConfig {
            enabled: true,
            target_lufs: -14.0,
            true_peak_limit_dbtp: -1.0,
            measured_lufs: Some(-20.0),
            measured_true_peak_dbtp: Some(-4.0),
        },
        ..ChannelStripDsp::default()
    };
    let dsp_json = serde_json::to_string(&active_dsp).unwrap();

    // 16 tracks + 4 submix buses; tracks 0..8 run the full 7-processor DSP rack + local voice isolation.
    let mut tracks = Vec::new();
    let mut items = Vec::new();
    for t in 0..16_usize {
        let output = match t {
            0..=7 => r#""outputBusId": "dx""#,
            8..=11 => r#""outputBusId": "amb""#,
            _ => r#""outputBusId": "stems""#,
        };
        let dsp_field = if t < 8 {
            format!(r#", "dsp": {dsp_json}"#)
        } else {
            String::new()
        };
        tracks.push(format!(
            r#"{{"id": "t{t}", "order": {t}, "volume": -6, {output}{dsp_field}}}"#
        ));
        let (media_id, map) = match t {
            0..=7 => ("eight", format!(r#", "audioChannelMap": [{t}]"#)),
            8..=11 => ("four", format!(r#", "audioChannelMap": [{}]"#, t - 8)),
            12..=13 => ("music", String::new()),
            _ => ("bed", String::new()),
        };
        let clip_frames = (SECONDS * FPS) as i64;
        items.push(format!(
            r#"{{"id": "c{t}", "trackId": "t{t}", "from": 0, "durationInFrames": {clip_frames},
                "type": "audio", "mediaId": "{media_id}"{map}}}"#
        ));
    }
    let buses = r#"[{"id": "dx", "outputBusId": "stems"}, {"id": "amb", "outputBusId": "stems"},
                    {"id": "stems", "volume": -3}, {"id": "fx", "volume": -9}]"#;
    let p = Project::parse(&format!(
        r#"{{"schemaVersion": "2.1", "id": "perf-pr19", "name": "perf-pr19",
            "metadata": {{ "width": 320, "height": 180, "fps": {FPS} }},
            "timeline": {{ "tracks": [{}], "items": [{}], "audioBuses": {buses} }} }}"#,
        tracks.join(","),
        items.join(",")
    ))
    .unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);

    let plan = Arc::new(p.audio().unwrap());
    assert_eq!(plan.strips.len(), 20);

    // 1. Direct synchronous benchmark of 600 x 512-sample blocks (6.4 s of 48 kHz audio)
    //    with open-ahead decoders pre-warmed.
    let mut mixer = AudioMixer::new(Arc::clone(&plan), m.files.clone());
    mixer.enable_open_ahead();
    mixer.seek(0);
    assert!(mixer.wait_ready_at(0, BLOCK_FRAMES, Duration::from_secs(5)));

    let mut block = vec![0.0_f32; BLOCK_FRAMES * 2];
    // Warm up 16 blocks so caches and STFT rings are steady-state.
    for b in 0..16_u64 {
        mixer.mix_block(b * BLOCK_FRAMES as u64, &mut block, 1.0, false);
    }

    let mut times_ms = Vec::with_capacity(MEASURED_BLOCKS);
    for b in 16..(16 + MEASURED_BLOCKS as u64) {
        let t0 = Instant::now();
        mixer.mix_block(b * BLOCK_FRAMES as u64, &mut block, 1.0, false);
        times_ms.push(t0.elapsed().as_secs_f64() * 1_000.0);
    }
    times_ms.sort_by(f64::total_cmp);
    let pct = |q: f64| -> f64 {
        let idx = ((q * times_ms.len() as f64).ceil() as usize)
            .saturating_sub(1)
            .min(times_ms.len() - 1);
        times_ms[idx]
    };
    let p50 = pct(0.50);
    let p95 = pct(0.95);
    let p99 = pct(0.99);
    let max_ms = *times_ms.last().unwrap();

    // 2. Worker playback verification (3 s) for zero underruns and zero inline opens.
    let out = AudioOutput::spawn_headless(Arc::clone(&plan), m.files.clone());
    out.set_monitor(1.0, true);
    std::thread::sleep(Duration::from_millis(250));
    out.play_from_frame(0);
    std::thread::sleep(Duration::from_secs(3));
    let telem = out.telemetry();
    let timing = out.clock().mix_timing();
    out.pause();
    drop(out);

    println!(
        r#"{{
  "test": "PR-19 16 tracks + 8 active DSP strips + voice isolation (48 kHz, BLOCK_FRAMES=512)",
  "blocks": {MEASURED_BLOCKS},
  "directMixMs": {{ "p50": {p50:.3}, "p95": {p95:.3}, "p99": {p99:.3}, "max": {max_ms:.3}, "limit": {PR19_P99_LIMIT_MS} }},
  "workerMixMs": {{ "blocks": {}, "p50": {:.3}, "p95": {:.3}, "p99": {:.3}, "max": {:.3}, "inlineOpens": {}, "underruns": {} }}
}}"#,
        timing.blocks,
        timing.p50_ms,
        timing.p95_ms,
        timing.p99_ms,
        timing.max_ms,
        timing.inline_opens,
        telem.underruns,
    );

    assert_eq!(mixer.inline_opens(), 0, "no inline decoder opens");
    assert_eq!(
        timing.inline_opens, 0,
        "worker must not open decoders inline"
    );
    assert_eq!(telem.underruns, 0, "zero audio underruns");
    assert!(
        p99 <= PR19_P99_LIMIT_MS,
        "PR-19 p99 block mix time {p99:.3} ms exceeded {PR19_P99_LIMIT_MS} ms"
    );
    assert!(
        timing.p99_ms <= PR19_P99_LIMIT_MS,
        "PR-19 worker p99 block mix time {:.3} ms exceeded {PR19_P99_LIMIT_MS} ms",
        timing.p99_ms
    );
}
