//! The beats and bars of a song or of a video's sound: one analysis for the app, the command line and the MCP tools.
//!
//! A beat model hears them (`editor_vision::beat_this`) and [`grid`] lays a steady grid through what it heard.

mod grid;

use std::path::Path;

use editor_vision::beat_this::{self, BEAT_THIS_SMALL};
use editor_vision::manifest::ModelStore;
use editor_vision::runtime::{default_intra_threads, init_runtime};
use serde::Serialize;

/// What the caller already knows of a song.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct KnownSong {
    /// Tempo, refined by up to 1.5%. For a song heard at half or double speed.
    pub bpm: Option<f64>,
    /// Time in seconds of the first beat of any bar.
    pub first_downbeat: Option<f64>,
    pub beats_per_bar: Option<u32>,
}

impl KnownSong {
    fn check(&self) -> Result<(), String> {
        if self.bpm.is_some_and(|bpm| !(40.0..=220.0).contains(&bpm)) {
            return Err("the tempo must be from 40 to 220 beats per minute".into());
        }
        if self
            .first_downbeat
            .is_some_and(|time| !(time.is_finite() && time >= 0.0))
        {
            return Err("the first downbeat must be a time in seconds, 0 or later".into());
        }
        if self
            .beats_per_bar
            .is_some_and(|beats| !(1..=16).contains(&beats))
        {
            return Err("a bar must have from 1 to 16 beats".into());
        }
        Ok(())
    }
}

/// Where the beats and bars of a song start, in seconds of its media. Beat `n` of the steady grid is at
/// `first_downbeat_seconds + n * beat_seconds`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SongBeats {
    pub bpm: f64,
    pub beats_per_bar: u32,
    pub beat_seconds: f64,
    pub first_downbeat_seconds: f64,
    /// Lead of the beat the bar starts on over the next likely one, 0 to 1.
    pub downbeat_confidence: f64,
    /// The furthest the song strays from the grid.
    pub drift_seconds: f64,
    /// Whether the song keeps its tempo. `beats` and `bars` are then those of the grid, and otherwise the ones heard
    /// one by one, unless the caller described the song.
    pub steady: bool,
    pub beats: Vec<f64>,
    pub bars: Vec<f64>,
    /// Peak onset strength near each beat in `beats`, normalized to `0.0..=1.0` over the song.
    pub strengths: Vec<f32>,
}

/// Finds the beats of a media file; `None` when it has no beat. `models_root` holds the `beat-this-small` folder and
/// `runtime` is the ONNX Runtime library.
pub fn song_beats(
    media: &Path,
    models_root: &Path,
    runtime: &Path,
    known: &KnownSong,
) -> Result<Option<SongBeats>, String> {
    known.check()?;
    let model = ModelStore::new(models_root)
        .require(&BEAT_THIS_SMALL)
        .map_err(|e| e.to_string())?;
    init_runtime(runtime).map_err(|e| e.to_string())?;
    let samples = editor_media::audio::decode_mono(media, beat_this::SAMPLE_RATE)
        .map_err(|e| e.to_string())?;
    let heard =
        beat_this::track(&model, &samples, default_intra_threads()).map_err(|e| e.to_string())?;
    Ok(grid::fit(&samples, beat_this::SAMPLE_RATE, &heard, known))
}
