//! Local transcription of a media file: native 16 kHz mono decode, the inference memory ceiling from
//! [`MemoryBudget`], and Whisper over ONNX Runtime from `editor-vision`, returned as an `editor-core` transcript in
//! source-media seconds.
//!
//! Order of checks: model installed, then memory ceiling, then runtime. A request without the model fails with
//! `ModelMissing` before anything is loaded or decoded; nothing here downloads.

use std::path::{Path, PathBuf};

use editor_core::transcript::{SourceRange, Transcript, TranscriptSegment, TranscriptWord};
use editor_vision::manifest::ModelManifest;
use editor_vision::provider::{SpeechTranscript, TranscribeOptions, TranscriptProvider};
use editor_vision::whisper::Whisper;

use crate::ram_cache::MemoryBudget;

pub use editor_vision::VisionError;
pub use editor_vision::manifest::{
    MANIFESTS, ModelStatus, ModelStore, WHISPER_BASE, find_manifest,
};
pub use editor_vision::runtime::SessionMemory;

#[derive(Clone, Debug)]
pub struct TranscriptionRequest {
    pub media: PathBuf,
    pub model: &'static ModelManifest,
    pub models_root: PathBuf,
    /// Path of the pinned ONNX Runtime dylib shipped with the app.
    pub runtime: PathBuf,
    pub language: Option<String>,
    /// Transcribe even when the reservation exceeds the inference budget (the user chose to proceed).
    pub allow_over_budget: bool,
}

/// What a transcription is doing, for progress reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranscribeStage {
    Decoding,
    Loading,
    Transcribing,
}

#[derive(Debug)]
pub enum TranscribeError {
    Vision(VisionError),
    Decode(String),
}

impl std::fmt::Display for TranscribeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Vision(e) => e.fmt(f),
            Self::Decode(e) => write!(f, "audio decode failed: {e}"),
        }
    }
}

impl std::error::Error for TranscribeError {}

impl From<VisionError> for TranscribeError {
    fn from(e: VisionError) -> Self {
        Self::Vision(e)
    }
}

/// The memory a transcription of `audio_seconds` reserves (the model's measured peak plus the decoded audio), or
/// [`VisionError::OverBudget`] when the budget's transcription grant cannot cover it.
pub fn check_budget(
    model: &'static ModelManifest,
    budget: &MemoryBudget,
    audio_seconds: f64,
) -> Result<u64, VisionError> {
    let needed = model.reservation_bytes(audio_seconds);
    if needed > budget.transcription_bytes {
        return Err(VisionError::OverBudget {
            model: model.id,
            needed_bytes: needed,
            budget_bytes: budget.transcription_bytes,
        });
    }
    Ok(needed)
}

/// Loads the model for a request (installed check, runtime). Split out so callers can time it.
pub fn load_model(req: &TranscriptionRequest) -> Result<Whisper, VisionError> {
    load_model_with(req, SessionMemory::default())
}

/// [`load_model`] with the sessions' memory settings spelled out (the perf bench compares them).
pub fn load_model_with(
    req: &TranscriptionRequest,
    memory: SessionMemory,
) -> Result<Whisper, VisionError> {
    let store = ModelStore::new(&req.models_root);
    store.require(req.model)?;
    editor_vision::runtime::init_runtime(&req.runtime)?;
    Whisper::load(
        &store,
        req.model,
        editor_vision::runtime::default_intra_threads(),
        memory,
    )
}

pub fn decode_speech(media: &Path) -> Result<Vec<f32>, TranscribeError> {
    editor_media::audio::decode_mono_16k(media)
        .map_err(|e| TranscribeError::Decode(format!("{e:?}")))
}

/// Transcribes `req.media` end to end: model installed, audio decoded, memory reserved within `budget` (unless
/// `req.allow_over_budget`), model loaded, then decoded. `progress(stage, fraction)` returns `false` to cancel,
/// which ends the call with [`VisionError::Cancelled`] at the next check.
pub fn transcribe_file(
    req: &TranscriptionRequest,
    budget: &MemoryBudget,
    progress: &mut dyn FnMut(TranscribeStage, f32) -> bool,
) -> Result<Transcript, TranscribeError> {
    ModelStore::new(&req.models_root).require(req.model)?;
    if !progress(TranscribeStage::Decoding, 0.0) {
        return Err(VisionError::Cancelled.into());
    }
    let samples = decode_speech(&req.media)?;
    let seconds = samples.len() as f64 / f64::from(editor_vision::provider::SAMPLE_RATE);
    if !req.allow_over_budget {
        check_budget(req.model, budget, seconds)?;
    }
    if !progress(TranscribeStage::Loading, 0.0) {
        return Err(VisionError::Cancelled.into());
    }
    let mut model = load_model(req)?;
    let options = TranscribeOptions {
        language: req.language.clone(),
    };
    let speech = model.transcribe(&samples, &options, &mut |f| {
        progress(TranscribeStage::Transcribing, f)
    })?;
    Ok(to_core(speech))
}

pub fn to_core(speech: SpeechTranscript) -> Transcript {
    Transcript {
        language: (!speech.language.is_empty()).then_some(speech.language),
        segments: speech
            .segments
            .into_iter()
            .map(|s| TranscriptSegment {
                text: s.text,
                start: s.start,
                end: s.end,
                words: s
                    .words
                    .into_iter()
                    .map(|w| TranscriptWord {
                        text: w.text,
                        start: w.start,
                        end: w.end,
                        confidence: Some(w.confidence),
                    })
                    .collect(),
            })
            .collect(),
        silences: Some(
            speech
                .silences
                .into_iter()
                .map(|q| SourceRange {
                    start: q.start,
                    end: q.end,
                })
                .collect(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sockets open in this process, from the descriptor table (`/dev/fd`).
    #[cfg(unix)]
    fn open_sockets() -> usize {
        use std::os::unix::fs::FileTypeExt;
        std::fs::read_dir("/dev/fd")
            .map(|dir| {
                dir.filter_map(Result::ok)
                    .filter(|e| {
                        std::fs::metadata(e.path()).is_ok_and(|m| m.file_type().is_socket())
                    })
                    .count()
            })
            .unwrap_or(0)
    }

    #[test]
    fn a_request_without_the_model_fails_model_missing_and_opens_no_socket() {
        let root =
            std::env::temp_dir().join(format!("editor-transcript-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        #[cfg(unix)]
        let before = open_sockets();
        let req = TranscriptionRequest {
            media: PathBuf::from("/nonexistent/speech.wav"),
            model: &WHISPER_BASE,
            models_root: root.clone(),
            runtime: PathBuf::from("/nonexistent/libonnxruntime.dylib"),
            language: Some("en".into()),
            allow_over_budget: false,
        };
        let mut progressed = false;
        let result = transcribe_file(&req, &MemoryBudget::default(), &mut |_, _| {
            progressed = true;
            true
        });
        match result {
            Err(TranscribeError::Vision(VisionError::ModelMissing { model, .. })) => {
                assert_eq!(model, "whisper-base");
            }
            other => panic!("expected ModelMissing, got {other:?}"),
        }
        assert!(!progressed);
        assert!(
            !editor_vision::runtime::runtime_ready(),
            "runtime loaded for a missing model"
        );
        assert!(!root.exists(), "a missing model created the models folder");
        #[cfg(unix)]
        assert_eq!(open_sockets(), before, "a socket was opened");
    }

    #[test]
    fn the_reservation_is_the_measured_peak_plus_the_audio() {
        let minute = WHISPER_BASE.reservation_bytes(60.0);
        assert_eq!(minute, WHISPER_BASE.peak_bytes + 60 * 16_000 * 4);
        let fits = MemoryBudget {
            transcription_bytes: minute,
            ..MemoryBudget::default()
        };
        assert_eq!(check_budget(&WHISPER_BASE, &fits, 60.0).ok(), Some(minute));
        assert!(matches!(
            check_budget(&WHISPER_BASE, &fits, 61.0),
            Err(VisionError::OverBudget {
                model: "whisper-base",
                needed_bytes,
                budget_bytes,
            }) if needed_bytes > budget_bytes
        ));
        // The measured peak (1.15 GB) fits the 1.25 GB grant of 16 GB hosts and the 2 GiB one, not 768 MiB.
        for (host, granted) in [
            (MemoryBudget::for_host_bytes(Some(8 << 30), None), false),
            (MemoryBudget::for_host_bytes(Some(16 << 30), None), true),
            (MemoryBudget::default(), true),
            (
                MemoryBudget::for_host_bytes(Some(64 << 30), Some(16 << 30)),
                true,
            ),
        ] {
            assert_eq!(
                check_budget(&WHISPER_BASE, &host, 60.0).is_ok(),
                granted,
                "{host:?}"
            );
        }
    }
}
