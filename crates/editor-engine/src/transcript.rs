//! Local transcription of a media file: native 16 kHz mono decode, the inference memory ceiling from
//! [`MemoryBudget`], and Whisper over ONNX Runtime from `editor-vision`, returned as an `editor-core` transcript in
//! source-media seconds.
//!
//! Order of checks: model installed, then memory ceiling, then runtime. A request without the model fails with
//! `ModelMissing` before anything is loaded or decoded; nothing here downloads.

use std::path::{Path, PathBuf};

use editor_core::transcript::{Transcript, TranscriptSegment, TranscriptWord};
use editor_vision::VisionError;
use editor_vision::manifest::ModelManifest;
use editor_vision::provider::{SpeechTranscript, TranscribeOptions, TranscriptProvider};
use editor_vision::whisper::Whisper;

use crate::ram_cache::MemoryBudget;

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

/// Refuses a model whose resident estimate exceeds the host's inference ceiling.
pub fn check_budget(
    model: &'static ModelManifest,
    budget: &MemoryBudget,
) -> Result<(), VisionError> {
    let needed = model.resident_bytes();
    if needed > budget.inference_bytes {
        return Err(VisionError::OverBudget {
            model: model.id,
            needed_bytes: needed,
            budget_bytes: budget.inference_bytes,
        });
    }
    Ok(())
}

/// Loads the model for a request (installed check, budget check, runtime). Split out so callers can time it.
pub fn load_model(
    req: &TranscriptionRequest,
    budget: &MemoryBudget,
) -> Result<Whisper, VisionError> {
    load_model_with(req, budget, SessionMemory::default())
}

/// [`load_model`] with the sessions' memory settings spelled out (the perf bench compares them).
pub fn load_model_with(
    req: &TranscriptionRequest,
    budget: &MemoryBudget,
    memory: SessionMemory,
) -> Result<Whisper, VisionError> {
    let store = ModelStore::new(&req.models_root);
    store.require(req.model)?;
    check_budget(req.model, budget)?;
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

/// Transcribes `req.media` end to end. `progress(fraction)` returns `false` to cancel.
pub fn transcribe_file(
    req: &TranscriptionRequest,
    budget: &MemoryBudget,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<Transcript, TranscribeError> {
    let mut model = load_model(req, budget)?;
    let samples = decode_speech(&req.media)?;
    let options = TranscribeOptions {
        language: req.language.clone(),
    };
    let speech = model.transcribe(&samples, &options, progress)?;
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
        };
        let mut progressed = false;
        let result = transcribe_file(&req, &MemoryBudget::default(), &mut |_| {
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
    fn a_model_over_the_inference_ceiling_is_refused() {
        let tight = MemoryBudget {
            inference_bytes: WHISPER_BASE.resident_bytes() - 1,
            ..MemoryBudget::default()
        };
        assert!(matches!(
            check_budget(&WHISPER_BASE, &tight),
            Err(VisionError::OverBudget {
                model: "whisper-base",
                ..
            })
        ));
        for host in [
            MemoryBudget::for_host_bytes(Some(8 << 30), None),
            MemoryBudget::for_host_bytes(Some(16 << 30), Some(10 << 30)),
            MemoryBudget::default(),
        ] {
            assert!(check_budget(&WHISPER_BASE, &host).is_ok(), "{host:?}");
        }
    }
}
