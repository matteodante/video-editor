//! Sandboxed WebAssembly effect and generator plugin ABI (`abiVersion = 1`).
//!
//! ## Guest Contract
//! Every valid plugin `.wasm` module MUST:
//! 1. Declare **zero imports** (no WASI, no filesystem, no sockets, no environment, no clocks).
//! 2. Export linear memory as `memory`.
//! 3. Export `effect_manifest_ptr() -> i32` and `effect_manifest_len() -> i32` pointing to a UTF-8
//!    JSON [`WasmPluginManifest`] inside guest linear memory.
//! 4. Export `render_frame(width: i32, height: i32, time_sec: f32, params_ptr: i32, params_len: i32, rgba_ptr: i32) -> i32`.
//!    - `rgba_ptr` points to `width * height * 4` little-endian `f32` linear RGBA pixels.
//!    - Effects read and transform pixels in-place; generators write linear RGBA `f32` pixels.
//!    - `params_ptr` points to `params_len` bytes of packed little-endian `f32` parameter values
//!      in the exact order declared by `manifest.parameters` (`float`/`int`/`bool` = 1 `f32`,
//!      `color` = 4 `f32` RGBA channels).
//!    - Returns `0` on success or a non-zero plugin-defined error code.

use editor_types::property::PropertyId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

/// Current binary ABI version supported by the host.
pub const WASM_ABI_VERSION: u32 = 1;
/// Size of one WebAssembly linear memory page (64 KiB).
pub const WASM_PAGE_BYTES: usize = 65_536;
/// Default strict linear-memory ceiling per sandboxed plugin instance (64 MiB).
pub const DEFAULT_MAX_MEMORY_BYTES: usize = 64 * 1024 * 1024;
/// Linear-memory ceiling for 4K RGBA float32 frames (~126.6 MiB framebuffer + headroom).
pub const MAX_4K_MEMORY_BYTES: usize = 256 * 1024 * 1024;
/// Default Wasmtime fuel budget per frame invocation (covers 1080p pixel loops while terminating
/// infinite loops in milliseconds).
pub const DEFAULT_MAX_FUEL_PER_FRAME: u64 = 100_000_000;
/// Maximum allowed UTF-8 manifest JSON size in bytes.
pub const MAX_MANIFEST_BYTES: usize = 64 * 1024;
/// Maximum accepted `.wasm` module binary size (16 MiB).
pub const MAX_WASM_MODULE_BYTES: usize = 16 * 1024 * 1024;
/// Default byte offset in guest memory where the host places scratch params & RGBA frame buffers
/// (page 0 stays reserved for static manifest data and guest shadow stack).
pub const DEFAULT_HOST_SCRATCH_BASE: usize = WASM_PAGE_BYTES;

/// Whether a WASM plugin processes existing pixels (`Effect`) or synthesizes new imagery (`Generator`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WasmPluginKind {
    Effect,
    Generator,
}

/// Typed parameter kinds supported by the WASM effect ABI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WasmParamType {
    Float,
    Int,
    Bool,
    Color,
}

impl WasmParamType {
    /// Number of packed `f32` lanes written into the guest `params_ptr` buffer for this parameter.
    pub fn f32_lanes(self) -> usize {
        match self {
            Self::Float | Self::Int | Self::Bool => 1,
            Self::Color => 4,
        }
    }
}

/// Concrete runtime value for a WASM plugin parameter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum WasmParamValue {
    Float(f32),
    Int(i32),
    Bool(bool),
    Color([f32; 4]),
}

impl WasmParamValue {
    pub fn write_packed_le(&self, out: &mut Vec<u8>) {
        match *self {
            Self::Float(v) => out.extend_from_slice(&sanitize_f32(v).to_le_bytes()),
            Self::Int(v) => out.extend_from_slice(&(v as f32).to_le_bytes()),
            Self::Bool(v) => {
                out.extend_from_slice(&(if v { 1.0_f32 } else { 0.0_f32 }).to_le_bytes())
            }
            Self::Color(rgba) => {
                for ch in rgba {
                    out.extend_from_slice(&sanitize_f32(ch).to_le_bytes());
                }
            }
        }
    }
}

fn sanitize_f32(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

fn default_true() -> bool {
    true
}

/// Parameter descriptor declared in a WASM plugin's JSON manifest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WasmParamDescriptor {
    pub name: String,
    pub label: String,
    pub param_type: WasmParamType,
    pub default_value: WasmParamValue,
    #[serde(default)]
    pub min: Option<f32>,
    #[serde(default)]
    pub max: Option<f32>,
    #[serde(default)]
    pub step: Option<f32>,
    #[serde(default = "default_true")]
    pub animatable: bool,
}

/// Self-describing metadata exported by every WASM effect or generator plugin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WasmPluginManifest {
    pub abi_version: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    pub kind: WasmPluginKind,
    #[serde(default)]
    pub parameters: Vec<WasmParamDescriptor>,
}

impl WasmPluginManifest {
    /// Validates structural invariants of the decoded manifest.
    pub fn validate(&self) -> Result<(), WasmPluginError> {
        if self.abi_version != WASM_ABI_VERSION {
            return Err(WasmPluginError::InvalidManifest(format!(
                "unsupported abiVersion {} (expected {WASM_ABI_VERSION})",
                self.abi_version
            )));
        }
        if self.id.trim().is_empty() || self.id.contains(':') {
            return Err(WasmPluginError::InvalidManifest(
                "manifest id must be non-empty and must not contain `:`".into(),
            ));
        }
        if self.name.trim().is_empty() {
            return Err(WasmPluginError::InvalidManifest(
                "manifest name must be non-empty".into(),
            ));
        }
        for param in &self.parameters {
            if param.name.trim().is_empty() || param.name.contains(':') {
                return Err(WasmPluginError::InvalidManifest(format!(
                    "parameter name {:?} must be non-empty and must not contain `:`",
                    param.name
                )));
            }
            let type_ok = matches!(
                (param.param_type, &param.default_value),
                (WasmParamType::Float, WasmParamValue::Float(_))
                    | (WasmParamType::Int, WasmParamValue::Int(_))
                    | (WasmParamType::Bool, WasmParamValue::Bool(_))
                    | (WasmParamType::Color, WasmParamValue::Color(_))
            );
            if !type_ok {
                return Err(WasmPluginError::InvalidManifest(format!(
                    "parameter `{}` default value does not match paramType {:?}",
                    param.name, param.param_type
                )));
            }
        }
        Ok(())
    }

    /// Total byte length of the packed little-endian `f32` parameter payload.
    pub fn packed_params_byte_len(&self) -> usize {
        self.parameters
            .iter()
            .map(|p| p.param_type.f32_lanes() * 4)
            .sum()
    }
}

/// Resource limits enforced on every Wasmtime `Store` running a plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WasmSandboxLimits {
    /// Maximum linear memory a plugin instance may allocate or grow to (bytes).
    pub max_memory_bytes: usize,
    /// Maximum Wasmtime instruction fuel granted per `render_frame` invocation.
    pub max_fuel_per_frame: u64,
    /// Maximum table elements permitted inside the guest.
    pub max_table_elements: usize,
    /// Maximum Wasmtime instances inside one store.
    pub max_instances: usize,
}

impl Default for WasmSandboxLimits {
    fn default() -> Self {
        Self {
            max_memory_bytes: DEFAULT_MAX_MEMORY_BYTES,
            max_fuel_per_frame: DEFAULT_MAX_FUEL_PER_FRAME,
            max_table_elements: 1024,
            max_instances: 1,
        }
    }
}

impl WasmSandboxLimits {
    /// Preset sized for 4K RGBA float32 framebuffers (~127 MiB) with headroom while preserving
    /// strict upper bounds on memory and instruction fuel (~1B ops covers full 8.3M-pixel 4K loops).
    pub fn for_4k() -> Self {
        Self {
            max_memory_bytes: MAX_4K_MEMORY_BYTES,
            max_fuel_per_frame: 1_000_000_000,
            ..Self::default()
        }
    }

    /// Returns a copy with `max_memory_bytes` clamped to at least 1 page and at most
    /// [`MAX_4K_MEMORY_BYTES`].
    pub fn sanitized(self) -> Self {
        Self {
            max_memory_bytes: self
                .max_memory_bytes
                .clamp(WASM_PAGE_BYTES, MAX_4K_MEMORY_BYTES),
            max_fuel_per_frame: self.max_fuel_per_frame.max(1_000),
            max_table_elements: self.max_table_elements.clamp(16, 4096),
            max_instances: self.max_instances.clamp(1, 4),
        }
    }
}

/// Human- and UI-inspectable sandbox guarantees proven during plugin validation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WasmSandboxGuarantees {
    pub zero_filesystem: bool,
    pub zero_network: bool,
    pub zero_imports: bool,
    pub max_memory_bytes: usize,
    pub max_fuel_per_frame: u64,
}

/// Validated metadata and cryptographic fingerprint for a sandboxed WASM plugin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WasmPluginDescriptor {
    pub manifest: WasmPluginManifest,
    pub sha256: String,
    pub byte_len: usize,
    pub sandbox: WasmSandboxGuarantees,
    pub builtin: bool,
}

/// Outcome of one sandboxed WASM frame render call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "camelCase")]
pub enum WasmRenderOutcome {
    Rendered { fuel_consumed: u64 },
    Bypassed,
    TrappedAndBypassed { reason: String },
}

/// Structured errors returned by the Wasmtime sandbox validator and host runtime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WasmPluginError {
    InvalidModule(String),
    ForbiddenImport {
        module: String,
        name: String,
    },
    MissingExport(String),
    InvalidManifest(String),
    MemoryLimitExceeded {
        requested_bytes: usize,
        limit_bytes: usize,
    },
    FuelExhausted {
        fuel_limit: u64,
    },
    GuestTrap(String),
    GuestReturnedError(i32),
    InvalidArgument(String),
    Io(String),
}

impl fmt::Display for WasmPluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidModule(msg) => write!(f, "invalid WASM plugin module: {msg}"),
            Self::ForbiddenImport { module, name } => write!(
                f,
                "WASM plugin sandbox rejected forbidden import `{module}::{name}` (zero host imports allowed)"
            ),
            Self::MissingExport(name) => {
                write!(f, "WASM plugin missing required export `{name}`")
            }
            Self::InvalidManifest(msg) => write!(f, "invalid WASM plugin manifest: {msg}"),
            Self::MemoryLimitExceeded {
                requested_bytes,
                limit_bytes,
            } => write!(
                f,
                "WASM plugin memory limit exceeded: requested {requested_bytes} bytes, cap is {limit_bytes} bytes"
            ),
            Self::FuelExhausted { fuel_limit } => write!(
                f,
                "WASM plugin exceeded per-frame fuel budget ({fuel_limit} instructions) and was terminated"
            ),
            Self::GuestTrap(msg) => write!(f, "WASM plugin trapped: {msg}"),
            Self::GuestReturnedError(code) => {
                write!(f, "WASM plugin render_frame returned error code {code}")
            }
            Self::InvalidArgument(msg) => write!(f, "invalid WASM render argument: {msg}"),
            Self::Io(msg) => write!(f, "WASM plugin I/O error: {msg}"),
        }
    }
}

impl std::error::Error for WasmPluginError {}

/// Canonical effect type key prefix used in `PropertyId::Effect` (`wasm.<plugin_id>`).
pub fn wasm_effect_type_key(plugin_id: &str) -> String {
    format!("wasm.{plugin_id}")
}

/// Builds a canonical `PropertyId::Effect` binding for one WASM plugin parameter.
pub fn wasm_param_property_id(
    plugin_id: &str,
    effect_id: &str,
    param_name: &str,
) -> Option<PropertyId> {
    if plugin_id.is_empty()
        || effect_id.is_empty()
        || param_name.is_empty()
        || plugin_id.contains(':')
        || effect_id.contains(':')
        || param_name.contains(':')
    {
        return None;
    }
    Some(PropertyId::Effect {
        gpu_effect_type: wasm_effect_type_key(plugin_id),
        effect_id: effect_id.to_owned(),
        param_key: param_name.to_owned(),
    })
}

/// Packs parameter values into the ABI v1 little-endian `f32` buffer matching `manifest.parameters`.
pub fn pack_params_f32(
    manifest: &WasmPluginManifest,
    overrides: &BTreeMap<String, WasmParamValue>,
    out: &mut Vec<u8>,
) {
    out.clear();
    out.reserve(manifest.packed_params_byte_len());
    for desc in &manifest.parameters {
        let val = overrides
            .get(&desc.name)
            .filter(|v| {
                matches!(
                    (desc.param_type, v),
                    (WasmParamType::Float, WasmParamValue::Float(_))
                        | (WasmParamType::Int, WasmParamValue::Int(_))
                        | (WasmParamType::Bool, WasmParamValue::Bool(_))
                        | (WasmParamType::Color, WasmParamValue::Color(_))
                )
            })
            .unwrap_or(&desc.default_value);
        val.write_packed_le(out);
    }
}
