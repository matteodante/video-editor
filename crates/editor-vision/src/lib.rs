//! Local inference for the v2 engine.
//!
//! - [`runtime`]: one ONNX Runtime environment per process, loaded from a pinned dylib at run time
//!   (`scripts/fetch-onnxruntime.sh` fetches it; nothing is downloaded at build time).
//! - [`manifest`]: models pinned by URL, size and SHA-256, and the on-disk [`manifest::ModelStore`]. This crate never
//!   opens a socket: a download is a caller-supplied fetch into a `.part` file that the store verifies and renames.
//! - [`provider`] and [`whisper`]: speech to text behind the [`provider::TranscriptProvider`] trait.
//! - [`beat_this`]: beats and bars of a song.
//!
//! The runtime session and model store are model-agnostic so other models (segmentation, matting) share them.

pub mod beat_this;
pub mod manifest;
pub mod provider;
pub mod roto_onnx;
pub mod runtime;
pub mod whisper;

use std::fmt;
use std::path::PathBuf;

#[derive(Debug)]
pub enum VisionError {
    /// The ONNX Runtime dylib is not at the given path.
    RuntimeMissing {
        path: PathBuf,
    },
    /// ONNX Runtime refused to load or run.
    Runtime(String),
    /// A model file is not installed. Transcription never downloads it on its own.
    ModelMissing {
        model: &'static str,
        file: &'static str,
    },
    /// A downloaded file did not match its pinned SHA-256 or size; the `.part` file was removed.
    ChecksumMismatch {
        file: &'static str,
        expected: &'static str,
        actual: String,
    },
    /// Loading the model would exceed the host's inference memory ceiling.
    OverBudget {
        model: &'static str,
        needed_bytes: u64,
        budget_bytes: u64,
    },
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// A model or its metadata does not have the shape this crate expects.
    InvalidModel(String),
    Cancelled,
}

impl fmt::Display for VisionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RuntimeMissing { path } => {
                write!(f, "inference runtime missing: {}", path.display())
            }
            Self::Runtime(msg) => write!(f, "inference runtime error: {msg}"),
            Self::ModelMissing { model, file } => {
                write!(f, "model missing: {model} ({file} is not installed)")
            }
            Self::ChecksumMismatch {
                file,
                expected,
                actual,
            } => write!(
                f,
                "checksum mismatch for {file}: expected sha256 {expected}, got {actual}"
            ),
            Self::OverBudget {
                model,
                needed_bytes,
                budget_bytes,
            } => write!(
                f,
                "model {model} needs {needed_bytes} bytes, over the inference memory budget of {budget_bytes} bytes"
            ),
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Self::InvalidModel(msg) => write!(f, "invalid model: {msg}"),
            Self::Cancelled => f.write_str("cancelled"),
        }
    }
}

impl std::error::Error for VisionError {}

impl VisionError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}

impl From<ort::Error> for VisionError {
    fn from(e: ort::Error) -> Self {
        Self::Runtime(e.to_string())
    }
}

impl From<ort::Error<ort::session::builder::SessionBuilder>> for VisionError {
    fn from(e: ort::Error<ort::session::builder::SessionBuilder>) -> Self {
        Self::Runtime(ort::Error::<()>::from(e).to_string())
    }
}
