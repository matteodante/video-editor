//! The beats and bars of a song, heard by "Beat This!" (Foscarin, Schlüter and Widmer, ISMIR 2024): a small
//! transformer over a log-mel spectrogram, trained on annotated music of many genres.
//!
//! The network sees [`WINDOW_FRAMES`] frames at a time and answers two logits per frame, beat and first beat of a bar.
//! Windows, borders and peak picking follow the reference (`CPJKU/beat_this`, MIT) and its Rust port
//! (`danigb/beat-this-rs`, MIT), which also publishes the ONNX export pinned here.

use std::path::Path;

use ort::session::Session;
use ort::value::Tensor;
use serde::Serialize;

use crate::VisionError;
use crate::manifest::{ModelFile, ModelManifest};
use crate::runtime::{SessionMemory, open_session};

/// Rate of the mono samples [`track`] takes. Stereo must be averaged, not summed.
pub const SAMPLE_RATE: u32 = 22_050;

const HOP: usize = 441;
const FRAMES_PER_SECOND: f64 = SAMPLE_RATE as f64 / HOP as f64;
const N_MELS: usize = 128;
/// Half of the spectrogram's 1024-point transform, rounded up to frames: what a frame needs on each side.
const MEL_CONTEXT: usize = 2;
const WINDOW_FRAMES: usize = 1500;
/// Frames at each edge of a window whose answers are dropped.
const BORDER_FRAMES: usize = 6;
const WINDOW_STEP: usize = WINDOW_FRAMES - 2 * BORDER_FRAMES;
/// A peak is the highest of this many frames on each side.
const PEAK_REACH: usize = 3;

macro_rules! beat_this_url {
    ($file:literal) => {
        concat!(
            "https://raw.githubusercontent.com/danigb/beat-this-rs/1ae768e78f1ad83b0ed3886241dc29ffde853c40/models/",
            $file
        )
    };
}

/// The 2.1 M parameter model (checkpoint `small1`). `scripts/fetch-beat-model.sh` pins the same files.
pub const BEAT_THIS_SMALL: ModelManifest = ModelManifest {
    id: "beat-this-small",
    label: "Beat This! small",
    source: "github.com/danigb/beat-this-rs",
    licence: "MIT (JKU Linz code and weights; ONNX export by danigb)",
    files: &[
        ModelFile {
            name: "beat_this_small.onnx",
            url: beat_this_url!("beat_this_small.onnx"),
            sha256: "a5f8d39d989f31859454ba27afe61c5317ca95e4d9373e6853e5361b8937172f",
            bytes: 10_555_592,
        },
        ModelFile {
            name: "mel_spectrogram.onnx",
            url: beat_this_url!("mel_spectrogram.onnx"),
            sha256: "fdd59e65c515331308e4c8841edf99972deca646bdf6197744c2a5b7755e3de9",
            bytes: 270_742,
        },
    ],
    // macOS machine (Apple M4, 16 GB), CPU execution provider, 8 intra-op threads, 2026-12-17: peak footprint
    // 1,184,908,968 B, the highest of three songs of 124 to 171 s. Not measured on Windows.
    peak_bytes: 1_185_000_000,
};

/// Times in seconds, in order. Every downbeat is also a beat.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct BeatTimes {
    pub beats: Vec<f64>,
    pub downbeats: Vec<f64>,
}

/// Listens to mono samples at [`SAMPLE_RATE`]. `model_dir` is the installed [`BEAT_THIS_SMALL`] and the runtime must
/// be initialised.
pub fn track(
    model_dir: &Path,
    samples: &[f32],
    intra_threads: usize,
) -> Result<BeatTimes, VisionError> {
    if samples.len() <= HOP * 2 * MEL_CONTEXT {
        return Ok(BeatTimes::default());
    }
    let open = |file: &str| {
        open_session(
            &model_dir.join(file),
            intra_threads,
            SessionMemory::default(),
        )
    };
    let mel = log_mel(&mut open("mel_spectrogram.onnx")?, samples)?;
    let mut network = open("beat_this_small.onnx")?;
    let frames = mel.len() / N_MELS;
    let mut beat = vec![f32::NEG_INFINITY; frames];
    let mut downbeat = vec![f32::NEG_INFINITY; frames];
    // Where windows overlap the earlier one counts, as in training, so it is written last.
    for start in window_starts(frames).into_iter().rev() {
        let window = padded_window(&mel, start);
        let time = window.len() / N_MELS;
        let input = Tensor::from_array(([1usize, time, N_MELS], window))?;
        let outputs = network.run(ort::inputs!["spectrogram" => input])?;
        for (name, logits) in [("beat", &mut beat), ("downbeat", &mut downbeat)] {
            let output = outputs.get(name).ok_or_else(|| {
                VisionError::InvalidModel(format!("beat model missing '{name}' output"))
            })?;
            let (_, answer) = output.try_extract_tensor::<f32>()?;
            if answer.len() != time {
                return Err(VisionError::InvalidModel(format!(
                    "beat model answered {} values for {time} frames",
                    answer.len()
                )));
            }
            let valid_end = time.saturating_sub(BORDER_FRAMES);
            if let Some(valid) = answer.get(BORDER_FRAMES..valid_end) {
                for (offset, &value) in valid.iter().enumerate() {
                    if let Some(slot) =
                        logits.get_mut((start + (BORDER_FRAMES + offset) as isize) as usize)
                    {
                        *slot = value;
                    }
                }
            }
        }
    }
    Ok(pick(&beat, &downbeat))
}

/// Log-mel frames, [`N_MELS`] values each, computed a stretch at a time so memory does not grow with the song.
fn log_mel(model: &mut Session, samples: &[f32]) -> Result<Vec<f32>, VisionError> {
    let frames = 1 + samples.len() / HOP;
    let mut mel = Vec::with_capacity(frames * N_MELS);
    for own in (0..frames).step_by(WINDOW_FRAMES) {
        let from = own.saturating_sub(MEL_CONTEXT);
        let until = (own + WINDOW_FRAMES).min(frames);
        // The last stretch also takes the samples after the last whole frame.
        let end = ((until + MEL_CONTEXT) * HOP).min(samples.len());
        let stretch = samples[from * HOP..end].to_vec();
        let input = Tensor::from_array(([1usize, stretch.len()], stretch))?;
        let outputs = model.run(ort::inputs!["audio_pcm" => input])?;
        let output = outputs.get("mel_spectrogram").ok_or_else(|| {
            VisionError::InvalidModel("spectrogram model missing 'mel_spectrogram' output".into())
        })?;
        let (_, values) = output.try_extract_tensor::<f32>()?;
        let own_values = values
            .get((own - from) * N_MELS..(until - from) * N_MELS)
            .ok_or_else(|| {
                VisionError::InvalidModel(format!(
                    "spectrogram model answered {} values",
                    values.len()
                ))
            })?;
        mel.extend_from_slice(own_values);
    }
    Ok(mel)
}

/// First frame of each window. The first one starts before the song so its border falls outside, and the last one is
/// moved back to end with the song.
fn window_starts(frames: usize) -> Vec<isize> {
    let border = BORDER_FRAMES as isize;
    let mut starts: Vec<isize> = (-border..frames as isize - border)
        .step_by(WINDOW_STEP)
        .collect();
    if frames > WINDOW_STEP
        && let Some(last) = starts.last_mut()
    {
        *last = frames as isize + border - WINDOW_FRAMES as isize;
    }
    starts
}

/// The window at `start`, with silent frames where it reaches past the song. A short song makes a short window.
fn padded_window(mel: &[f32], start: isize) -> Vec<f32> {
    let frames = (mel.len() / N_MELS) as isize;
    let end = (start + WINDOW_FRAMES as isize).min(frames + BORDER_FRAMES as isize);
    let mut window = vec![0.0; (end - start) as usize * N_MELS];
    let from = start.max(0);
    let to = end.min(frames);
    let at = (from - start) as usize * N_MELS;
    let source = &mel[from as usize * N_MELS..to as usize * N_MELS];
    window[at..at + source.len()].copy_from_slice(source);
    window
}

fn pick(beat: &[f32], downbeat: &[f32]) -> BeatTimes {
    let seconds = |frame: f64| frame / FRAMES_PER_SECOND;
    let beats: Vec<f64> = peaks(beat).into_iter().map(seconds).collect();
    let mut downbeats: Vec<f64> = peaks(downbeat)
        .into_iter()
        .filter_map(|frame| {
            let time = seconds(frame);
            beats
                .iter()
                .copied()
                .min_by(|a, b| (a - time).abs().total_cmp(&(b - time).abs()))
        })
        .collect();
    downbeats.dedup();
    BeatTimes { beats, downbeats }
}

/// Frames more likely than not to be a beat (logit above 0) and the highest around; neighbours that tie are averaged.
fn peaks(logits: &[f32]) -> Vec<f64> {
    let mut groups: Vec<(f64, f64)> = Vec::new();
    for (i, &value) in logits.iter().enumerate() {
        let around = &logits[i.saturating_sub(PEAK_REACH)..(i + PEAK_REACH + 1).min(logits.len())];
        if !value.is_finite() || value <= 0.0 || around.iter().any(|&other| other > value) {
            continue;
        }
        match groups.last_mut() {
            Some((mean, count)) if i as f64 - *mean <= 1.0 => {
                *count += 1.0;
                *mean += (i as f64 - *mean) / *count;
            }
            _ => groups.push((i as f64, 1.0)),
        }
    }
    groups.into_iter().map(|(mean, _)| mean).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_cover_every_frame_of_a_song_of_any_length() {
        for frames in [1, 40, 1487, 1488, 1489, 1500, 2976, 2977, 7666] {
            let mut answered = vec![false; frames];
            let mel = vec![1.0; frames * N_MELS];
            for start in window_starts(frames) {
                let time = padded_window(&mel, start).len() / N_MELS;
                assert!(time <= WINDOW_FRAMES, "{frames} frames");
                for i in BORDER_FRAMES..time - BORDER_FRAMES {
                    if let Some(slot) = answered.get_mut((start + i as isize) as usize) {
                        *slot = true;
                    }
                }
            }
            assert!(answered.iter().all(|&a| a), "{frames} frames");
        }
    }

    #[test]
    fn a_window_past_the_song_is_silent_there() {
        let mel: Vec<f32> = (0..10 * N_MELS).map(|i| 1.0 + i as f32).collect();
        let window = padded_window(&mel, -(BORDER_FRAMES as isize));
        assert_eq!(window.len(), (10 + 2 * BORDER_FRAMES) * N_MELS);
        let (before, rest) = window.split_at(BORDER_FRAMES * N_MELS);
        let (song, after) = rest.split_at(mel.len());
        assert!(before.iter().chain(after).all(|&v| v == 0.0));
        assert_eq!(song, mel);
    }

    #[test]
    fn peaks_are_the_likely_local_maxima() {
        let mut logits = vec![-5.0; 40];
        logits[10] = 2.0;
        logits[12] = 1.0; // in the shadow of 10
        logits[20] = 3.0;
        logits[21] = 3.0; // ties with 20
        logits[30] = -0.1; // the highest around, but unlikely
        assert_eq!(peaks(&logits), vec![10.0, 20.5]);
    }

    #[test]
    fn peaks_ignores_nan_logits() {
        let mut logits = vec![-5.0; 20];
        logits[5] = f32::NAN;
        logits[12] = 2.0;
        assert_eq!(peaks(&logits), vec![12.0]);
    }

    #[test]
    fn beat_this_manifest_pins_lowercase_sha256_and_https_urls() {
        for file in BEAT_THIS_SMALL.files {
            assert_eq!(file.sha256.len(), 64, "{}", file.name);
            assert!(
                file.sha256
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            );
            assert!(file.url.starts_with("https://"), "{}", file.url);
            assert!(file.bytes > 0, "{}", file.name);
        }
    }

    #[test]
    fn a_downbeat_lands_on_its_beat() {
        let mut beat = vec![-5.0; 100];
        let mut downbeat = vec![-5.0; 100];
        for i in [10, 35, 60] {
            beat[i] = 1.0;
        }
        downbeat[11] = 1.0;
        downbeat[59] = 1.0;
        let times = pick(&beat, &downbeat);
        assert_eq!(times.beats, vec![0.2, 0.7, 1.2]);
        assert_eq!(times.downbeats, vec![0.2, 1.2]);
    }
}
