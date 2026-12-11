//! Render-graph OpenFX 1.5 image effect node integration & bounded worker supervisor pool.
//!
//! Manages out-of-process `editor-ofx-worker` instances with strict memory and concurrency caps,
//! LRU eviction of idle workers, zero leaked OS handles on drop, per-layer crash isolation
//! (bypassing only the crashed effect while unaffected layers continue rendering), and one-click
//! `reload_instance()`.

use editor_core::property_registry::PropertyRegistry;
use editor_plugins::ofx::params::{OfxParamDescriptor, OfxParamValue};
use editor_plugins::{
    OfxCrashEvent, OfxHostError, OfxInstanceConfig, OfxPropertyBinding, OfxRenderOutcome,
    OfxSlotState, OutOfProcessOfxSlot,
};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

pub use editor_plugins::resolve_ofx_worker_binary;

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

/// Bounded supervisor pool hosting out-of-process OpenFX 1.5 image effects for the render graph.
pub struct OfxPluginPool {
    limits: OfxPoolLimits,
    worker_bin: Option<PathBuf>,
    workers: HashMap<String, PooledWorker>,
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
        self.workers.get(instance_id).map(|w| w.slot.state())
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
            let slot =
                OutOfProcessOfxSlot::spawn(cfg, spec.width, spec.height, self.worker_bin.clone())?;
            self.workers.insert(
                spec.instance_id.clone(),
                PooledWorker {
                    slot,
                    last_used_tick: self.tick,
                },
            );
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
        let Some(entry) = self.workers.get_mut(instance_id) else {
            return Ok(false);
        };
        entry.slot.reload()?;
        self.tick = self.tick.wrapping_add(1);
        entry.last_used_tick = self.tick;
        Ok(true)
    }

    /// Explicitly removes and terminates an OpenFX worker instance, releasing its OS handles.
    pub fn remove_instance(&mut self, instance_id: &str) -> bool {
        self.workers.remove(instance_id).is_some()
    }

    /// Shuts down and drops every pooled worker immediately.
    pub fn clear(&mut self) {
        self.workers.clear();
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
