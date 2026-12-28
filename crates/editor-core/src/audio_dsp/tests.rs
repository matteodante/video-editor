use super::*;
use std::f64::consts::TAU;

fn sine_stereo(freq_hz: f64, frames: usize, amp: f32) -> Vec<f32> {
    let mut out = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let v = (amp as f64 * (TAU * freq_hz * (i as f64 / DSP_SAMPLE_RATE)).sin()) as f32;
        out.push(v);
        out.push(v);
    }
    out
}

fn rms(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
    (sum / samples.len() as f64).sqrt()
}

fn dominant_freq_hz(samples: &[f32]) -> f64 {
    let frames = samples.len() / 2;
    let skip = frames / 8;
    let end = frames - skip;
    let mut crossings = 0usize;
    for i in (skip + 1)..end {
        let prev = samples[(i - 1) * 2];
        let curr = samples[i * 2];
        if (prev <= 0.0 && curr > 0.0) || (prev >= 0.0 && curr < 0.0) {
            crossings += 1;
        }
    }
    let duration = (end - skip) as f64 / DSP_SAMPLE_RATE;
    (crossings as f64 / 2.0) / duration
}

#[test]
fn eq_high_pass_attenuates_low_frequency() {
    let eq = AudioEqSettings {
        enabled: true,
        low_cut_enabled: true,
        low_cut_freq_hz: 150.0,
        low_cut_slope_db: 24,
        ..Default::default()
    };
    let mut low = sine_stereo(40.0, 24_000, 0.8);
    let mut high = sine_stereo(2_000.0, 24_000, 0.8);
    let mut proc = EqProcessor::new(&eq, DSP_SAMPLE_RATE);
    proc.process_interleaved(&mut low);
    proc.reset();
    proc.process_interleaved(&mut high);

    let low_rms = rms(&low[12_000..]);
    let high_rms = rms(&high[12_000..]);
    assert!(
        low_rms < 0.08,
        "40 Hz should be heavily attenuated: {low_rms}"
    );
    assert!((high_rms - 0.8 * std::f64::consts::FRAC_1_SQRT_2).abs() < 0.05);
}

#[test]
fn eq_peaking_boosts_target_band() {
    let eq = AudioEqSettings {
        enabled: true,
        low_mid_enabled: true,
        low_mid_type: EqBandType::Peaking,
        low_mid_freq_hz: 1_000.0,
        low_mid_gain_db: 6.0,
        low_mid_q: 2.0,
        ..Default::default()
    };
    let mut sig = sine_stereo(1_000.0, 24_000, 0.25);
    let before = rms(&sig[12_000..]);
    EqProcessor::new(&eq, DSP_SAMPLE_RATE).process_interleaved(&mut sig);
    let after = rms(&sig[12_000..]);
    let boost_db = 20.0 * (after / before).log10();
    assert!((boost_db - 6.0).abs() < 0.5, "got {boost_db} dB boost");
}

#[test]
fn wsola_doubles_length_and_preserves_pitch() {
    let src = sine_stereo(440.0, 24_000, 0.6);
    let stretched = stretch_and_pitch_stereo(&src, 0.5, 0.0);
    assert_eq!(stretched.len() / 2, 48_000);
    let freq = dominant_freq_hz(&stretched);
    assert!((freq - 440.0).abs() < 25.0, "freq drifted to {freq}");
}

#[test]
fn pitch_shifter_raises_octave_preserving_duration() {
    let src = sine_stereo(220.0, 24_000, 0.6);
    let shifted = stretch_and_pitch_stereo(&src, 1.0, 12.0);
    assert_eq!(shifted.len() / 2, 24_000);
    let freq = dominant_freq_hz(&shifted);
    assert!((freq - 440.0).abs() < 35.0, "expected ~440 Hz, got {freq}");
}

#[test]
fn ducking_and_reverse_behave_cleanly() {
    let settings = AudioDuckingSettings {
        enabled: true,
        target_gain_db: -12.0,
        threshold_db: -20.0,
        attack_ms: 5.0,
        release_ms: 50.0,
        trigger_track_ids: vec!["vo".into()],
    };
    let mut env = DuckingEnvelope::new(&settings, DSP_SAMPLE_RATE);
    let mut g = 1.0;
    for _ in 0..4_800 {
        g = env.step(0.5);
    }
    assert!((g - 10f64.powf(-12.0 / 20.0)).abs() < 0.02, "duck gain {g}");
    for _ in 0..24_000 {
        g = env.step(0.0);
    }
    assert!((g - 1.0).abs() < 0.02, "released gain {g}");

    let mut pair = vec![1.0_f32, 2.0, 3.0, 4.0, 5.0, 6.0];
    reverse_stereo(&mut pair);
    assert_eq!(pair, vec![5.0, 6.0, 3.0, 4.0, 1.0, 2.0]);
}

#[test]
fn wsola_has_no_zero_click_at_sample_zero_and_handles_short_blocks() {
    // Constant DC signal must stay ~0.5 from sample 0 onward (no hann[0]==0 zero dropout).
    let dc = vec![0.5_f32; 512 * 2];
    let stretched = stretch_and_pitch_stereo(&dc, 0.5, 0.0);
    assert!(
        (stretched[0] - 0.5).abs() < 0.05 && (stretched[1] - 0.5).abs() < 0.05,
        "sample 0 dropped out to ({}, {}), expected ~0.5",
        stretched[0],
        stretched[1]
    );
    let min_abs = stretched
        .iter()
        .copied()
        .fold(f32::INFINITY, |a, b| a.min(b.abs()));
    assert!(
        min_abs > 0.4,
        "DC stretch had amplitude dropout down to {min_abs}"
    );

    // Short input (160 frames): win must be <= in_frames/2 (80), not in_frames (160).
    let short_dc = vec![0.5_f32; 160 * 2];
    let short_out = stretch_and_pitch_stereo(&short_dc, 0.5, 0.0);
    assert_eq!(short_out.len() / 2, 320);
    assert!(
        (short_out[0] - 0.5).abs() < 0.05,
        "short block sample 0 dropped out: {}",
        short_out[0]
    );
}

#[test]
fn rejects_unknown_processors_and_fields_at_every_level() {
    for name in [
        "voiceIsolation",
        "noiseGate",
        "deEsser",
        "parametricEq",
        "compressor",
        "limiter",
        "loudnessNormalizer",
    ] {
        let json = format!(r#"{{"{name}":{{"enabled":true,"treshold":-24}}}}"#);
        let err = serde_json::from_str::<ChannelStripDspPatch>(&json).unwrap_err();
        assert!(err.to_string().contains("treshold"), "{err}");
        assert!(serde_json::from_str::<ChannelStripDsp>(&json).is_err());
    }
    for bad in [
        r#"{"compresor":{}}"#,
        r#"{"parametricEq":{"bands":[{"freq":1000}]}}"#,
    ] {
        assert!(serde_json::from_str::<ChannelStripDspPatch>(bad).is_err());
        assert!(serde_json::from_str::<ChannelStripDsp>(bad).is_err());
    }
}

#[test]
fn eq_aliases_serialize_canonically_and_preserve_band_defaults() {
    for (alias, canonical) in [
        ("highPass", "high-pass"),
        ("lowPass", "low-pass"),
        ("bandPass", "band-pass"),
        ("highShelf", "high-shelf"),
        ("lowShelf", "low-shelf"),
    ] {
        let json = format!(r#"{{"kind":"{alias}"}}"#);
        let band: ParametricEqBandConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(
            serde_json::to_string(&band.kind).unwrap(),
            format!(r#""{canonical}""#)
        );
        assert!(band.enabled);
        assert_eq!(band.freq_hz, 1000.0);
    }
}
