#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Unit and integration tests for PR-19 built-in channel-strip audio DSP suite and local
//! voice isolation.

use editor_core::audio_dsp::{
    ChannelStripDsp, CompressorConfig, DeEsserConfig, EqBandType, LimiterConfig,
    LoudnessNormalizerConfig, NoiseGateConfig, ParametricEqBandConfig, ParametricEqConfig,
    VoiceIsolationConfig,
};
use editor_core::loudness::LoudnessMeter;
use editor_core::project::Project;
use editor_engine::audio_dsp::compressor::CompressorProcessor;
use editor_engine::audio_dsp::de_esser::DeEsserProcessor;
use editor_engine::audio_dsp::limiter::LimiterProcessor;
use editor_engine::audio_dsp::loudness_norm::LoudnessNormalizerProcessor;
use editor_engine::audio_dsp::noise_gate::NoiseGateProcessor;
use editor_engine::audio_dsp::parametric_eq::ParametricEqProcessor;
use editor_engine::audio_dsp::voice_isolation::VoiceIsolationProcessor;
use editor_engine::audio_dsp::{measure_loudness, static_gain_reduction_db};
use editor_engine::audio_mixer::{AudioMixer, BLOCK_FRAMES};
use std::collections::HashMap;
use std::f64::consts::TAU;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

#[cfg(debug_assertions)]
#[global_allocator]
static ALLOCATIONS: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

const SR: f64 = 48_000.0;

fn sine_interleaved(freq_hz: f64, frames: usize, amp: f64, phase: f64) -> Vec<f64> {
    let mut out = vec![0.0; frames * 2];
    for i in 0..frames {
        let s = amp * (TAU * freq_hz * i as f64 / SR + phase).sin();
        out[i * 2] = s;
        out[i * 2 + 1] = s;
    }
    out
}

fn rms_stereo(buf: &[f64]) -> f64 {
    if buf.is_empty() {
        return 0.0;
    }
    let sum: f64 = buf.iter().map(|&x| x * x).sum();
    (sum / buf.len() as f64).sqrt()
}

fn db(val: f64) -> f64 {
    20.0 * val.max(1e-12).log10()
}

fn lin(db_val: f64) -> f64 {
    10f64.powf(db_val / 20.0)
}

fn lcg_noise(seed: &mut u64) -> f64 {
    *seed = seed
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    ((*seed >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0
}

#[test]
fn parametric_eq_hits_band_center_targets_and_zips_smoothly() {
    let mut eq = ParametricEqProcessor::new(SR);
    let cfg = ParametricEqConfig {
        enabled: true,
        output_gain_db: 0.0,
        bands: vec![
            ParametricEqBandConfig {
                enabled: true,
                kind: EqBandType::HighPass,
                freq_hz: 120.0,
                gain_db: 0.0,
                q: 0.707,
            },
            ParametricEqBandConfig {
                enabled: true,
                kind: EqBandType::Peaking,
                freq_hz: 1_000.0,
                gain_db: 6.0,
                q: 2.0,
            },
            ParametricEqBandConfig {
                enabled: true,
                kind: EqBandType::HighShelf,
                freq_hz: 8_000.0,
                gain_db: -6.0,
                q: 0.707,
            },
        ],
    };
    eq.update(&cfg);

    // 40 Hz HPF attenuation.
    let mut low = sine_interleaved(40.0, 24_000, 0.5, 0.0);
    let low_in = rms_stereo(&low[12_000 * 2..]);
    eq.process_block(&mut low);
    let low_db = db(rms_stereo(&low[12_000 * 2..]) / low_in);
    assert!(
        low_db < -15.0,
        "40 Hz should be attenuated >15 dB, got {low_db:.2} dB"
    );

    // 1 kHz peaking bell +6 dB accuracy.
    eq.reset();
    let mut mid = sine_interleaved(1_000.0, 24_000, 0.25, 0.0);
    let mid_in = rms_stereo(&mid[12_000 * 2..]);
    eq.process_block(&mut mid);
    let mid_db = db(rms_stereo(&mid[12_000 * 2..]) / mid_in);
    assert!(
        (mid_db - 6.0).abs() < 0.35,
        "1 kHz band center should be +6.0 dB, got {mid_db:.2} dB"
    );

    // Live parameter change should ramp smoothly without a sample-to-sample step click.
    let mut live_cfg = cfg.clone();
    live_cfg.bands[1].gain_db = -6.0;
    eq.update(&live_cfg);
    let mut cont = sine_interleaved(1_000.0, 1_024, 0.25, 0.0);
    eq.process_block(&mut cont);
    let max_diff = cont
        .as_chunks::<2>()
        .0
        .iter()
        .map(|f| f[0])
        .collect::<Vec<_>>()
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f64, f64::max);
    assert!(
        max_diff < 0.15,
        "live EQ parameter zip produced excessive discontinuity: {max_diff:.4}"
    );
}

#[test]
fn compressor_transfer_curve_and_external_sidechain_work_accurately() {
    // 1. Static hard-knee and soft-knee transfer curve verification.
    assert_eq!(static_gain_reduction_db(-24.0, -18.0, 4.0, 0.0), 0.0);
    let gr_hard = static_gain_reduction_db(-6.0, -18.0, 4.0, 0.0);
    assert!(
        (gr_hard - 9.0).abs() < 1e-6,
        "expected 9.0 dB GR, got {gr_hard}"
    );

    // At soft-knee center (x = W/2 = 3.0, W = 6.0, slope = 0.75): (3^2 / 12) * 0.75 = 0.5625 dB.
    let gr_knee_mid = static_gain_reduction_db(-18.0, -18.0, 4.0, 6.0);
    assert!(
        (gr_knee_mid - 0.5625).abs() < 1e-6,
        "expected 0.5625 dB at soft-knee center, got {gr_knee_mid}"
    );

    // 2. Dynamic steady-state compression matches static transfer curve + live GR meter.
    let mut comp = CompressorProcessor::new(SR);
    comp.update(&CompressorConfig {
        enabled: true,
        threshold_db: -20.0,
        ratio: 4.0,
        attack_ms: 2.0,
        release_ms: 50.0,
        knee_db: 0.0,
        makeup_gain_db: 0.0,
        sidechain_strip_id: None,
    });
    // Constant DC at -8 dBFS -> 12 dB over threshold at 4:1 -> 9.0 dB gain reduction.
    let amp = lin(-8.0);
    let mut buf = vec![amp; 4_800 * 2];
    comp.process_block(&mut buf, None);
    let out_db = db(buf[buf.len() - 2].abs());
    let measured_gr = -8.0 - out_db;
    assert!(
        (measured_gr - 9.0).abs() < 0.15,
        "expected ~9.0 dB GR, measured {measured_gr:.3} dB"
    );
    assert!(
        (comp.gain_reduction_db() - 9.0).abs() < 0.15,
        "live GR meter mismatch: {:.3}",
        comp.gain_reduction_db()
    );

    // 3. External sidechain: quiet target (-30 dBFS) stays untouched when key is silent,
    //    then compresses when external key hits -6 dBFS.
    comp.reset();
    let target_amp = lin(-30.0);
    let mut quiet = vec![target_amp; 2_400 * 2];
    let silent_key = vec![0.0; 2_400 * 2];
    comp.process_block(&mut quiet, Some(&silent_key));
    assert!(
        (quiet[quiet.len() - 2] - target_amp).abs() < 1e-6,
        "silent sidechain should apply 0 dB GR"
    );

    let mut ducked = vec![target_amp; 4_800 * 2];
    let loud_key = vec![lin(-6.0); 4_800 * 2];
    comp.process_block(&mut ducked, Some(&loud_key));
    let expected_sc_gr = (20.0 - 6.0) * 0.75; // 10.5 dB
    let sc_gr = db(target_amp / ducked[ducked.len() - 2].abs());
    assert!(
        (sc_gr - expected_sc_gr).abs() < 0.2,
        "sidechain GR expected {expected_sc_gr:.2} dB, got {sc_gr:.2} dB"
    );
}

#[test]
fn brickwall_limiter_holds_true_peak_within_ceiling_on_intersample_peaks() {
    let ceiling_dbtp = -1.0;
    let mut lim = LimiterProcessor::new(SR);
    lim.update(&LimiterConfig {
        enabled: true,
        ceiling_dbtp,
        release_ms: 50.0,
        lookahead_ms: 5.0,
    });

    // Worst-case inter-sample peak signal: fs/4 (12 kHz) at 45 deg phase with +3 dB peak,
    // where discrete samples are 0.707 * amp while reconstructed inter-sample peak is 1.0 * amp.
    let frames = 48_000;
    let mut sig = sine_interleaved(SR / 4.0, frames, lin(3.0), std::f64::consts::FRAC_PI_4);
    // Inject an additional +6 dBFS broadband transient spike mid-signal.
    for i in 20_000..20_064 {
        sig[i * 2] = 2.0;
        sig[i * 2 + 1] = -2.0;
    }

    for chunk in sig.chunks_mut(BLOCK_FRAMES * 2) {
        lim.process_block(chunk);
    }

    let f32_out: Vec<f32> = sig.iter().map(|&x| x as f32).collect();
    let mut meter = LoudnessMeter::stereo(true);
    meter.push_interleaved(&f32_out);
    let tp = meter.true_peak_db();
    assert!(
        tp <= ceiling_dbtp + 0.1,
        "true peak {tp:.3} dBTP exceeded ceiling {ceiling_dbtp} + 0.1 dBTP"
    );
    assert!(
        tp >= ceiling_dbtp - 1.5,
        "limiter over-attenuated signal too far: {tp:.3} dBTP"
    );
}

#[test]
fn noise_gate_respects_open_close_hysteresis_and_hold() {
    let mut gate = NoiseGateProcessor::new(SR);
    gate.update(&NoiseGateConfig {
        enabled: true,
        threshold_db: -35.0,
        range_db: -40.0,
        attack_ms: 1.0,
        hold_ms: 20.0,
        release_ms: 15.0,
        hysteresis_db: 6.0, // closes below -41 dB
    });
    gate.reset();

    // 1. Signal at -38 dB (below open threshold -35 dB) stays closed.
    let mut below_open = vec![lin(-38.0); 2_400 * 2];
    gate.process_block(&mut below_open);
    assert!(!gate.is_open(), "gate should stay closed at -38 dB");
    let closed_att = db(below_open[below_open.len() - 2].abs() / lin(-38.0));
    assert!(
        closed_att < -35.0,
        "closed gate should attenuate near -40 dB, got {closed_att:.2} dB"
    );

    // 2. Signal rises to -25 dB -> opens gate.
    let mut loud = vec![lin(-25.0); 2_400 * 2];
    gate.process_block(&mut loud);
    assert!(gate.is_open(), "gate should open at -25 dB");
    let open_gain = db(loud[loud.len() - 2].abs() / lin(-25.0));
    assert!(
        open_gain.abs() < 0.2,
        "open gate should pass near 0 dB, got {open_gain:.2} dB"
    );

    // 3. Signal drops into hysteresis band (-38 dB, above close threshold -41 dB) -> stays open!
    let mut hyst_band = vec![lin(-38.0); 4_800 * 2];
    gate.process_block(&mut hyst_band);
    assert!(
        gate.is_open(),
        "hysteresis must keep gate open at -38 dB (close threshold -41 dB)"
    );

    // 4. Signal drops to -50 dB (below -41 dB) -> closes after hold_ms + release_ms.
    let mut quiet = vec![lin(-50.0); 9_600 * 2];
    gate.process_block(&mut quiet);
    assert!(
        !gate.is_open(),
        "gate should close at -50 dB after hold expires"
    );
    let final_att = db(quiet[quiet.len() - 2].abs() / lin(-50.0));
    assert!(
        final_att < -30.0,
        "gate should attenuate once closed, got {final_att:.2} dB"
    );
}

#[test]
fn de_esser_attenuates_sibilance_at_6500hz_without_dulling_500hz() {
    let mut de = DeEsserProcessor::new(SR);
    de.update(&DeEsserConfig {
        enabled: true,
        frequency_hz: 6_500.0,
        q: 2.0,
        threshold_db: -24.0,
        max_reduction_db: 12.0,
        attack_ms: 1.0,
        release_ms: 50.0,
    });

    // Strong 6.5 kHz sibilant tone at -6 dBFS -> attenuated heavily.
    let mut sib = sine_interleaved(6_500.0, 24_000, lin(-6.0), 0.0);
    let sib_in = rms_stereo(&sib[12_000 * 2..]);
    de.process_block(&mut sib);
    let sib_change_db = db(rms_stereo(&sib[12_000 * 2..]) / sib_in);
    assert!(
        sib_change_db <= -6.0,
        "6.5 kHz sibilant should be attenuated by >= 6 dB, got {sib_change_db:.2} dB"
    );

    // Strong 500 Hz speech fundamental at -6 dBFS -> virtually untouched.
    de.reset();
    let mut fund = sine_interleaved(500.0, 24_000, lin(-6.0), 0.0);
    let fund_in = rms_stereo(&fund[12_000 * 2..]);
    de.process_block(&mut fund);
    let fund_change_db = db(rms_stereo(&fund[12_000 * 2..]) / fund_in);
    assert!(
        fund_change_db.abs() < 0.35,
        "500 Hz fundamental must stay untouched, changed by {fund_change_db:.2} dB"
    );
}

#[test]
fn loudness_normalizer_hits_target_lufs_within_0_2_lu_and_guards_true_peak() {
    // 4 seconds of -26 LUFS 1 kHz stereo tone -> normalize to -14.0 LUFS.
    let frames = (SR * 4.0) as usize;
    let raw = sine_interleaved(1_000.0, frames, lin(-26.0), 0.0);
    let raw_f32: Vec<f32> = raw.iter().map(|&x| x as f32).collect();
    let measured = measure_loudness(&raw_f32);
    assert!(
        (measured.integrated_lufs - (-26.0)).abs() < 0.2,
        "measured raw loudness {:.3} LUFS",
        measured.integrated_lufs
    );

    let mut norm = LoudnessNormalizerProcessor::new(SR);
    norm.update(&LoudnessNormalizerConfig {
        enabled: true,
        target_lufs: -14.0,
        true_peak_limit_dbtp: -1.0,
        measured_lufs: Some(measured.integrated_lufs),
    });

    let mut processed = raw;
    for chunk in processed.chunks_mut(BLOCK_FRAMES * 2) {
        norm.process_block(chunk);
    }
    let proc_f32: Vec<f32> = processed.iter().map(|&x| x as f32).collect();
    let after = measure_loudness(&proc_f32);
    assert!(
        (after.integrated_lufs - (-14.0)).abs() <= 0.2,
        "normalized loudness {:.3} LUFS not within 0.2 LU of -14.0",
        after.integrated_lufs
    );
    assert!(
        after.true_peak_dbtp <= -1.0 + 0.1,
        "normalized true peak {:.3} dBTP exceeded -1.0 + 0.1 dBTP",
        after.true_peak_dbtp
    );
}

#[test]
fn voice_isolation_improves_snr_by_at_least_6db_while_preserving_speech() {
    // Synthesize 3 seconds of realistic modulated multi-formant speech (syllables alternating
    // with pauses) mixed with stationary broadband noise at ~1 dB input SNR.
    let frames = (SR * 3.0) as usize;
    let mut clean_speech = vec![0.0_f64; frames * 2];
    let mut noise = vec![0.0_f64; frames * 2];
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;

    // 4 Hz syllable modulation with 50% duty-cycle voiced/pause segments + 0.4 s initial noise-only lead-in.
    let mut speech_mask = vec![false; frames];
    for i in 0..frames {
        let t = i as f64 / SR;
        let in_syllable = t >= 0.45 && ((t - 0.45) * 2.5).fract() < 0.55;
        speech_mask[i] = in_syllable;
        let env = if in_syllable {
            let local = ((t - 0.45) * 2.5).fract() / 0.55;
            (std::f64::consts::PI * local).sin().powf(0.5)
        } else {
            0.0
        };
        // Formant harmonics: F0=165 Hz, F1=495 Hz, F2=1485 Hz, F3=2475 Hz.
        let pitch = 165.0 + 18.0 * (TAU * 1.3 * t).sin();
        let vocal = 0.40 * (TAU * pitch * t).sin()
            + 0.35 * (TAU * 3.0 * pitch * t).sin()
            + 0.20 * (TAU * 9.0 * pitch * t).sin()
            + 0.10 * (TAU * 15.0 * pitch * t).sin();
        let s = 0.25 * env * vocal;
        clean_speech[i * 2] = s;
        clean_speech[i * 2 + 1] = s;

        let n_l = 0.08 * lcg_noise(&mut seed);
        let n_r = 0.08 * lcg_noise(&mut seed);
        noise[i * 2] = n_l;
        noise[i * 2 + 1] = n_r;
    }

    let mut noisy = vec![0.0_f64; frames * 2];
    for i in 0..noisy.len() {
        noisy[i] = clean_speech[i] + noise[i];
    }

    // Helper: compute active-speech power vs pause noise-floor power (accounting for 256-sample latency).
    let measure_snr_and_speech_rms = |sig: &[f64], latency: usize| -> (f64, f64) {
        let mut speech_sq = 0.0;
        let mut speech_n = 0usize;
        let mut pause_sq = 0.0;
        let mut pause_n = 0usize;
        // Skip first 0.55 s warmup and trailing edge.
        let start = (SR * 0.55) as usize;
        let end = frames.saturating_sub(latency + 512);
        for (i, &is_speech) in speech_mask.iter().enumerate().take(end).skip(start) {
            let o = i + latency;
            let p = 0.5 * (sig[o * 2] * sig[o * 2] + sig[o * 2 + 1] * sig[o * 2 + 1]);
            if is_speech {
                speech_sq += p;
                speech_n += 1;
            } else {
                pause_sq += p;
                pause_n += 1;
            }
        }
        let s_pow = speech_sq / speech_n.max(1) as f64;
        let n_pow = (pause_sq / pause_n.max(1) as f64).max(1e-18);
        let snr_db = 10.0 * (s_pow / n_pow).log10();
        (snr_db, s_pow.sqrt())
    };

    let (input_snr_db, input_speech_rms) = measure_snr_and_speech_rms(&noisy, 0);

    let mut vi = VoiceIsolationProcessor::new(SR);
    vi.update(&VoiceIsolationConfig {
        enabled: true,
        amount: 0.9,
    });
    let latency = vi.latency_samples();
    let mut isolated = noisy;
    for chunk in isolated.chunks_mut(BLOCK_FRAMES * 2) {
        vi.process_block(chunk);
    }

    let (output_snr_db, output_speech_rms) = measure_snr_and_speech_rms(&isolated, latency);
    let snr_gain_db = output_snr_db - input_snr_db;
    assert!(
        snr_gain_db >= 6.0,
        "voice isolation SNR gain {snr_gain_db:.2} dB < +6.0 dB (in {input_snr_db:.2} -> out {output_snr_db:.2} dB)"
    );
    // Speech energy must remain substantially preserved (> 40% of clean speech RMS).
    let (_, clean_speech_rms) = measure_snr_and_speech_rms(&clean_speech, 0);
    assert!(
        output_speech_rms >= clean_speech_rms * 0.45,
        "speech energy collapsed: out {output_speech_rms:.4} vs clean {clean_speech_rms:.4} (in {input_speech_rms:.4})"
    );
}

fn write_tone_wav(path: &Path, seconds: f64, freq: f64, amp: f64) {
    let frames = (SR * seconds) as usize;
    let data_bytes = (frames * 4) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&(SR as u32).to_le_bytes());
    out.extend_from_slice(&(SR as u32 * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..frames {
        let s = (amp * (TAU * freq * i as f64 / SR).sin()).clamp(-1.0, 1.0);
        let v = (s * 32767.0).round() as i16;
        out.extend_from_slice(&v.to_le_bytes());
        out.extend_from_slice(&v.to_le_bytes());
    }
    fs::write(path, out).unwrap();
}

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn audio_mixer_runs_full_dsp_suite_and_voice_isolation_with_zero_allocations() {
    let dir =
        TempDir(std::env::temp_dir().join(format!("audio_dsp_noalloc_{}", std::process::id())));
    fs::create_dir_all(&dir.0).unwrap();
    let speech_wav = dir.0.join("speech.wav");
    let music_wav = dir.0.join("music.wav");
    write_tone_wav(&speech_wav, 3.0, 440.0, 0.5);
    write_tone_wav(&music_wav, 3.0, 220.0, 0.4);

    let full_dsp = ChannelStripDsp {
        bypass: false,
        voice_isolation: VoiceIsolationConfig {
            enabled: true,
            amount: 0.75,
        },
        parametric_eq: ParametricEqConfig {
            enabled: true,
            output_gain_db: 1.0,
            ..ParametricEqConfig::default()
        },
        compressor: CompressorConfig {
            enabled: true,
            threshold_db: -20.0,
            ratio: 4.0,
            sidechain_strip_id: Some("t0".into()),
            ..CompressorConfig::default()
        },
        limiter: LimiterConfig {
            enabled: true,
            ceiling_dbtp: -1.0,
            ..LimiterConfig::default()
        },
        noise_gate: NoiseGateConfig {
            enabled: true,
            threshold_db: -45.0,
            ..NoiseGateConfig::default()
        },
        de_esser: DeEsserConfig {
            enabled: true,
            ..DeEsserConfig::default()
        },
        loudness_normalizer: LoudnessNormalizerConfig {
            enabled: true,
            target_lufs: -14.0,
            measured_lufs: Some(-18.0),
            ..LoudnessNormalizerConfig::default()
        },
        ..ChannelStripDsp::default()
    };
    let dsp_json = serde_json::to_string(&full_dsp).unwrap();
    let proj_json = format!(
        r#"{{
        "schemaVersion": "2.1",
        "id": "dsp-mix",
        "name": "DSP Mix",
        "metadata": {{ "width": 320, "height": 180, "fps": 30 }},
        "timeline": {{
            "tracks": [
                {{ "id": "t0", "order": 0, "volume": 0 }},
                {{ "id": "t1", "order": 1, "volume": 0, "outputBusId": "dx", "dsp": {dsp_json} }}
            ],
            "items": [
                {{ "id": "c0", "trackId": "t0", "from": 0, "durationInFrames": 90, "type": "audio", "mediaId": "speech" }},
                {{ "id": "c1", "trackId": "t1", "from": 0, "durationInFrames": 90, "type": "audio", "mediaId": "music" }}
            ],
            "audioBuses": [
                {{ "id": "dx", "name": "Dialogue", "volume": 0, "dsp": {dsp_json} }}
            ]
        }}
    }}"#
    );
    let project = Project::parse(&proj_json).unwrap();
    let plan = Arc::new(project.audio().unwrap());
    let files = HashMap::from([("speech".into(), speech_wav), ("music".into(), music_wav)]);

    let mut mixer = AudioMixer::new(Arc::clone(&plan), files.clone());
    mixer.enable_open_ahead();
    mixer.seek(0);
    assert!(mixer.wait_ready_at(0, BLOCK_FRAMES, Duration::from_secs(5)));

    let mut block = vec![0.0_f32; BLOCK_FRAMES * 2];
    // Warm up one block before asserting zero allocations.
    mixer.mix_block(0, &mut block, 1.0, false);

    // Mix 32 blocks (512 samples each) with ALL 7 DSP modules active on track + bus under assert_no_alloc!
    #[cfg(debug_assertions)]
    assert_no_alloc::assert_no_alloc(|| {
        for b in 1..33_u64 {
            mixer.mix_block(b * BLOCK_FRAMES as u64, &mut block, 1.0, false);
        }
    });
    #[cfg(not(debug_assertions))]
    for b in 1..33_u64 {
        mixer.mix_block(b * BLOCK_FRAMES as u64, &mut block, 1.0, false);
    }

    // Verify strip telemetry reports non-zero gain reduction on the compressed strip.
    let meters = mixer.strip_meters();
    assert_eq!(meters.len(), 3);
    assert!(
        meters[1].gain_reduction_db > 0.5,
        "expected measurable GR on sidechained compressed strip t1, got {}",
        meters[1].gain_reduction_db
    );
}

#[test]
fn band_pass_preserves_the_centre_and_attenuates_both_sides() {
    let cfg = ParametricEqConfig {
        enabled: true,
        output_gain_db: 0.0,
        bands: vec![ParametricEqBandConfig {
            enabled: true,
            kind: EqBandType::BandPass,
            freq_hz: 1000.0,
            gain_db: 0.0,
            q: 1.0,
        }],
    };
    for freq in [100.0, 1000.0, 10000.0] {
        let mut eq = ParametricEqProcessor::new(SR);
        eq.update(&cfg);
        let mut samples = sine_interleaved(freq, 4800, 0.5, 0.0);
        let reference = rms_stereo(&samples[4800..]);
        eq.process_block(&mut samples);
        let gain = db(rms_stereo(&samples[4800..]) / reference);
        if freq == 1000.0 {
            assert!(gain.abs() < 0.1, "{freq} Hz: {gain} dB");
        } else {
            assert!(gain < -18.0, "{freq} Hz: {gain} dB");
        }
    }
}
