//! Beats and bars of a song or of a video's sound, with the model installed next to the app.

use std::path::Path;

use editor_vision::beat_this::{self, BEAT_THIS_SMALL, BeatTimes};
use editor_vision::manifest::ModelStore;
use editor_vision::runtime::{default_intra_threads, init_runtime};

/// `models_root` holds the `beat-this-small` folder; `runtime` is the ONNX Runtime library.
pub fn track_beats(media: &Path, models_root: &Path, runtime: &Path) -> Result<BeatTimes, String> {
    let model = ModelStore::new(models_root)
        .require(&BEAT_THIS_SMALL)
        .map_err(|e| e.to_string())?;
    init_runtime(runtime).map_err(|e| e.to_string())?;
    let samples = editor_media::audio::decode_mono(media, beat_this::SAMPLE_RATE)
        .map_err(|e| e.to_string())?;
    beat_this::track(&model, &samples, default_intra_threads()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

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
            let chord = 0.1
                * (-since_bar / 0.8).exp()
                * (tone(root) + tone(root * 1.25) + tone(root * 1.5));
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
    fn the_model_hears_the_beats_and_bars_of_a_song() {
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
        let file =
            std::env::temp_dir().join(format!("editor-beats-{}-song.wav", std::process::id()));
        std::fs::write(&file, song_wav(beat, first, seconds)).unwrap();
        let heard = track_beats(&file, &vendor.join("models"), &vendor.join(runtime));
        let _ = std::fs::remove_file(&file);
        let heard = heard.unwrap();

        let off = |time: f64, period: f64| {
            let turns = (time - first) / period;
            (turns - turns.round()).abs() * period
        };
        let played = (seconds as f64 - first) / beat;
        assert!(
            (heard.beats.len() as f64 - played).abs() <= 2.0,
            "{heard:?}"
        );
        assert!(
            heard.beats.iter().all(|&t| off(t, beat) < 0.04),
            "{heard:?}"
        );
        let on_the_bar = heard
            .downbeats
            .iter()
            .filter(|&&t| off(t, 4.0 * beat) < 0.04)
            .count();
        assert!(on_the_bar * 10 >= heard.downbeats.len() * 9, "{heard:?}");
        assert!(on_the_bar as f64 >= played / 4.0 * 0.9, "{heard:?}");
    }
}
