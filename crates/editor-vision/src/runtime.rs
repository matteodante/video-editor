//! One ONNX Runtime environment per process, loaded from a pinned dylib.
//!
//! The dylib comes from `scripts/fetch-onnxruntime.sh` (version and SHA-256 pinned there) and is shipped next to the
//! app. Telemetry is turned off. Sessions run on the CPU execution provider.

use std::path::Path;
use std::sync::{Mutex, OnceLock};

use ort::environment::Environment;
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;

use crate::VisionError;

/// ONNX Runtime release this crate is built against (`ort` 2.0.0-rc.15 targets the 1.31 C API).
pub const ONNXRUNTIME_VERSION: &str = "1.31.1";

static ENVIRONMENT: OnceLock<Environment> = OnceLock::new();
static INIT: Mutex<()> = Mutex::new(());

/// Loads ONNX Runtime from `dylib` once per process. Later calls return `Ok` without reloading.
pub fn init_runtime(dylib: &Path) -> Result<(), VisionError> {
    let _guard = INIT
        .lock()
        .map_err(|_| VisionError::Runtime("init lock poisoned".into()))?;
    if ENVIRONMENT.get().is_some() {
        return Ok(());
    }
    if !dylib.is_file() {
        return Err(VisionError::RuntimeMissing {
            path: dylib.to_path_buf(),
        });
    }
    let env = ort::init_from(dylib)
        .map_err(|e| VisionError::Runtime(e.to_string()))?
        .with_name("editor-vision")
        .with_telemetry(false)
        .build()?;
    let _ = ENVIRONMENT.set(env);
    Ok(())
}

pub fn runtime_ready() -> bool {
    ENVIRONMENT.get().is_some()
}

/// Opens a CPU session on `model`. The runtime must be initialised first.
pub fn open_session(model: &Path, intra_threads: usize) -> Result<Session, VisionError> {
    let env = ENVIRONMENT.get().ok_or_else(|| {
        VisionError::Runtime("ONNX Runtime is not initialised (call init_runtime first)".into())
    })?;
    let session = Session::builder(env)?
        .with_optimization_level(GraphOptimizationLevel::Level3)?
        .with_intra_threads(intra_threads.max(1))?
        .commit_from_file(model)?;
    Ok(session)
}

/// Threads for one inference session: the performance cores, leaving the engine's playback threads room.
pub fn default_intra_threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 8)
}
