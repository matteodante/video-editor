//! Render-graph OpenFX 1.5 image effect node integration & bounded worker supervisor pool.
//!
//! Manages out-of-process `editor-ofx-worker` instances with strict memory and concurrency caps,
//! LRU eviction of idle workers, zero leaked OS handles on drop, per-layer crash isolation
//! (bypassing only the crashed effect while unaffected layers continue rendering), and one-click
//! `reload_instance()`.

use editor_core::property_registry::PropertyRegistry;
use editor_plugins::ofx::params::{OfxParamDescriptor, OfxParamValue};
use editor_plugins::{
    CompiledWasmPlugin, OfxCrashEvent, OfxHostError, OfxInstanceConfig, OfxPropertyBinding,
    OfxRenderOutcome, OfxSlotState, OutOfProcessOfxSlot, WasmParamValue, WasmPluginDescriptor,
    WasmPluginError, WasmPluginInstance, WasmRenderOutcome, WasmRuntime, WasmSandboxLimits,
    builtin_gradient_generator_wasm, builtin_tint_gain_wasm, wasm_param_property_id,
};
use editor_types::property::PropertyId;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

pub use editor_plugins::{OfxRenderOutcome as PluginOfxRenderOutcome, resolve_ofx_worker_binary};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Bounded resource caps for [`OfxPluginPool`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OfxPoolLimits {
    /// Maximum live out-of-process OpenFX worker instances kept warm simultaneously.
    pub max_workers: usize,
    /// Soft cap on total mapped shared-memory bytes across all active OpenFX workers.
    pub max_shm_bytes: usize,
}

impl Default for OfxPoolLimits {
    fn default() -> Self {
        Self {
            max_workers: 8,
            // 640 MiB accommodates two concurrent 4K RGBA float32 SHM channels (~266 MiB each)
            // or dozens of HD/preview channels without unbounded memory growth.
            max_shm_bytes: 640 * 1024 * 1024,
        }
    }
}

/// Snapshot of [`OfxPluginPool`] live worker counts and mapped memory usage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OfxPoolStats {
    pub active_workers: usize,
    pub total_shm_bytes: usize,
    pub total_evictions: u64,
    pub total_crashes: u64,
}

/// Render-graph node specification describing one OpenFX 1.5 effect evaluation on a layer frame.
#[derive(Clone, Debug)]
pub struct OfxNodeRenderSpec {
    pub instance_id: String,
    pub layer_id: String,
    pub plugin_id: String,
    pub plugin_name: String,
    pub bundle_path: String,
    pub bypassed: bool,
    pub time: f64,
    pub width: u32,
    pub height: u32,
    pub parameters: BTreeMap<String, OfxParamValue>,
}

struct PooledWorker {
    slot: OutOfProcessOfxSlot,
    last_used_tick: u64,
}

struct FailedSpawn {
    config: OfxInstanceConfig,
    width: u32,
    height: u32,
    crash_count: u32,
    state: OfxSlotState,
}

/// Bounded supervisor pool hosting out-of-process OpenFX 1.5 image effects for the render graph.
pub struct OfxPluginPool {
    limits: OfxPoolLimits,
    worker_bin: Option<PathBuf>,
    workers: HashMap<String, PooledWorker>,
    failed_spawns: HashMap<String, FailedSpawn>,
    crash_log: Vec<OfxCrashEvent>,
    tick: u64,
    total_evictions: u64,
    total_crashes: u64,
}

impl OfxPluginPool {
    pub fn new(limits: OfxPoolLimits, worker_bin: Option<PathBuf>) -> Self {
        Self {
            limits: OfxPoolLimits {
                max_workers: limits.max_workers.max(1),
                max_shm_bytes: limits.max_shm_bytes.max(1024 * 1024),
            },
            worker_bin,
            workers: HashMap::new(),
            failed_spawns: HashMap::new(),
            crash_log: Vec::new(),
            tick: 0,
            total_evictions: 0,
            total_crashes: 0,
        }
    }

    pub fn with_default_limits(worker_bin: Option<PathBuf>) -> Self {
        Self::new(OfxPoolLimits::default(), worker_bin)
    }

    pub fn worker_binary(&self) -> Option<&Path> {
        self.worker_bin.as_deref()
    }

    pub fn stats(&self) -> OfxPoolStats {
        let total_shm_bytes = self.workers.values().map(|w| w.slot.shm_bytes()).sum();
        OfxPoolStats {
            active_workers: self.workers.len(),
            total_shm_bytes,
            total_evictions: self.total_evictions,
            total_crashes: self.total_crashes,
        }
    }

    pub fn instance_state(&self, instance_id: &str) -> Option<&OfxSlotState> {
        self.workers
            .get(instance_id)
            .map(|w| w.slot.state())
            .or_else(|| self.failed_spawns.get(instance_id).map(|f| &f.state))
    }

    pub fn crash_events(&self) -> &[OfxCrashEvent] {
        &self.crash_log
    }

    pub fn drain_crash_events(&mut self) -> Vec<OfxCrashEvent> {
        std::mem::take(&mut self.crash_log)
    }

    /// Evaluates one OpenFX render-graph node over RGBA `f32` pixels.
    ///
    /// - If `spec.bypassed` is true or the instance is currently crashed, copies `input` to `output`
    ///   without spawning or blocking.
    /// - If the worker crashes during render (`SIGSEGV` / access violation / watchdog timeout),
    ///   copies unmodified `input` to `output`, records an [`OfxCrashEvent`], and returns
    ///   [`OfxRenderOutcome::CrashedAndBypassed`] so other layers continue rendering cleanly.
    pub fn apply_effect_rgba_f32(
        &mut self,
        spec: &OfxNodeRenderSpec,
        input: &[f32],
        output: &mut [f32],
    ) -> Result<OfxRenderOutcome, OfxHostError> {
        let expected = (spec.width as usize) * (spec.height as usize) * 4;
        if input.len() < expected || output.len() < expected {
            return Err(OfxHostError::InvalidArgument(format!(
                "RGBA f32 buffer too small for {}x{}",
                spec.width, spec.height
            )));
        }
        if spec.bypassed {
            output[..expected].copy_from_slice(&input[..expected]);
            return Ok(OfxRenderOutcome::Bypassed);
        }

        self.tick = self.tick.wrapping_add(1);
        if let Some(failed) = self.failed_spawns.get(&spec.instance_id) {
            if failed.config.plugin_id == spec.plugin_id
                && failed.config.bundle_path == spec.bundle_path
            {
                output[..expected].copy_from_slice(&input[..expected]);
                return Ok(OfxRenderOutcome::Bypassed);
            }
            self.failed_spawns.remove(&spec.instance_id);
        }

        let needs_spawn = match self.workers.get(&spec.instance_id) {
            Some(existing) => {
                existing.slot.config().plugin_id != spec.plugin_id
                    || existing.slot.config().bundle_path != spec.bundle_path
            }
            None => true,
        };

        if needs_spawn {
            self.workers.remove(&spec.instance_id);
            self.evict_for_capacity(&spec.instance_id, spec.width, spec.height);
            let cfg = OfxInstanceConfig {
                instance_id: spec.instance_id.clone(),
                layer_id: spec.layer_id.clone(),
                plugin_id: spec.plugin_id.clone(),
                plugin_name: spec.plugin_name.clone(),
                bundle_path: spec.bundle_path.clone(),
                bypassed: false,
                parameters: spec.parameters.clone(),
            };
            match OutOfProcessOfxSlot::spawn(
                cfg.clone(),
                spec.width,
                spec.height,
                self.worker_bin.clone(),
            ) {
                Ok(slot) => {
                    self.workers.insert(
                        spec.instance_id.clone(),
                        PooledWorker {
                            slot,
                            last_used_tick: self.tick,
                        },
                    );
                }
                Err(err) => {
                    let reason = err.to_string();
                    let crash_count = 1;
                    self.total_crashes = self.total_crashes.saturating_add(1);
                    self.crash_log.push(OfxCrashEvent {
                        instance_id: spec.instance_id.clone(),
                        layer_id: spec.layer_id.clone(),
                        plugin_id: spec.plugin_id.clone(),
                        plugin_name: spec.plugin_name.clone(),
                        reason: reason.clone(),
                        crash_count,
                        exit_code: None,
                        timestamp_ms: now_ms(),
                    });
                    self.failed_spawns.insert(
                        spec.instance_id.clone(),
                        FailedSpawn {
                            config: cfg,
                            width: spec.width,
                            height: spec.height,
                            crash_count,
                            state: OfxSlotState::Crashed {
                                reason,
                                crash_count,
                            },
                        },
                    );
                    output[..expected].copy_from_slice(&input[..expected]);
                    return Ok(OfxRenderOutcome::CrashedAndBypassed);
                }
            }
        }

        let Some(entry) = self.workers.get_mut(&spec.instance_id) else {
            output[..expected].copy_from_slice(&input[..expected]);
            return Ok(OfxRenderOutcome::Bypassed);
        };
        entry.last_used_tick = self.tick;

        let outcome = entry.slot.render_rgba_f32(
            spec.time,
            spec.width,
            spec.height,
            Some(&spec.parameters),
            input,
            output,
        )?;
        let new_crashes = entry.slot.drain_crash_events();
        if !new_crashes.is_empty() {
            self.total_crashes = self.total_crashes.saturating_add(new_crashes.len() as u64);
            self.crash_log.extend(new_crashes);
        }
        Ok(outcome)
    }

    /// One-click reload of a crashed or active OpenFX plugin instance.
    pub fn reload_instance(&mut self, instance_id: &str) -> Result<bool, OfxHostError> {
        if let Some(entry) = self.workers.get_mut(instance_id) {
            entry.slot.reload()?;
            self.tick = self.tick.wrapping_add(1);
            entry.last_used_tick = self.tick;
            return Ok(true);
        }
        if let Some(mut failed) = self.failed_spawns.remove(instance_id) {
            self.evict_for_capacity(instance_id, failed.width, failed.height);
            match OutOfProcessOfxSlot::spawn(
                failed.config.clone(),
                failed.width,
                failed.height,
                self.worker_bin.clone(),
            ) {
                Ok(slot) => {
                    self.tick = self.tick.wrapping_add(1);
                    self.workers.insert(
                        instance_id.to_owned(),
                        PooledWorker {
                            slot,
                            last_used_tick: self.tick,
                        },
                    );
                    return Ok(true);
                }
                Err(err) => {
                    let reason = err.to_string();
                    failed.crash_count = failed.crash_count.saturating_add(1);
                    failed.state = OfxSlotState::Crashed {
                        reason: reason.clone(),
                        crash_count: failed.crash_count,
                    };
                    self.total_crashes = self.total_crashes.saturating_add(1);
                    self.crash_log.push(OfxCrashEvent {
                        instance_id: failed.config.instance_id.clone(),
                        layer_id: failed.config.layer_id.clone(),
                        plugin_id: failed.config.plugin_id.clone(),
                        plugin_name: failed.config.plugin_name.clone(),
                        reason,
                        crash_count: failed.crash_count,
                        exit_code: None,
                        timestamp_ms: now_ms(),
                    });
                    self.failed_spawns.insert(instance_id.to_owned(), failed);
                    return Err(err);
                }
            }
        }
        Ok(false)
    }

    /// Explicitly removes and terminates an OpenFX worker instance, releasing its OS handles.
    pub fn remove_instance(&mut self, instance_id: &str) -> bool {
        let removed_worker = self.workers.remove(instance_id).is_some();
        let removed_failed = self.failed_spawns.remove(instance_id).is_some();
        removed_worker || removed_failed
    }

    /// Shuts down and drops every pooled worker immediately.
    pub fn clear(&mut self) {
        self.workers.clear();
        self.failed_spawns.clear();
    }

    fn evict_for_capacity(&mut self, keep_key: &str, new_width: u32, new_height: u32) {
        let estimated_new_bytes = (new_width as usize)
            .saturating_mul(new_height as usize)
            .saturating_mul(16)
            .saturating_mul(2);

        while !self.workers.is_empty() {
            let current_bytes: usize = self.workers.values().map(|w| w.slot.shm_bytes()).sum();
            let over_count = self.workers.len() >= self.limits.max_workers;
            let over_bytes =
                current_bytes.saturating_add(estimated_new_bytes) > self.limits.max_shm_bytes;
            if !over_count && !over_bytes {
                break;
            }
            let victim = self
                .workers
                .iter()
                .filter(|(k, _)| k.as_str() != keep_key)
                .min_by_key(|(_, w)| w.last_used_tick)
                .map(|(k, _)| k.clone());
            let Some(victim_key) = victim else {
                break;
            };
            self.workers.remove(&victim_key);
            self.total_evictions = self.total_evictions.saturating_add(1);
        }
    }
}

/// Validates and maps an OpenFX parameter descriptor onto `editor-core`'s [`PropertyRegistry`],
/// guaranteeing canonical `effect:<gpu_effect_type>:<effect_id>:<param_key>` round-trip parity.
pub fn resolve_ofx_property_binding(
    plugin_id: &str,
    effect_id: &str,
    param: &OfxParamDescriptor,
) -> Option<OfxPropertyBinding> {
    let binding = param.property_binding(plugin_id, effect_id)?;
    let parsed = PropertyRegistry::parse_id(&binding.canonical_key)?;
    if parsed != binding.property_id {
        return None;
    }
    Some(binding)
}

// ---------------------------------------------------------------------------
// Sandboxed Wasmtime Effect & Generator RenderGraph Pool
// ---------------------------------------------------------------------------

/// Bounded resource caps for [`WasmPluginPool`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WasmPoolLimits {
    /// Maximum warm pooled Wasmtime instances kept alive simultaneously.
    pub max_instances: usize,
    /// Per-instance sandbox memory and fuel limits.
    pub sandbox: WasmSandboxLimits,
}

impl Default for WasmPoolLimits {
    fn default() -> Self {
        Self {
            max_instances: 16,
            sandbox: WasmSandboxLimits::for_4k(),
        }
    }
}

/// Snapshot of [`WasmPluginPool`] compiled modules, warm instances, and trap counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WasmPoolStats {
    pub registered_modules: usize,
    pub active_instances: usize,
    pub total_memory_bytes: usize,
    pub total_evictions: u64,
    pub total_traps: u64,
}

/// Render-graph node specification describing one sandboxed WASM effect or generator evaluation.
#[derive(Clone, Debug)]
pub struct WasmNodeRenderSpec {
    pub instance_id: String,
    pub plugin_id: String,
    pub bypassed: bool,
    pub time_sec: f32,
    pub width: u32,
    pub height: u32,
    pub parameters: BTreeMap<String, WasmParamValue>,
}

struct PooledWasmInstance {
    plugin_id: String,
    instance: WasmPluginInstance,
    last_used_tick: u64,
    trapped_reason: Option<String>,
}

/// Bounded render-graph supervisor pool hosting sandboxed Wasmtime effect and generator plugins.
///
/// Reuses compiled `wasmtime::Module`s and warm `Store`/`Instance` pairs across frames so
/// per-frame host call overhead stays sub-millisecond while enforcing strict memory and fuel caps.
pub struct WasmPluginPool {
    limits: WasmPoolLimits,
    runtime: WasmRuntime,
    modules: HashMap<String, CompiledWasmPlugin>,
    instances: HashMap<String, PooledWasmInstance>,
    tick: u64,
    total_evictions: u64,
    total_traps: u64,
}

impl WasmPluginPool {
    /// Creates a new [`WasmPluginPool`] pre-loaded with the built-in reference WASM plugins
    /// (`org.editor.wasm.tint_gain` and `org.editor.wasm.gradient`).
    pub fn new(limits: WasmPoolLimits) -> Result<Self, WasmPluginError> {
        let runtime = WasmRuntime::new()?;
        let mut pool = Self {
            limits: WasmPoolLimits {
                max_instances: limits.max_instances.max(1),
                sandbox: limits.sandbox.sanitized(),
            },
            runtime,
            modules: HashMap::new(),
            instances: HashMap::new(),
            tick: 0,
            total_evictions: 0,
            total_traps: 0,
        };
        let _ = pool.register_wasm_bytes(&builtin_tint_gain_wasm(), true);
        let _ = pool.register_wasm_bytes(&builtin_gradient_generator_wasm(), true);
        Ok(pool)
    }

    pub fn with_default_limits() -> Result<Self, WasmPluginError> {
        Self::new(WasmPoolLimits::default())
    }

    /// Validates, compiles, and registers a `.wasm` plugin module in the pool.
    pub fn register_wasm_bytes(
        &mut self,
        wasm_bytes: &[u8],
        builtin: bool,
    ) -> Result<WasmPluginDescriptor, WasmPluginError> {
        let compiled = self
            .runtime
            .compile_plugin(wasm_bytes, self.limits.sandbox, builtin)?;
        let desc = compiled.descriptor().clone();
        let id = desc.manifest.id.clone();
        self.modules.insert(id.clone(), compiled);
        // Drop any stale warm instances bound to an older version of the same plugin id.
        self.instances.retain(|_, entry| entry.plugin_id != id);
        Ok(desc)
    }

    /// Returns descriptors for all registered sandboxed WASM plugins, sorted deterministically by id.
    pub fn list_plugins(&self) -> Vec<WasmPluginDescriptor> {
        let mut list: Vec<WasmPluginDescriptor> = self
            .modules
            .values()
            .map(|m| m.descriptor().clone())
            .collect();
        list.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
        list
    }

    pub fn stats(&self) -> WasmPoolStats {
        let total_memory_bytes = self
            .instances
            .values()
            .map(|e| e.instance.memory_bytes())
            .sum();
        WasmPoolStats {
            registered_modules: self.modules.len(),
            active_instances: self.instances.len(),
            total_memory_bytes,
            total_evictions: self.total_evictions,
            total_traps: self.total_traps,
        }
    }

    /// Evaluates one sandboxed WASM render-graph node over RGBA `f32` pixels.
    ///
    /// - If `spec.bypassed` is true or the instance previously trapped, copies `input` (or zeroes
    ///   for generators) into `output` without executing guest code.
    /// - If the guest traps or exhausts its fuel/memory budget during render, marks the instance
    ///   trapped, copies unmodified `input` to `output`, and returns
    ///   [`WasmRenderOutcome::TrappedAndBypassed`] so the render graph keeps running cleanly.
    pub fn apply_rgba_f32(
        &mut self,
        spec: &WasmNodeRenderSpec,
        input: &[f32],
        output: &mut [f32],
    ) -> Result<WasmRenderOutcome, WasmPluginError> {
        let expected = (spec.width as usize)
            .checked_mul(spec.height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| WasmPluginError::InvalidArgument("frame dimensions overflow".into()))?;
        if output.len() < expected {
            return Err(WasmPluginError::InvalidArgument(format!(
                "RGBA f32 output buffer too small for {}x{}",
                spec.width, spec.height
            )));
        }
        if spec.bypassed {
            copy_or_zero(input, &mut output[..expected]);
            return Ok(WasmRenderOutcome::Bypassed);
        }

        self.tick = self.tick.wrapping_add(1);
        let needs_instantiate = match self.instances.get(&spec.instance_id) {
            Some(existing) => existing.plugin_id != spec.plugin_id,
            None => true,
        };

        if needs_instantiate {
            self.instances.remove(&spec.instance_id);
            self.evict_for_capacity(&spec.instance_id);
            let Some(compiled) = self.modules.get(&spec.plugin_id) else {
                return Err(WasmPluginError::InvalidModule(format!(
                    "WASM plugin `{}` is not registered",
                    spec.plugin_id
                )));
            };
            let instance = compiled.instantiate(Some(self.limits.sandbox))?;
            self.instances.insert(
                spec.instance_id.clone(),
                PooledWasmInstance {
                    plugin_id: spec.plugin_id.clone(),
                    instance,
                    last_used_tick: self.tick,
                    trapped_reason: None,
                },
            );
        }

        let Some(entry) = self.instances.get_mut(&spec.instance_id) else {
            copy_or_zero(input, &mut output[..expected]);
            return Ok(WasmRenderOutcome::Bypassed);
        };
        entry.last_used_tick = self.tick;

        if let Some(reason) = &entry.trapped_reason {
            copy_or_zero(input, &mut output[..expected]);
            return Ok(WasmRenderOutcome::TrappedAndBypassed {
                reason: reason.clone(),
            });
        }

        match entry.instance.render_rgba_f32(
            spec.width,
            spec.height,
            spec.time_sec,
            &spec.parameters,
            input,
            output,
        ) {
            Ok(fuel_consumed) => Ok(WasmRenderOutcome::Rendered { fuel_consumed }),
            Err(err) => {
                let reason = err.to_string();
                entry.trapped_reason = Some(reason.clone());
                self.total_traps = self.total_traps.saturating_add(1);
                copy_or_zero(input, &mut output[..expected]);
                Ok(WasmRenderOutcome::TrappedAndBypassed { reason })
            }
        }
    }

    /// Re-instantiates a trapped or active WASM plugin slot cleanly from its compiled module.
    pub fn reload_instance(&mut self, instance_id: &str) -> Result<bool, WasmPluginError> {
        let Some(plugin_id) = self.instances.get(instance_id).map(|e| e.plugin_id.clone()) else {
            return Ok(false);
        };
        let Some(compiled) = self.modules.get(&plugin_id) else {
            return Ok(false);
        };
        let fresh = compiled.instantiate(Some(self.limits.sandbox))?;
        self.tick = self.tick.wrapping_add(1);
        self.instances.insert(
            instance_id.to_owned(),
            PooledWasmInstance {
                plugin_id,
                instance: fresh,
                last_used_tick: self.tick,
                trapped_reason: None,
            },
        );
        Ok(true)
    }

    pub fn remove_instance(&mut self, instance_id: &str) -> bool {
        self.instances.remove(instance_id).is_some()
    }

    pub fn clear(&mut self) {
        self.instances.clear();
    }

    fn evict_for_capacity(&mut self, keep_key: &str) {
        while self.instances.len() >= self.limits.max_instances {
            let victim = self
                .instances
                .iter()
                .filter(|(k, _)| k.as_str() != keep_key)
                .min_by_key(|(_, e)| e.last_used_tick)
                .map(|(k, _)| k.clone());
            let Some(victim_key) = victim else {
                break;
            };
            self.instances.remove(&victim_key);
            self.total_evictions = self.total_evictions.saturating_add(1);
        }
    }
}

fn copy_or_zero(input: &[f32], output: &mut [f32]) {
    if input.len() >= output.len() {
        output.copy_from_slice(&input[..output.len()]);
    } else {
        output.fill(0.0);
    }
}

/// Validates and maps a WASM plugin parameter onto `editor-core`'s [`PropertyRegistry`],
/// guaranteeing canonical `effect:wasm.<plugin_id>:<effect_id>:<param_name>` round-trip parity.
pub fn resolve_wasm_property_binding(
    plugin_id: &str,
    effect_id: &str,
    param_name: &str,
) -> Option<(PropertyId, String)> {
    let property_id = wasm_param_property_id(plugin_id, effect_id, param_name)?;
    let canonical_key = format!(
        "effect:{}:{effect_id}:{param_name}",
        editor_plugins::wasm_effect_type_key(plugin_id)
    );
    let parsed = PropertyRegistry::parse_id(&canonical_key)?;
    if parsed != property_id {
        return None;
    }
    Some((property_id, canonical_key))
}

/// Returns true when an effect `kind` represents an OpenFX 1.5 plugin effect (`ofx.<pluginId>`).
pub fn is_ofx_effect_kind(kind: &str) -> bool {
    kind.starts_with("ofx.")
}

/// Returns true when an effect `kind` represents a sandboxed Wasmtime plugin effect (`wasm.<pluginId>`).
pub fn is_wasm_effect_kind(kind: &str) -> bool {
    kind.starts_with("wasm.")
}

/// Builds an [`OfxNodeRenderSpec`] from a timeline [`editor_core::effects::Effect`].
pub fn build_ofx_spec_from_effect(
    layer_id: &str,
    effect: &editor_core::effects::Effect,
    time_sec: f64,
    size: (u32, u32),
) -> OfxNodeRenderSpec {
    use editor_core::effects::Param;
    let plugin_id = match effect.params.get("pluginId") {
        Some(Param::Text(s)) if !s.is_empty() => s.clone(),
        _ => effect
            .kind
            .strip_prefix("ofx.")
            .unwrap_or(&effect.kind)
            .to_owned(),
    };
    let plugin_name = match effect.params.get("pluginName") {
        Some(Param::Text(s)) if !s.is_empty() => s.clone(),
        _ => plugin_id.clone(),
    };
    let bundle_path = match effect.params.get("bundlePath") {
        Some(Param::Text(s)) => s.clone(),
        _ => String::new(),
    };
    let bypassed = matches!(effect.params.get("bypassed"), Some(Param::Bool(true)))
        || matches!(effect.params.get("enabled"), Some(Param::Bool(false)));
    let mut parameters = BTreeMap::new();
    for (k, v) in &effect.params {
        if matches!(
            k.as_str(),
            "pluginId" | "pluginName" | "bundlePath" | "bypassed" | "enabled"
        ) {
            continue;
        }
        let val = match v {
            Param::Number(n) => OfxParamValue::Double(*n),
            Param::Bool(b) => OfxParamValue::Boolean(*b),
            Param::Text(s) => {
                if let Ok(rgba) = serde_json::from_str::<[f64; 4]>(s) {
                    OfxParamValue::Rgba(rgba)
                } else if let Ok(rgb) = serde_json::from_str::<[f64; 3]>(s) {
                    OfxParamValue::Rgb(rgb)
                } else if let Ok(p2) = serde_json::from_str::<[f64; 2]>(s) {
                    OfxParamValue::Double2D(p2)
                } else {
                    OfxParamValue::String(s.clone())
                }
            }
        };
        parameters.insert(k.clone(), val);
    }
    OfxNodeRenderSpec {
        instance_id: format!("{layer_id}:{}", effect.id),
        layer_id: layer_id.to_owned(),
        plugin_id,
        plugin_name,
        bundle_path,
        bypassed,
        time: time_sec,
        width: size.0.max(1),
        height: size.1.max(1),
        parameters,
    }
}

/// Builds a [`WasmNodeRenderSpec`] from a timeline [`editor_core::effects::Effect`].
pub fn build_wasm_spec_from_effect(
    layer_id: &str,
    effect: &editor_core::effects::Effect,
    time_sec: f64,
    size: (u32, u32),
) -> WasmNodeRenderSpec {
    use editor_core::effects::Param;
    let plugin_id = match effect.params.get("pluginId") {
        Some(Param::Text(s)) if !s.is_empty() => s.clone(),
        _ => effect
            .kind
            .strip_prefix("wasm.")
            .unwrap_or(&effect.kind)
            .to_owned(),
    };
    let bypassed = matches!(effect.params.get("bypassed"), Some(Param::Bool(true)))
        || matches!(effect.params.get("enabled"), Some(Param::Bool(false)));
    let mut parameters = BTreeMap::new();
    for (k, v) in &effect.params {
        if matches!(
            k.as_str(),
            "pluginId" | "pluginName" | "wasmPath" | "bypassed" | "enabled"
        ) {
            continue;
        }
        let val = match v {
            Param::Number(n) => WasmParamValue::Float(*n as f32),
            Param::Bool(b) => WasmParamValue::Bool(*b),
            Param::Text(s) => {
                if let Ok(rgba) = serde_json::from_str::<[f32; 4]>(s) {
                    WasmParamValue::Color(rgba)
                } else if let Ok(rgb) = serde_json::from_str::<[f32; 3]>(s) {
                    WasmParamValue::Color([rgb[0], rgb[1], rgb[2], 1.0])
                } else {
                    continue;
                }
            }
        };
        parameters.insert(k.clone(), val);
    }
    WasmNodeRenderSpec {
        instance_id: format!("{layer_id}:{}", effect.id),
        plugin_id,
        bypassed,
        time_sec: time_sec as f32,
        width: size.0.max(1),
        height: size.1.max(1),
        parameters,
    }
}

struct SharedPluginPools {
    ofx: Arc<Mutex<OfxPluginPool>>,
    wasm: Arc<Mutex<Option<WasmPluginPool>>>,
}

fn shared_plugin_pools() -> &'static SharedPluginPools {
    static SHARED_PLUGIN_POOLS: OnceLock<SharedPluginPools> = OnceLock::new();
    SHARED_PLUGIN_POOLS.get_or_init(|| SharedPluginPools {
        ofx: Arc::new(Mutex::new(OfxPluginPool::with_default_limits(
            resolve_ofx_worker_binary(None).ok(),
        ))),
        wasm: Arc::new(Mutex::new(WasmPluginPool::with_default_limits().ok())),
    })
}

/// Returns the process-wide shared [`OfxPluginPool`] handle used across live playback, export,
/// CLI/MCP rendering, and the N-API plugin bridge (`ofxCrashEvents`, `reloadOfxPlugin`).
pub fn shared_ofx_plugin_pool() -> Arc<Mutex<OfxPluginPool>> {
    Arc::clone(&shared_plugin_pools().ofx)
}

/// Returns the process-wide shared [`WasmPluginPool`] handle used across live playback, export,
/// CLI/MCP rendering, and the N-API plugin bridge (`validateWasmPlugin`, `listWasmPlugins`).
pub fn shared_wasm_plugin_pool() -> Arc<Mutex<Option<WasmPluginPool>>> {
    Arc::clone(&shared_plugin_pools().wasm)
}

#[cfg(test)]
mod wasm_pool_tests {
    use super::*;
    use editor_plugins::{BUILTIN_WASM_GRADIENT_ID, BUILTIN_WASM_TINT_GAIN_ID};

    #[test]
    fn wasm_plugin_pool_renders_effect_and_generator_and_binds_property_registry() {
        let mut pool = WasmPluginPool::with_default_limits().expect("wasm pool");
        let plugins = pool.list_plugins();
        assert!(
            plugins
                .iter()
                .any(|p| p.manifest.id == BUILTIN_WASM_TINT_GAIN_ID)
        );
        assert!(
            plugins
                .iter()
                .any(|p| p.manifest.id == BUILTIN_WASM_GRADIENT_ID)
        );

        let (pid, key) = resolve_wasm_property_binding(BUILTIN_WASM_TINT_GAIN_ID, "fx-w1", "gain")
            .expect("canonical PropertyId");
        assert_eq!(key, "effect:wasm.org.editor.wasm.tint_gain:fx-w1:gain");
        assert_eq!(PropertyRegistry::parse_id(&key), Some(pid));

        let input = vec![0.2_f32, 0.4, 0.6, 1.0, 0.5, 0.5, 0.5, 1.0];
        let mut output = vec![0.0_f32; input.len()];
        let mut params = BTreeMap::new();
        params.insert("gain".into(), WasmParamValue::Float(2.0));
        let spec = WasmNodeRenderSpec {
            instance_id: "node-1".into(),
            plugin_id: BUILTIN_WASM_TINT_GAIN_ID.into(),
            bypassed: false,
            time_sec: 0.0,
            width: 2,
            height: 1,
            parameters: params,
        };
        let outcome = pool
            .apply_rgba_f32(&spec, &input, &mut output)
            .expect("apply wasm effect");
        assert!(
            matches!(outcome, WasmRenderOutcome::Rendered { fuel_consumed } if fuel_consumed > 0)
        );
        assert!((output[0] - 0.4).abs() < 1e-5);
        assert!((output[1] - 0.8).abs() < 1e-5);
        assert!((output[3] - 1.0).abs() < 1e-5);

        let gen_spec = WasmNodeRenderSpec {
            instance_id: "node-gen".into(),
            plugin_id: BUILTIN_WASM_GRADIENT_ID.into(),
            bypassed: false,
            time_sec: 0.0,
            width: 2,
            height: 1,
            parameters: BTreeMap::new(),
        };
        let mut gen_out = vec![0.0_f32; 8];
        let gen_outcome = pool
            .apply_rgba_f32(&gen_spec, &[], &mut gen_out)
            .expect("apply wasm generator");
        assert!(matches!(gen_outcome, WasmRenderOutcome::Rendered { .. }));
        assert!((gen_out[3] - 1.0).abs() < 1e-5);
    }

    #[test]
    fn ofx_spawn_failure_records_crash_and_bypasses_without_aborting_frame() {
        let mut pool = OfxPluginPool::with_default_limits(Some(PathBuf::from(
            "/nonexistent/missing-editor-ofx-worker",
        )));
        let spec = OfxNodeRenderSpec {
            instance_id: "layer-1:fx-missing".into(),
            layer_id: "layer-1".into(),
            plugin_id: "org.example.missing".into(),
            plugin_name: "Missing Plugin".into(),
            bundle_path: "/nonexistent/missing.ofx.bundle".into(),
            bypassed: false,
            time: 0.0,
            width: 2,
            height: 1,
            parameters: BTreeMap::new(),
        };
        let input = vec![0.1_f32, 0.2, 0.3, 1.0, 0.4, 0.5, 0.6, 1.0];
        let mut output = vec![0.0_f32; input.len()];

        // First call records a crash event and returns CrashedAndBypassed with untouched pixels.
        let outcome = pool
            .apply_effect_rgba_f32(&spec, &input, &mut output)
            .expect("spawn failure must bypass instead of returning Err");
        assert_eq!(outcome, OfxRenderOutcome::CrashedAndBypassed);
        assert_eq!(output, input);
        assert_eq!(pool.stats().total_crashes, 1);
        assert!(matches!(
            pool.instance_state("layer-1:fx-missing"),
            Some(OfxSlotState::Crashed { crash_count: 1, .. })
        ));
        let events = pool.drain_crash_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].instance_id, "layer-1:fx-missing");
        assert_eq!(events[0].plugin_id, "org.example.missing");

        // Subsequent frames stay bypassed without spamming duplicate crash events.
        let mut output2 = vec![0.0_f32; input.len()];
        let outcome2 = pool
            .apply_effect_rgba_f32(&spec, &input, &mut output2)
            .expect("subsequent frame stays bypassed");
        assert_eq!(outcome2, OfxRenderOutcome::Bypassed);
        assert_eq!(output2, input);
        assert!(pool.crash_events().is_empty());
    }
}
