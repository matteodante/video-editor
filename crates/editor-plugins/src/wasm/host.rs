//! Safe Wasmtime sandboxed effect & generator plugin host.
//!
//! - **Zero capabilities**: rejects any module declaring host imports before instantiation.
//! - **Memory cap**: enforces `StoreLimitsBuilder` + [`ResourceLimiter`] ceiling on both initial
//!   memory declarations and runtime `memory.grow` instructions.
//! - **Fuel cap**: enables `Config::consume_fuel(true)` and sets an explicit per-frame fuel budget
//!   so infinite loops trap deterministically with [`WasmPluginError::FuelExhausted`].
//! - **Low overhead**: compiles each `wasmtime::Module` once and reuses a warm pooled `Store`,
//!   `Instance`, `Memory`, and `TypedFunc` handle across frames.

use crate::wasm::abi::{
    DEFAULT_HOST_SCRATCH_BASE, MAX_MANIFEST_BYTES, MAX_WASM_MODULE_BYTES, WASM_PAGE_BYTES,
    WasmParamValue, WasmPluginDescriptor, WasmPluginError, WasmPluginManifest,
    WasmSandboxGuarantees, WasmSandboxLimits,
};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;
use wasmtime::{
    Config, Engine, Instance, Memory, Module, OptLevel, ResourceLimiter, Store, StoreLimits,
    StoreLimitsBuilder, Trap, TypedFunc,
};

const MANIFEST_PROBE_FUEL: u64 = 1_000_000;

struct WasmStoreState {
    limiter: SandboxResourceLimiter,
}

struct SandboxResourceLimiter {
    inner: StoreLimits,
    max_memory_bytes: usize,
    last_denied_bytes: Option<usize>,
}

impl SandboxResourceLimiter {
    fn new(limits: WasmSandboxLimits) -> Self {
        let inner = StoreLimitsBuilder::new()
            .memory_size(limits.max_memory_bytes)
            .table_elements(limits.max_table_elements)
            .instances(limits.max_instances)
            .memories(1)
            .build();
        Self {
            inner,
            max_memory_bytes: limits.max_memory_bytes,
            last_denied_bytes: None,
        }
    }

    fn take_denied_bytes(&mut self) -> Option<usize> {
        self.last_denied_bytes.take()
    }
}

impl ResourceLimiter for SandboxResourceLimiter {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        if desired > self.max_memory_bytes {
            self.last_denied_bytes = Some(desired);
            return Ok(false);
        }
        let allowed = self.inner.memory_growing(current, desired, maximum)?;
        if !allowed {
            self.last_denied_bytes = Some(desired);
        }
        Ok(allowed)
    }

    fn table_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        self.inner.table_growing(current, desired, maximum)
    }
}

/// Computes lowercase hex SHA-256 of raw `.wasm` plugin bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Reusable Wasmtime compilation engine configured for deterministic sandboxed execution.
pub struct WasmRuntime {
    engine: Engine,
}

impl WasmRuntime {
    /// Creates a new Cranelift-backed Wasmtime engine with fuel metering enabled (the `threads`,
    /// `async`, `cache`, and `component-model` crate features are disabled at compile time).
    pub fn new() -> Result<Self, WasmPluginError> {
        let mut config = Config::new();
        config.consume_fuel(true);
        config.cranelift_opt_level(OptLevel::Speed);
        let engine = Engine::new(&config)
            .map_err(|e| WasmPluginError::InvalidModule(format!("init wasmtime engine: {e}")))?;
        Ok(Self { engine })
    }

    /// Validates, compiles, and probes the manifest of a `.wasm` plugin binary under `limits`.
    pub fn compile_plugin(
        &self,
        wasm_bytes: &[u8],
        limits: WasmSandboxLimits,
        builtin: bool,
    ) -> Result<CompiledWasmPlugin, WasmPluginError> {
        if wasm_bytes.is_empty() {
            return Err(WasmPluginError::InvalidModule("empty WASM payload".into()));
        }
        if wasm_bytes.len() > MAX_WASM_MODULE_BYTES {
            return Err(WasmPluginError::InvalidModule(format!(
                "WASM module size {} exceeds cap {} bytes",
                wasm_bytes.len(),
                MAX_WASM_MODULE_BYTES
            )));
        }
        let limits = limits.sanitized();
        let module = Module::new(&self.engine, wasm_bytes)
            .map_err(|e| WasmPluginError::InvalidModule(e.to_string()))?;

        // Strict sandbox invariant: ZERO host imports allowed (no WASI, no fs, no net, no env).
        if let Some(import) = module.imports().next() {
            return Err(WasmPluginError::ForbiddenImport {
                module: import.module().to_owned(),
                name: import.name().to_owned(),
            });
        }

        // Probe required exports & manifest using a throwaway bounded store.
        let (manifest, scratch_base) = probe_manifest(&self.engine, &module, limits)?;
        let descriptor = WasmPluginDescriptor {
            manifest,
            sha256: sha256_hex(wasm_bytes),
            byte_len: wasm_bytes.len(),
            sandbox: WasmSandboxGuarantees {
                zero_filesystem: true,
                zero_network: true,
                zero_imports: true,
                max_memory_bytes: limits.max_memory_bytes,
                max_fuel_per_frame: limits.max_fuel_per_frame,
            },
            builtin,
        };
        Ok(CompiledWasmPlugin {
            engine: self.engine.clone(),
            module,
            descriptor,
            limits,
            scratch_base,
        })
    }
}

/// Validates a `.wasm` binary in memory and returns its sandboxed [`WasmPluginDescriptor`].
pub fn validate_wasm_plugin_bytes(
    wasm_bytes: &[u8],
    limits: WasmSandboxLimits,
    builtin: bool,
) -> Result<WasmPluginDescriptor, WasmPluginError> {
    let runtime = WasmRuntime::new()?;
    let compiled = runtime.compile_plugin(wasm_bytes, limits, builtin)?;
    Ok(compiled.descriptor)
}

/// Reads and validates a `.wasm` plugin file from disk, returning its [`WasmPluginDescriptor`].
pub fn validate_wasm_plugin_file(
    path: &Path,
    limits: WasmSandboxLimits,
) -> Result<WasmPluginDescriptor, WasmPluginError> {
    let bytes =
        std::fs::read(path).map_err(|e| WasmPluginError::Io(format!("{}: {e}", path.display())))?;
    validate_wasm_plugin_bytes(&bytes, limits, false)
}

fn new_bounded_store(engine: &Engine, limits: WasmSandboxLimits) -> Store<WasmStoreState> {
    let mut store = Store::new(
        engine,
        WasmStoreState {
            limiter: SandboxResourceLimiter::new(limits),
        },
    );
    store.limiter(|state| &mut state.limiter);
    store
}

fn classify_trap(
    err: &wasmtime::Error,
    store: &mut Store<WasmStoreState>,
    limits: WasmSandboxLimits,
) -> WasmPluginError {
    if let Some(requested_bytes) = store.data_mut().limiter.take_denied_bytes() {
        return WasmPluginError::MemoryLimitExceeded {
            requested_bytes,
            limit_bytes: limits.max_memory_bytes,
        };
    }
    if let Some(trap) = err.downcast_ref::<Trap>() {
        if *trap == Trap::OutOfFuel {
            return WasmPluginError::FuelExhausted {
                fuel_limit: limits.max_fuel_per_frame,
            };
        }
        return WasmPluginError::GuestTrap(trap.to_string());
    }
    let msg = err.to_string();
    if msg.contains("memory minimum size")
        || msg.contains("exceeds memory limit")
        || msg.contains("resource limit")
    {
        return WasmPluginError::MemoryLimitExceeded {
            requested_bytes: limits.max_memory_bytes.saturating_add(WASM_PAGE_BYTES),
            limit_bytes: limits.max_memory_bytes,
        };
    }
    WasmPluginError::GuestTrap(msg)
}

fn probe_manifest(
    engine: &Engine,
    module: &Module,
    limits: WasmSandboxLimits,
) -> Result<(WasmPluginManifest, usize), WasmPluginError> {
    let mut store = new_bounded_store(engine, limits);
    store
        .set_fuel(MANIFEST_PROBE_FUEL)
        .map_err(|e| WasmPluginError::InvalidModule(format!("set fuel: {e}")))?;

    let instance = Instance::new(&mut store, module, &[])
        .map_err(|e| classify_trap(&e, &mut store, limits))?;

    let memory = instance
        .get_memory(&mut store, "memory")
        .ok_or_else(|| WasmPluginError::MissingExport("memory".into()))?;
    let ptr_fn = instance
        .get_typed_func::<(), i32>(&mut store, "effect_manifest_ptr")
        .map_err(|_| WasmPluginError::MissingExport("effect_manifest_ptr() -> i32".into()))?;
    let len_fn = instance
        .get_typed_func::<(), i32>(&mut store, "effect_manifest_len")
        .map_err(|_| WasmPluginError::MissingExport("effect_manifest_len() -> i32".into()))?;
    let _render_fn = instance
        .get_typed_func::<(i32, i32, f32, i32, i32, i32), i32>(&mut store, "render_frame")
        .map_err(|_| {
            WasmPluginError::MissingExport(
                "render_frame(i32, i32, f32, i32, i32, i32) -> i32".into(),
            )
        })?;

    let ptr = ptr_fn
        .call(&mut store, ())
        .map_err(|e| classify_trap(&e, &mut store, limits))?;
    let len = len_fn
        .call(&mut store, ())
        .map_err(|e| classify_trap(&e, &mut store, limits))?;

    if ptr < 0 || len <= 0 || (len as usize) > MAX_MANIFEST_BYTES {
        return Err(WasmPluginError::InvalidManifest(format!(
            "manifest pointer/length ({ptr}, {len}) out of allowed bounds"
        )));
    }
    let start = ptr as usize;
    let end = start
        .checked_add(len as usize)
        .ok_or_else(|| WasmPluginError::InvalidManifest("manifest slice overflow".into()))?;
    let mem_bytes = memory.data(&store);
    if end > mem_bytes.len() {
        return Err(WasmPluginError::InvalidManifest(format!(
            "manifest range {start}..{end} exceeds guest memory size {}",
            mem_bytes.len()
        )));
    }
    let text = std::str::from_utf8(&mem_bytes[start..end])
        .map_err(|e| WasmPluginError::InvalidManifest(format!("manifest UTF-8: {e}")))?;
    let manifest: WasmPluginManifest = serde_json::from_str(text)
        .map_err(|e| WasmPluginError::InvalidManifest(format!("manifest JSON: {e}")))?;
    manifest.validate()?;

    let aligned_end = align16(end);
    let scratch_base = aligned_end.max(DEFAULT_HOST_SCRATCH_BASE);
    Ok((manifest, scratch_base))
}

fn align16(n: usize) -> usize {
    (n + 15) & !15
}

/// Pre-compiled, validated WASM plugin module ready to instantiate into warm pooled slots.
#[derive(Clone)]
pub struct CompiledWasmPlugin {
    engine: Engine,
    module: Module,
    descriptor: WasmPluginDescriptor,
    limits: WasmSandboxLimits,
    scratch_base: usize,
}

impl CompiledWasmPlugin {
    pub fn descriptor(&self) -> &WasmPluginDescriptor {
        &self.descriptor
    }

    pub fn limits(&self) -> WasmSandboxLimits {
        self.limits
    }

    /// Instantiates one warm pooled plugin slot bound to `limits` (defaults to the compiled limits
    /// if `override_limits` is `None`).
    pub fn instantiate(
        &self,
        override_limits: Option<WasmSandboxLimits>,
    ) -> Result<WasmPluginInstance, WasmPluginError> {
        let limits = override_limits.unwrap_or(self.limits).sanitized();
        let mut store = new_bounded_store(&self.engine, limits);
        store
            .set_fuel(MANIFEST_PROBE_FUEL)
            .map_err(|e| WasmPluginError::InvalidModule(format!("set fuel: {e}")))?;

        let instance = Instance::new(&mut store, &self.module, &[])
            .map_err(|e| classify_trap(&e, &mut store, limits))?;
        let memory = instance
            .get_memory(&mut store, "memory")
            .ok_or_else(|| WasmPluginError::MissingExport("memory".into()))?;
        let render_fn = instance
            .get_typed_func::<(i32, i32, f32, i32, i32, i32), i32>(&mut store, "render_frame")
            .map_err(|_| WasmPluginError::MissingExport("render_frame".into()))?;

        Ok(WasmPluginInstance {
            store,
            memory,
            render_fn,
            descriptor: self.descriptor.clone(),
            limits,
            scratch_base: self.scratch_base,
            packed_params: Vec::with_capacity(self.descriptor.manifest.packed_params_byte_len()),
            healthy: true,
        })
    }
}

/// Warm pooled Wasmtime plugin instance reused across frames for sub-millisecond call overhead.
pub struct WasmPluginInstance {
    store: Store<WasmStoreState>,
    memory: Memory,
    render_fn: TypedFunc<(i32, i32, f32, i32, i32, i32), i32>,
    descriptor: WasmPluginDescriptor,
    limits: WasmSandboxLimits,
    scratch_base: usize,
    packed_params: Vec<u8>,
    healthy: bool,
}

impl WasmPluginInstance {
    pub fn descriptor(&self) -> &WasmPluginDescriptor {
        &self.descriptor
    }

    pub fn is_healthy(&self) -> bool {
        self.healthy
    }

    pub fn memory_bytes(&self) -> usize {
        self.memory.data_size(&self.store)
    }

    /// Computes `(params_ptr, params_len, rgba_ptr, rgba_bytes)` and ensures guest linear memory
    /// covers the full buffer without exceeding [`WasmSandboxLimits::max_memory_bytes`].
    pub fn prepare_frame_layout(
        &mut self,
        width: u32,
        height: u32,
        params: &BTreeMap<String, WasmParamValue>,
    ) -> Result<(usize, usize, usize, usize), WasmPluginError> {
        if width == 0 || height == 0 {
            return Err(WasmPluginError::InvalidArgument(format!(
                "frame dimensions must be positive, got {width}x{height}"
            )));
        }
        let pixel_count = (width as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| WasmPluginError::InvalidArgument("frame pixel count overflow".into()))?;
        let rgba_bytes = pixel_count
            .checked_mul(16)
            .ok_or_else(|| WasmPluginError::InvalidArgument("frame byte size overflow".into()))?;

        crate::wasm::abi::pack_params_f32(
            &self.descriptor.manifest,
            params,
            &mut self.packed_params,
        );
        let params_ptr = self.scratch_base;
        let params_len = self.packed_params.len();
        let rgba_ptr = align16(
            params_ptr
                .checked_add(params_len)
                .ok_or_else(|| WasmPluginError::InvalidArgument("params range overflow".into()))?,
        );
        let required_end = rgba_ptr.checked_add(rgba_bytes).ok_or_else(|| {
            WasmPluginError::InvalidArgument("guest memory layout overflow".into())
        })?;

        if required_end > i32::MAX as usize {
            return Err(WasmPluginError::MemoryLimitExceeded {
                requested_bytes: required_end,
                limit_bytes: self.limits.max_memory_bytes,
            });
        }
        if required_end > self.limits.max_memory_bytes {
            return Err(WasmPluginError::MemoryLimitExceeded {
                requested_bytes: required_end,
                limit_bytes: self.limits.max_memory_bytes,
            });
        }

        let current_bytes = self.memory.data_size(&self.store);
        if required_end > current_bytes {
            let needed = required_end - current_bytes;
            let delta_pages = needed.div_ceil(WASM_PAGE_BYTES) as u64;
            if let Err(err) = self.memory.grow(&mut self.store, delta_pages) {
                return Err(classify_trap(&err, &mut self.store, self.limits));
            }
        }

        if params_len > 0 {
            let mem = self.memory.data_mut(&mut self.store);
            mem[params_ptr..params_ptr + params_len].copy_from_slice(&self.packed_params);
        }

        Ok((params_ptr, params_len, rgba_ptr, rgba_bytes))
    }

    /// Invokes `render_frame` directly on the guest linear memory buffer already prepared at
    /// `rgba_ptr` (zero extra host-side pixel copy).
    pub fn invoke_in_place(
        &mut self,
        width: u32,
        height: u32,
        time_sec: f32,
        params_ptr: usize,
        params_len: usize,
        rgba_ptr: usize,
    ) -> Result<u64, WasmPluginError> {
        self.store.data_mut().limiter.take_denied_bytes();
        self.store
            .set_fuel(self.limits.max_fuel_per_frame)
            .map_err(|e| WasmPluginError::GuestTrap(format!("refill fuel: {e}")))?;

        let rc = match self.render_fn.call(
            &mut self.store,
            (
                width as i32,
                height as i32,
                time_sec,
                params_ptr as i32,
                params_len as i32,
                rgba_ptr as i32,
            ),
        ) {
            Ok(rc) => rc,
            Err(err) => {
                self.healthy = false;
                return Err(classify_trap(&err, &mut self.store, self.limits));
            }
        };

        if let Some(requested_bytes) = self.store.data_mut().limiter.take_denied_bytes() {
            self.healthy = false;
            return Err(WasmPluginError::MemoryLimitExceeded {
                requested_bytes,
                limit_bytes: self.limits.max_memory_bytes,
            });
        }
        if rc != 0 {
            return Err(WasmPluginError::GuestReturnedError(rc));
        }

        let remaining = self.store.get_fuel().unwrap_or(0);
        let consumed = self.limits.max_fuel_per_frame.saturating_sub(remaining);
        Ok(consumed)
    }

    /// Direct immutable byte view of the prepared guest RGBA `f32` framebuffer (zero-copy GPU
    /// upload seam).
    pub fn guest_rgba_bytes(&self, rgba_ptr: usize, rgba_bytes: usize) -> Option<&[u8]> {
        let end = rgba_ptr.checked_add(rgba_bytes)?;
        self.memory.data(&self.store).get(rgba_ptr..end)
    }

    /// Direct mutable byte view of the prepared guest RGBA `f32` framebuffer (zero-copy write
    /// seam).
    pub fn guest_rgba_bytes_mut(
        &mut self,
        rgba_ptr: usize,
        rgba_bytes: usize,
    ) -> Option<&mut [u8]> {
        let end = rgba_ptr.checked_add(rgba_bytes)?;
        self.memory.data_mut(&mut self.store).get_mut(rgba_ptr..end)
    }

    /// Runs an effect or generator plugin over a host RGBA `f32` pixel slice (`width * height * 4`
    /// floats).
    ///
    /// For `Effect` plugins, copies `input` into guest linear memory before calling `render_frame`;
    /// for `Generator` plugins, `input` may be empty (`&[]`). Writes the resulting RGBA `f32`
    /// pixels into `output` and returns fuel consumed.
    pub fn render_rgba_f32(
        &mut self,
        width: u32,
        height: u32,
        time_sec: f32,
        params: &BTreeMap<String, WasmParamValue>,
        input: &[f32],
        output: &mut [f32],
    ) -> Result<u64, WasmPluginError> {
        let expected_floats = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| WasmPluginError::InvalidArgument("frame float count overflow".into()))?;
        if output.len() < expected_floats {
            return Err(WasmPluginError::InvalidArgument(format!(
                "output RGBA f32 buffer too small: {} < {expected_floats}",
                output.len()
            )));
        }
        let is_effect = self.descriptor.manifest.kind == crate::wasm::abi::WasmPluginKind::Effect;
        if is_effect && input.len() < expected_floats {
            return Err(WasmPluginError::InvalidArgument(format!(
                "input RGBA f32 buffer too small: {} < {expected_floats}",
                input.len()
            )));
        }

        let (params_ptr, params_len, rgba_ptr, rgba_bytes) =
            self.prepare_frame_layout(width, height, params)?;

        if is_effect {
            let dst = self
                .guest_rgba_bytes_mut(rgba_ptr, rgba_bytes)
                .ok_or_else(|| {
                    WasmPluginError::GuestTrap("guest RGBA buffer out of bounds".into())
                })?;
            for (chunk, &val) in dst
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(input[..expected_floats].iter())
            {
                *chunk = val.to_le_bytes();
            }
        }

        let consumed =
            self.invoke_in_place(width, height, time_sec, params_ptr, params_len, rgba_ptr)?;

        let src = self.guest_rgba_bytes(rgba_ptr, rgba_bytes).ok_or_else(|| {
            WasmPluginError::GuestTrap("guest RGBA readback out of bounds".into())
        })?;
        for (dst_val, chunk) in output[..expected_floats]
            .iter_mut()
            .zip(src.as_chunks::<4>().0.iter())
        {
            *dst_val = f32::from_le_bytes(*chunk);
        }

        Ok(consumed)
    }
}
