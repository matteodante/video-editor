//! Speech to text behind one trait, so another backend can replace Whisper over ONNX Runtime without touching callers.

use serde::Serialize;

use crate::VisionError;

/// Mono 16 kHz samples, the only input a provider accepts.
pub const SAMPLE_RATE: u32 = 16_000;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TranscribeOptions {
    /// ISO 639-1 code (`"en"`), or `None` to detect the language from the first 30 s.
    pub language: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechWord {
    pub text: String,
    /// Seconds from the start of the samples.
    pub start: f64,
    pub end: f64,
    /// Mean probability of the word's tokens as decoded.
    pub confidence: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechSegment {
    pub text: String,
    pub start: f64,
    pub end: f64,
    pub words: Vec<SpeechWord>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechTranscript {
    pub language: String,
    pub segments: Vec<SpeechSegment>,
    /// Stretches where the audio itself is silent (no voice energy), in seconds from the start of the samples,
    /// whatever the words say: a pause is cut only where the audio is quiet, never on a gap the decoder left
    /// in speech it missed.
    pub silences: Vec<SpeechSpan>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct SpeechSpan {
    pub start: f64,
    pub end: f64,
}

/// `progress(fraction)` returns `false` to cancel; the provider then stops with [`VisionError::Cancelled`].
pub trait TranscriptProvider {
    fn transcribe(
        &mut self,
        samples: &[f32],
        options: &TranscribeOptions,
        progress: &mut dyn FnMut(f32) -> bool,
    ) -> Result<SpeechTranscript, VisionError>;
}
