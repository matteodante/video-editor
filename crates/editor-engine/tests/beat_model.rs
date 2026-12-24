//! The beat model on a synthetic song. A file of its own: the ONNX Runtime stays loaded in the process, which the
//! transcription tests of the library refuse.

use editor_engine::beats::{KnownSong, song_beats};
use std::path::Path;

const RATE: usize = 44_100;

/// Kick on every beat with a chord change on each bar, 16-bit stereo.
fn song_wav(beat: f64, first: f64, seconds: usize) -> Vec<u8> {
    let samples = seconds * RATE;
    let mut pcm = Vec::with_capacity(samples * 4);
    for i in 0..samples {
        let t = i as f64 / RATE as f64 - first;
        let tone = |hz: f64| (std::f64::consts::TAU * hz * t).sin();
        let (number, since) = ((t / beat).floor(), t.rem_euclid(beat));
        let root = [110.0, 146.8, 98.0, 130.8][(number / 4.0).floor().rem_euclid(4.0) as usize];
        let since_bar = t.rem_euclid(4.0 * beat);
        let kick = 0.5 * (-since / 0.05).exp() * tone(60.0);
        let snare = if number.rem_euclid(2.0) == 1.0 {
            0.3 * (-since / 0.04).exp() * tone(1_730.0) * tone(2_911.0)
        } else {
            0.0
        };
        let chord =
            0.1 * (-since_bar / 0.8).exp() * (tone(root) + tone(root * 1.25) + tone(root * 1.5));
        let value = if t < 0.0 { 0.0 } else { kick + snare + chord };
        let sample = ((value * 32_000.0) as i16).to_le_bytes();
        pcm.extend([sample, sample].concat());
    }
    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend(b"RIFF");
    wav.extend((36 + pcm.len() as u32).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    wav.extend((RATE as u32).to_le_bytes());
    wav.extend((RATE as u32 * 4).to_le_bytes());
    wav.extend(b"\x04\0\x10\0data");
    wav.extend((pcm.len() as u32).to_le_bytes());
    wav.extend(pcm);
    wav
}

#[test]
fn the_beats_and_bars_of_a_song_are_found() {
    let runtime = if cfg!(target_os = "windows") {
        "onnxruntime/windows-x64/onnxruntime.dll"
    } else {
        "onnxruntime/macos-arm64/libonnxruntime.dylib"
    };
    let installed = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .map(|dir| dir.join("vendor"))
        .find(|dir| dir.join("models/beat-this-small").is_dir() && dir.join(runtime).is_file());
    let Some(vendor) = installed else {
        eprintln!("skipped: run scripts/fetch-beat-model.sh and scripts/fetch-onnxruntime.sh");
        return;
    };
    let (beat, first, seconds) = (0.5, 0.31, 40);
    let file = std::env::temp_dir().join(format!("editor-beats-{}-song.wav", std::process::id()));
    std::fs::write(&file, song_wav(beat, first, seconds)).unwrap();
    let found = song_beats(
        &file,
        &vendor.join("models"),
        &vendor.join(runtime),
        &KnownSong::default(),
    );
    let _ = std::fs::remove_file(&file);
    let found = found.unwrap().expect("beats");

    assert!((found.bpm - 60.0 / beat).abs() < 0.05, "{found:?}");
    assert!(found.steady, "{found:?}");
    assert_eq!(found.beats_per_bar, 4);
    assert!(
        (found.first_downbeat_seconds - first).abs() < 0.01,
        "{found:?}"
    );
    assert_eq!(found.strengths.len(), found.beats.len());
    assert!(
        found
            .strengths
            .iter()
            .all(|s| s.is_finite() && (0.0..=1.0).contains(s))
    );
    assert!(found.strengths.iter().any(|&s| s > 0.9));
}

#[test]
fn what_the_caller_says_of_the_song_is_checked_before_the_model_is_looked_for() {
    let known = KnownSong {
        bpm: Some(20.0),
        ..KnownSong::default()
    };
    let nowhere = Path::new("/nonexistent");
    let error = song_beats(nowhere, nowhere, nowhere, &known).unwrap_err();
    assert!(error.contains("from 40 to 220"), "{error}");
    let error = song_beats(nowhere, nowhere, nowhere, &KnownSong::default()).unwrap_err();
    assert!(error.contains("beat-this-small"), "{error}");
}
