#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

//! Crash-isolated out-of-process OpenFX 1.5 image effect host (`editor-plugins`).
//!
//! All third-party `.ofx` binary loading and `OfxImageEffectActionRender` execution happen inside
//! the isolated `editor-ofx-worker` child process connected via a shared-memory RGBA float32
//! frame channel. Any OS crash (`SIGSEGV` / access violation / abort) or watchdog stall is
//! contained to the worker: the host returns the unmodified input frame, records an
//! [`OfxCrashEvent`], and offers one-click reload.

pub mod ofx;
pub mod wasm;

use crate::ofx::params::{OfxParamDescriptor, OfxParamValue};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

pub use crate::wasm::{
    BUILTIN_WASM_GRADIENT_ID, BUILTIN_WASM_NOOP_BENCH_ID, BUILTIN_WASM_TINT_GAIN_ID,
    CompiledWasmPlugin, DEFAULT_MAX_FUEL_PER_FRAME, DEFAULT_MAX_MEMORY_BYTES, MAX_4K_MEMORY_BYTES,
    WASM_ABI_VERSION, WasmParamDescriptor, WasmParamType, WasmParamValue, WasmPluginDescriptor,
    WasmPluginError, WasmPluginInstance, WasmPluginKind, WasmPluginManifest, WasmRenderOutcome,
    WasmRuntime, WasmSandboxGuarantees, WasmSandboxLimits, builtin_gradient_generator_wasm,
    builtin_noop_bench_wasm, builtin_tint_gain_wasm, builtin_wasm_descriptors, pack_params_f32,
    sha256_hex, validate_wasm_plugin_bytes, validate_wasm_plugin_file, wasm_effect_type_key,
    wasm_param_property_id,
};

pub use crate::ofx::ffi::host_impl::{
    BUILTIN_OFX_CRASHER_ID, BUILTIN_OFX_GAIN_ID, LiveOfxPlugin, builtin_ofx_descriptors,
};
pub use crate::ofx::host::{OfxRenderOutcome, OutOfProcessOfxSlot, resolve_ofx_worker_binary};
pub use crate::ofx::params::{
    OfxParamType, OfxPropertyBinding, ofx_effect_type_key, ofx_param_key,
};
pub use crate::ofx::scanner::{
    OfxScanReport, default_ofx_search_paths, discover_ofx_binaries, probe_ofx_binary_in_process,
    probe_ofx_binary_out_of_process, resolve_bundle_binaries, scan_ofx_plugins,
};

/// Errors produced by the OpenFX 1.5 host, scanner, or shared-memory frame channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OfxHostError {
    InvalidArgument(String),
    InvalidPlugin(String),
    Ipc(String),
    WorkerSpawn(String),
    WorkerCrashed {
        reason: String,
        exit_code: Option<i32>,
    },
    WatchdogTimeout {
        timeout_ms: u64,
    },
    ActionFailed {
        action: String,
        status: i32,
    },
}

impl fmt::Display for OfxHostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidArgument(msg) => write!(f, "invalid OpenFX argument: {msg}"),
            Self::InvalidPlugin(msg) => write!(f, "invalid OpenFX plugin: {msg}"),
            Self::Ipc(msg) => write!(f, "OpenFX IPC error: {msg}"),
            Self::WorkerSpawn(msg) => write!(f, "failed to spawn OpenFX worker: {msg}"),
            Self::WorkerCrashed { reason, exit_code } => match exit_code {
                Some(code) => write!(f, "OpenFX worker crashed (exit {code}): {reason}"),
                None => write!(f, "OpenFX worker crashed: {reason}"),
            },
            Self::WatchdogTimeout { timeout_ms } => {
                write!(f, "OpenFX worker timed out after {timeout_ms} ms")
            }
            Self::ActionFailed { action, status } => {
                write!(f, "OpenFX action `{action}` failed with status {status}")
            }
        }
    }
}

impl std::error::Error for OfxHostError {}

/// OpenFX 1.5 GPU acceleration properties advertised by a plugin (`ofxGPURender.h`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfxGpuSupport {
    pub metal: bool,
    pub cuda: bool,
    pub opencl: bool,
    pub opengl: bool,
}

/// Discovered OpenFX 1.5 image effect descriptor and auto-generated parameter catalog.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfxPluginDescriptor {
    pub id: String,
    pub name: String,
    pub grouping: String,
    pub description: String,
    pub version: String,
    pub api_version: i32,
    pub bundle_path: String,
    pub supported_contexts: Vec<String>,
    pub gpu: OfxGpuSupport,
    pub parameters: Vec<OfxParamDescriptor>,
    pub builtin: bool,
}

/// Runtime health state of an out-of-process OpenFX plugin slot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum OfxSlotState {
    Unloaded,
    Ready,
    Bypassed,
    Crashed { reason: String, crash_count: u32 },
}

/// Structured crash telemetry emitted whenever an OpenFX worker dies or stalls.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfxCrashEvent {
    pub instance_id: String,
    pub layer_id: String,
    pub plugin_id: String,
    pub plugin_name: String,
    pub reason: String,
    pub crash_count: u32,
    pub exit_code: Option<i32>,
    pub timestamp_ms: u64,
}

/// Configuration used to spawn and restore an out-of-process OpenFX plugin instance.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfxInstanceConfig {
    pub instance_id: String,
    pub layer_id: String,
    pub plugin_id: String,
    pub plugin_name: String,
    pub bundle_path: String,
    pub bypassed: bool,
    pub parameters: BTreeMap<String, OfxParamValue>,
}
