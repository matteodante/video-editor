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

/// How a session holds memory. The default turns off ONNX Runtime's CPU arena, which grows in powers of two and never
/// hands memory back, and memory patterns, which pre-plan buffers for one input shape while the decoder's inputs grow
/// by a token every step. On the 300 s gate workload (CPU device policy) the peak is about
/// 1.17 GB, mostly session state at load: prepacked weights, constant-folding outputs and the initializers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionMemory {
    /// ONNX Runtime's CPU arena allocator.
    pub arena: bool,
    /// Buffers planned ahead from the first run's shapes.
    pub memory_pattern: bool,
    /// A packed copy of the weights for faster matrix products.
    pub prepacking: bool,
    /// All graph optimizations (level 3) rather than the basic ones (level 1).
    pub full_optimization: bool,
    /// Intra-op threads per session in place of the caller's count.
    pub intra_threads: Option<usize>,
}

impl Default for SessionMemory {
    fn default() -> Self {
        Self {
            arena: false,
            memory_pattern: false,
            prepacking: true,
            full_optimization: true,
            intra_threads: None,
        }
    }
}

/// Opens a CPU session on `model`. The runtime must be initialised first.
pub fn open_session(
    model: &Path,
    intra_threads: usize,
    memory: SessionMemory,
) -> Result<Session, VisionError> {
    let env = ENVIRONMENT.get().ok_or_else(|| {
        VisionError::Runtime("ONNX Runtime is not initialised (call init_runtime first)".into())
    })?;
    let cpu = ort::ep::CPU::default()
        .with_arena_allocator(memory.arena)
        .build()
        .error_on_failure();
    let session = Session::builder(env)?
        .with_optimization_level(if memory.full_optimization {
            GraphOptimizationLevel::Level3
        } else {
            GraphOptimizationLevel::Level1
        })?
        .with_intra_threads(memory.intra_threads.unwrap_or(intra_threads).max(1))?
        // ort's builder defaults to the MaxEfficiency device policy, which on macOS hands the graph to CoreML; its
        // Predict buffers held about 1.9 GB of a 3.5 GB peak. Keep inference on the CPU EP configured below.
        .with_auto_device(ort::session::builder::AutoDevicePolicy::PreferCPU)?
        .with_memory_pattern(memory.memory_pattern)?
        .with_prepacking(memory.prepacking)?
        .with_execution_providers([cpu])?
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
