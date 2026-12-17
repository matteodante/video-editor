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
