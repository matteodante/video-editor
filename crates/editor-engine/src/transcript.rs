//! Local transcription of a media file: native 16 kHz mono decode, the inference memory ceiling from
//! [`MemoryBudget`], and Whisper over ONNX Runtime from `editor-vision`, returned as an `editor-core` transcript in
//! source-media seconds.
//!
//! Order of checks: model installed, then duration-based pre-decode reservation against [`MemoryBudget`] (one
//! active transcription at a time), then cancellable audio decode, then runtime and model load. A request without
//! the model fails with `ModelMissing` before anything is loaded or decoded; nothing here downloads.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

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

/// Process-wide single-slot transcription memory reservation.
static ACTIVE_TRANSCRIPTION: TranscriptionSlots = TranscriptionSlots::new();

/// Enforces that at most one transcription holds an active reservation against [`MemoryBudget`] at a time.
pub struct TranscriptionSlots {
    active_bytes: Mutex<Option<u64>>,
}

impl Default for TranscriptionSlots {
    fn default() -> Self {
        Self::new()
    }
}

impl TranscriptionSlots {
    pub const fn new() -> Self {
        Self {
            active_bytes: Mutex::new(None),
        }
    }

    /// Bytes currently reserved by an active transcription, or `0` when idle.
    pub fn reserved_bytes(&self) -> u64 {
        let guard = self
            .active_bytes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.unwrap_or(0)
    }

    pub fn is_busy(&self) -> bool {
        let guard = self
            .active_bytes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.is_some()
    }

    /// Acquires the single active transcription slot for `audio_seconds` of audio, rejecting with
    /// [`TranscribeError::Busy`] if another job is already active or [`VisionError::OverBudget`] if the
    /// reservation exceeds `budget.transcription_bytes` (unless `allow_over_budget` is set).
    pub fn try_reserve(
        &self,
        model: &'static ModelManifest,
        budget: &MemoryBudget,
        audio_seconds: f64,
        allow_over_budget: bool,
    ) -> Result<TranscriptionReservation<'_>, TranscribeError> {
        let mut guard = self
            .active_bytes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.is_some() {
            return Err(TranscribeError::Busy);
        }
        let needed = if allow_over_budget {
            model.reservation_bytes(audio_seconds)
        } else {
            check_budget(model, budget, audio_seconds)?
        };
        *guard = Some(needed);
        Ok(TranscriptionReservation {
            slots: self,
            reserved_bytes: needed,
        })
    }
}

/// Active memory reservation held for the lifetime of one transcription job; releases on drop.
pub struct TranscriptionReservation<'a> {
    slots: &'a TranscriptionSlots,
    reserved_bytes: u64,
}

impl TranscriptionReservation<'_> {
    pub fn bytes(&self) -> u64 {
        self.reserved_bytes
    }

    /// Grows the active reservation if actual decoded audio exceeds the pre-decode duration estimate.
    pub fn update(
        &mut self,
        model: &'static ModelManifest,
        budget: &MemoryBudget,
        audio_seconds: f64,
        allow_over_budget: bool,
    ) -> Result<(), TranscribeError> {
        let needed = model.reservation_bytes(audio_seconds);
        if needed <= self.reserved_bytes {
            return Ok(());
        }
        if !allow_over_budget && needed > budget.transcription_bytes {
            return Err(VisionError::OverBudget {
                model: model.id,
                needed_bytes: needed,
                budget_bytes: budget.transcription_bytes,
            }
            .into());
        }
        let mut guard = self
            .slots
            .active_bytes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = Some(needed);
        self.reserved_bytes = needed;
        Ok(())
    }
}

impl Drop for TranscriptionReservation<'_> {
    fn drop(&mut self) {
        let mut guard = self
            .slots
            .active_bytes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = None;
    }
}

/// Bytes currently reserved by the active process-wide transcription job (`0` when idle).
pub fn active_transcription_bytes() -> u64 {
    ACTIVE_TRANSCRIPTION.reserved_bytes()
}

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
    /// Another transcription job already holds the active reservation.
    Busy,
}

impl std::fmt::Display for TranscribeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Vision(e) => e.fmt(f),
            Self::Decode(e) => write!(f, "audio decode failed: {e}"),
            Self::Busy => f.write_str("another transcription is already running"),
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

/// Transcribes `req.media` end to end: checks that the model is installed, probes media duration and holds a
/// single active memory reservation against `budget` (unless `req.allow_over_budget`) BEFORE decoding audio,
/// decodes 16 kHz mono PCM while polling `progress` for cancellation, loads the model, and transcribes.
/// `progress(stage, fraction)` returns `false` to cancel, ending immediately with [`VisionError::Cancelled`].
pub fn transcribe_file(
    req: &TranscriptionRequest,
    budget: &MemoryBudget,
    progress: &mut dyn FnMut(TranscribeStage, f32) -> bool,
) -> Result<Transcript, TranscribeError> {
    transcribe_file_with_slots(req, budget, &ACTIVE_TRANSCRIPTION, progress)
}

/// [`transcribe_file`] parameterized over a [`TranscriptionSlots`] tracker (for isolated concurrency tests).
pub fn transcribe_file_with_slots(
    req: &TranscriptionRequest,
    budget: &MemoryBudget,
    slots: &TranscriptionSlots,
    progress: &mut dyn FnMut(TranscribeStage, f32) -> bool,
) -> Result<Transcript, TranscribeError> {
    ModelStore::new(&req.models_root).require(req.model)?;
    if !progress(TranscribeStage::Decoding, 0.0) {
        return Err(VisionError::Cancelled.into());
    }
    let sample_rate = f64::from(editor_vision::provider::SAMPLE_RATE);
    let (mut reservation, decoded) = editor_media::audio::decode_mono_with(
        &req.media,
        editor_vision::provider::SAMPLE_RATE,
        |duration_seconds| {
            slots.try_reserve(req.model, budget, duration_seconds, req.allow_over_budget)
        },
        |res, fraction, decoded_samples| {
            if !progress(TranscribeStage::Decoding, fraction) {
                return Ok(false);
            }
            res.update(
                req.model,
                budget,
                decoded_samples as f64 / sample_rate,
                req.allow_over_budget,
            )?;
            Ok(true)
        },
        |e| TranscribeError::Decode(format!("{e:?}")),
    )?;
    let Some(samples) = decoded else {
        return Err(VisionError::Cancelled.into());
    };
    let seconds = samples.len() as f64 / sample_rate;
    reservation.update(req.model, budget, seconds, req.allow_over_budget)?;
    if !progress(TranscribeStage::Loading, 0.0) {
        return Err(VisionError::Cancelled.into());
    }
    let mut model = load_model(req)?;
    if !progress(TranscribeStage::Transcribing, 0.0) {
        return Err(VisionError::Cancelled.into());
    }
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
        // The measured peak (1.16 GB) fits the 1.25 GB grant of 16 GB hosts and the 2 GiB one, not 768 MiB.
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

    fn write_test_wav(path: &Path, seconds: usize) {
        let sr = 16_000u32;
        let samples = sr as usize * seconds;
        let data_bytes = (samples * 2) as u32;
        let mut out = Vec::with_capacity(44 + data_bytes as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&sr.to_le_bytes());
        out.extend_from_slice(&(sr * 2).to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        out.resize(44 + data_bytes as usize, 0u8);
        std::fs::write(path, out).expect("write test wav");
    }

    static TEST_MANIFEST: ModelManifest = ModelManifest {
        id: "test-whisper",
        label: "Test Whisper",
        source: "test",
        licence: "MIT",
        files: &[editor_vision::manifest::ModelFile {
            name: "stub.bin",
            url: "https://huggingface.co/test/stub.bin",
            sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
            bytes: 5,
        }],
        peak_bytes: 1_000_000,
    };

    fn installed_test_model(tag: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "editor-transcript-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let model_dir = dir.join(TEST_MANIFEST.id);
        std::fs::create_dir_all(&model_dir).expect("mkdir");
        std::fs::write(model_dir.join("stub.bin"), b"hello").expect("write stub");
        let wav = dir.join("clip.wav");
        write_test_wav(&wav, 3);
        (dir, wav)
    }

    #[test]
    fn budget_check_rejects_before_decoding_any_audio() {
        let (root, wav) = installed_test_model("predecode");
        let slots = TranscriptionSlots::new();
        let req = TranscriptionRequest {
            media: wav,
            model: &TEST_MANIFEST,
            models_root: root.clone(),
            runtime: PathBuf::from("/nonexistent/ort"),
            language: Some("en".into()),
            allow_over_budget: false,
        };
        // Peak (1_000_000) + 3s of 16 kHz f32 (192_000) = 1_192_000 > 1_100_000.
        let tight = MemoryBudget {
            transcription_bytes: 1_100_000,
            ..MemoryBudget::default()
        };
        let mut decode_callbacks = 0usize;
        let err = transcribe_file_with_slots(&req, &tight, &slots, &mut |stage, frac| {
            if stage == TranscribeStage::Decoding && frac > 0.0 {
                decode_callbacks += 1;
            }
            true
        })
        .expect_err("must reject over budget before decoding");
        assert!(matches!(
            err,
            TranscribeError::Vision(VisionError::OverBudget {
                model: "test-whisper",
                needed_bytes,
                budget_bytes: 1_100_000,
            }) if needed_bytes >= 1_192_000
        ));
        assert_eq!(decode_callbacks, 0, "no audio chunks should be decoded");
        assert!(!slots.is_busy(), "slot must stay free after rejection");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn active_reservation_allows_only_one_job_and_releases_on_drop() {
        let slots = TranscriptionSlots::new();
        let budget = MemoryBudget::default();
        let guard = slots
            .try_reserve(&TEST_MANIFEST, &budget, 10.0, false)
            .expect("first reservation succeeds");
        assert!(slots.is_busy());
        assert_eq!(
            slots.reserved_bytes(),
            TEST_MANIFEST.reservation_bytes(10.0)
        );
        assert!(matches!(
            slots.try_reserve(&TEST_MANIFEST, &budget, 1.0, false),
            Err(TranscribeError::Busy)
        ));
        drop(guard);
        assert!(!slots.is_busy());
        assert_eq!(slots.reserved_bytes(), 0);
        assert!(
            slots
                .try_reserve(&TEST_MANIFEST, &budget, 1.0, false)
                .is_ok()
        );
    }

    #[test]
    fn cancelling_during_audio_decode_stops_immediately_and_releases_slot() {
        let (root, wav) = installed_test_model("cancel-decode");
        let slots = TranscriptionSlots::new();
        let req = TranscriptionRequest {
            media: wav,
            model: &TEST_MANIFEST,
            models_root: root.clone(),
            runtime: PathBuf::from("/nonexistent/ort"),
            language: Some("en".into()),
            allow_over_budget: false,
        };
        let budget = MemoryBudget::default();
        let mut saw_loading = false;
        let mut saw_active_reservation = false;
        let mut decode_chunks = 0usize;
        let err = transcribe_file_with_slots(&req, &budget, &slots, &mut |stage, frac| {
            if stage == TranscribeStage::Loading {
                saw_loading = true;
            }
            if stage == TranscribeStage::Decoding && frac > 0.0 {
                decode_chunks += 1;
                saw_active_reservation = slots.reserved_bytes() > 0;
                // Cancel on the very first decoded chunk (well before the 3 s file finishes).
                return false;
            }
            true
        })
        .expect_err("must cancel during decode");
        assert!(matches!(
            err,
            TranscribeError::Vision(VisionError::Cancelled)
        ));
        assert_eq!(
            decode_chunks, 1,
            "decode must stop on first cancelled chunk"
        );
        assert!(
            saw_active_reservation,
            "reservation must be held during decode"
        );
        assert!(!saw_loading, "cancelled decode must not reach Loading");
        assert!(!slots.is_busy(), "slot must be released after cancel");
        let _ = std::fs::remove_dir_all(&root);
    }
}
