//! Real-model check of local transcription. Needs the pinned model files, the pinned ONNX Runtime and a spoken
//! recording, none of which are in git, so it is ignored by default:
//!
//! ```sh
//! EDITOR_VISION_TEST_MODELS=<dir holding whisper-base/> EDITOR_VISION_TEST_RUNTIME=<libonnxruntime> \
//! EDITOR_VISION_TEST_SPEECH=<LibriVox artofwar_01_tzu_64kb.mp3> \
//!   cargo test -p editor-engine --test whisper_model -- --ignored
//! ```

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use editor_engine::ram_cache::MemoryBudget;
use editor_engine::transcript::{
    TranscriptionRequest, WHISPER_BASE, decode_speech, load_model, to_core,
};
use editor_vision::provider::{TranscribeOptions, TranscriptProvider};

fn env(name: &str) -> PathBuf {
    PathBuf::from(std::env::var(name).unwrap_or_else(|_| panic!("set {name}")))
}

#[test]
#[ignore = "needs EDITOR_VISION_TEST_MODELS, EDITOR_VISION_TEST_RUNTIME and EDITOR_VISION_TEST_SPEECH"]
fn whisper_base_transcribes_the_reading_with_timed_words() {
    let req = TranscriptionRequest {
        media: env("EDITOR_VISION_TEST_SPEECH"),
        model: &WHISPER_BASE,
        models_root: env("EDITOR_VISION_TEST_MODELS"),
        runtime: env("EDITOR_VISION_TEST_RUNTIME"),
        language: None,
    };
    let mut model = load_model(&req, &MemoryBudget::default()).unwrap();
    let mut samples = decode_speech(&req.media).unwrap();
    samples.truncate(45 * 16_000);
    let mut last = -1.0f32;
    let speech = model
        .transcribe(&samples, &TranscribeOptions::default(), &mut |p| {
            assert!(p >= last, "progress went back from {last} to {p}");
            last = p;
            true
        })
        .unwrap();
    assert_eq!(speech.language, "en", "language detection");
    let transcript = to_core(speech);
    let words = transcript.words();
    let text = words
        .iter()
        .map(|w| w.text.to_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    // The chapter reads "Laying Plans. ... It is a matter of life and death, a road either to safety or to ruin."
    assert!(text.contains("laying plans"), "{text}");
    assert!(text.contains("matter of life and death"), "{text}");
    assert!(words.len() > 25, "{} words", words.len());
    for pair in words.windows(2) {
        assert!(
            pair[0].start <= pair[0].end && pair[0].end <= pair[1].start + 1e-6,
            "{pair:?}"
        );
    }
    assert!(words.last().is_some_and(|w| w.end <= 45.0 + 1e-6));
    assert!(transcript.sentences().len() >= 3);
}

#[test]
#[ignore = "needs EDITOR_VISION_TEST_MODELS and EDITOR_VISION_TEST_RUNTIME"]
fn cancelling_stops_before_the_first_window() {
    let req = TranscriptionRequest {
        media: PathBuf::new(),
        model: &WHISPER_BASE,
        models_root: env("EDITOR_VISION_TEST_MODELS"),
        runtime: env("EDITOR_VISION_TEST_RUNTIME"),
        language: Some("en".into()),
    };
    let mut model = load_model(&req, &MemoryBudget::default()).unwrap();
    let silence = vec![0.0f32; 16_000 * 5];
    let result = model.transcribe(&silence, &TranscribeOptions::default(), &mut |_| false);
    assert!(matches!(result, Err(editor_vision::VisionError::Cancelled)));
}
