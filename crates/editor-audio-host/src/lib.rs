#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

//! Out-of-process, crash-isolated audio plugin host for CLAP (MIT), Steinberg VST3 >= 3.8.0 (MIT),
//! and macOS AudioUnit (system frameworks).
//!
//! Architecture:
//! - [`ffi`]: Minimal scoped `unsafe` ABI loaders for CLAP, VST3 >= 3.8.0, AudioUnit, dynamic
//!   libraries, and OS shared-memory / signaling primitives.
//! - [`ipc`]: Lock-free shared-memory stereo audio channel (`BLOCK_FRAMES = 512`, max 2048 frames)
//!   with adaptive spin + OS event signaling and watchdog timeout.
//! - [`worker`]: Isolated subprocess engine (`editor-audio-worker`) hosting third-party plugins and
//!   deterministic built-in test plugins (`builtin.gain`, `builtin.delay_gain`, `builtin.crasher`).
//! - [`host`]: Host-side process supervisor that detects crashes (`SIGSEGV` / access violation /
//!   abnormal exit), cleanly bypasses crashed slots without interrupting unaffected tracks, emits
//!   structured [`PluginCrashEvent`]s, and supports one-click reload.
//! - [`pdc`]: Automatic per-bus Plugin Delay Compensation DAG solver and pre-allocated zero-alloc
//!   stereo sample delay lines.
//! - [`platform`]: Native Win32 `HWND` and macOS Cocoa `NSView` plugin editor window coordinator.
//! - [`scanner`]: Cross-platform CLAP/VST3/AU plugin scanner with optional crash-isolated probe.

pub mod ffi;
pub mod host;
pub mod ipc;
pub mod pdc;
pub mod platform;
pub mod scanner;
pub mod worker;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

/// Default real-time audio processing block size in stereo frames (matches `editor-engine`).
pub const BLOCK_FRAMES: usize = 512;
/// Maximum stereo frames transferable in a single shared-memory IPC round trip.
pub const MAX_IPC_FRAMES: usize = 2048;
/// Standard internal mix sample rate in Hz.
pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;

/// Supported audio plugin formats (strictly permissive / system-framework ABIs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PluginFormat {
    Clap,
    Vst3,
    AudioUnit,
    BuiltinTest,
}

impl PluginFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Clap => "clap",
            Self::Vst3 => "vst3",
            Self::AudioUnit => "audioUnit",
            Self::BuiltinTest => "builtinTest",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "clap" => Some(Self::Clap),
            "vst3" => Some(Self::Vst3),
            "au" | "audiounit" | "audio_unit" | "audio-unit" => Some(Self::AudioUnit),
            "builtin" | "builtintest" | "builtin_test" | "builtin-test" => Some(Self::BuiltinTest),
            _ => None,
        }
    }
}

/// Metadata for an automatable plugin parameter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginParamInfo {
    pub id: u32,
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub default_value: f64,
    #[serde(default)]
    pub unit: String,
    #[serde(default = "default_true")]
    pub automatable: bool,
}

fn default_true() -> bool {
    true
}

/// Static descriptor produced by scanning a CLAP, VST3, AU, or built-in test plugin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginDescriptor {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub version: String,
    pub format: PluginFormat,
    pub path: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub has_gui: bool,
    #[serde(default)]
    pub initial_latency_samples: u32,
    #[serde(default)]
    pub parameters: Vec<PluginParamInfo>,
}

/// Runtime lifecycle state of an instantiated plugin insert slot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum PluginSlotState {
    Ready,
    Bypassed,
    Crashed { reason: String, crash_count: u32 },
    Unloaded,
}

/// Structured crash notification emitted whenever an out-of-process plugin worker crashes or stalls.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginCrashEvent {
    pub strip_id: String,
    pub slot_id: String,
    pub plugin_id: String,
    pub plugin_name: String,
    pub format: PluginFormat,
    pub reason: String,
    pub crash_count: u32,
    pub exit_code: Option<i32>,
    pub timestamp_ms: u64,
}

/// Configuration for launching a plugin insert instance inside an isolated worker process.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInstanceConfig {
    pub strip_id: String,
    pub slot_id: String,
    pub plugin_id: String,
    pub plugin_name: String,
    pub format: PluginFormat,
    pub path: String,
    #[serde(default)]
    pub bypassed: bool,
    #[serde(default)]
    pub initial_latency_samples: u32,
    #[serde(default)]
    pub parameters: BTreeMap<u32, f64>,
}

/// Native OS parent window handle passed from the Electron main process for plugin GUI embedding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "platform", content = "handle", rename_all = "camelCase")]
pub enum NativeWindowHandle {
    Win32Hwnd(u64),
    CocoaNsView(u64),
}

/// Geometry of an embedded native plugin editor window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginWindowBounds {
    pub width: u32,
    pub height: u32,
    pub resizable: bool,
}

impl Default for PluginWindowBounds {
    fn default() -> Self {
        Self {
            width: 800,
            height: 520,
            resizable: true,
        }
    }
}

/// Errors produced by scanning, IPC, worker supervision, or native plugin GUI hosting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginHostError {
    NotFound(String),
    InvalidPlugin(String),
    UnsupportedPlatform(String),
    Ipc(String),
    WorkerSpawn(String),
    WorkerCrashed {
        reason: String,
        exit_code: Option<i32>,
    },
    WatchdogTimeout {
        timeout_ms: u64,
    },
    Gui(String),
}

impl fmt::Display for PluginHostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(msg) => write!(f, "plugin not found: {msg}"),
            Self::InvalidPlugin(msg) => write!(f, "invalid plugin: {msg}"),
            Self::UnsupportedPlatform(msg) => write!(f, "unsupported platform: {msg}"),
            Self::Ipc(msg) => write!(f, "plugin IPC error: {msg}"),
            Self::WorkerSpawn(msg) => write!(f, "plugin worker spawn error: {msg}"),
            Self::WorkerCrashed { reason, exit_code } => match exit_code {
                Some(code) => write!(f, "plugin worker crashed (exit {code}): {reason}"),
                None => write!(f, "plugin worker crashed: {reason}"),
            },
            Self::WatchdogTimeout { timeout_ms } => {
                write!(f, "plugin worker timed out after {timeout_ms} ms")
            }
            Self::Gui(msg) => write!(f, "plugin GUI error: {msg}"),
        }
    }
}

impl std::error::Error for PluginHostError {}
