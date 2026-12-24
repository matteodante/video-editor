pub mod cache;
pub mod executor;
mod layer_inputs;
mod matte;
pub mod multicam;
pub mod particles;
pub mod plugins;
mod precomp;
pub mod scene3d;
mod scene3d_assets;
mod scene3d_cache;
mod scene3d_color;
mod scene3d_layers;
mod scene3d_motion;
mod styles;
pub mod warp;

pub use cache::{RenderGraphDiagnostics, TwoTierNodeCache};
pub use executor::{execute_scene, execute_scene_with_passes, media_fingerprints_from_paths};
pub use particles::{
    ParticleLayerInput, ParticlePass, SceneParticleEmitter, build_sim_uniforms,
    collect_scene_particle_emitters, has_scene_particle_emitters,
};
pub use plugins::{
    OfxNodeRenderSpec, OfxPluginPool, OfxPoolLimits, OfxPoolStats, PluginOfxRenderOutcome,
    WasmNodeRenderSpec, WasmPluginPool, WasmPoolLimits, WasmPoolStats, resolve_ofx_worker_binary,
    shared_ofx_plugin_pool, shared_wasm_plugin_pool,
};
pub use scene3d::{
    Scene3dAssetCache, Scene3dViewOptions, execute_scene_3d, execute_scene_3d_with_cache,
    execute_scene_3d_with_passes, execute_scene_3d_with_renderer,
};
pub use warp::{WarpOp, WarpPass};

use editor_gpu::pool::TexturePool;
use editor_gpu::scene3d::Scene3dRenderer;
use editor_gpu::working::WorkingFormat;
use std::sync::{Arc, Mutex, OnceLock};

struct ReturnSlot<'a, T> {
    pool: &'a Mutex<Vec<T>>,
    slot: Option<T>,
}

impl<T> Drop for ReturnSlot<'_, T> {
    fn drop(&mut self) {
        if let Some(v) = self.slot.take() {
            self.pool.lock().unwrap_or_else(|e| e.into_inner()).push(v);
        }
    }
}

fn with_pooled_slot<T, R>(
    pool: &Mutex<Vec<T>>,
    init: impl FnOnce() -> T,
    f: impl FnOnce(&mut T) -> R,
) -> R {
    let mut lease = ReturnSlot {
        pool,
        slot: pool.lock().unwrap_or_else(|e| e.into_inner()).pop(),
    };
    let val = lease.slot.get_or_insert_with(init);
    f(val)
}

/// Owned, thread-safe collection of lazily-compiled 2.1.0 render passes and shared plugin pools
/// persisted across frames in playback (`ProjectKits`), export, CLI, and MCP rendering.
///
/// Zero pipelines or plugin runtimes are compiled until the first frame that actually uses
/// 3D scenes, particles, warps, OFX, or WASM plugins — keeping 2D startup cost unchanged
/// while eliminating per-frame shader recompilation and glTF/extrusion reloading.
///
/// [`Scene3dRenderer`] is immutable after lazy initialization (`OnceLock`), while
/// [`Scene3dAssetCache`] and [`ParticlePass`] use LIFO checkout pools so nested 3D compositions
/// (inside either 2D or 3D parent scenes, at arbitrary nesting depth and across motion-blur
/// sub-frame samples) reuse persistent pipelines and warm per-depth caches without deadlocking.
pub struct PersistentScenePasses {
    format: wgpu::TextureFormat,
    working: WorkingFormat,
    pool: TexturePool,
    scene3d: OnceLock<Scene3dRenderer>,
    scene3d_caches: Mutex<Vec<Scene3dAssetCache>>,
    particles: Mutex<Vec<ParticlePass>>,
    warp: Mutex<Option<WarpPass>>,
    ofx: Arc<Mutex<OfxPluginPool>>,
    wasm: Arc<Mutex<Option<WasmPluginPool>>>,
    scene3d_samples: std::sync::atomic::AtomicU64,
}

impl PersistentScenePasses {
    pub fn new(format: wgpu::TextureFormat, working: WorkingFormat, pool: TexturePool) -> Self {
        Self {
            format,
            working,
            pool,
            scene3d: OnceLock::new(),
            scene3d_caches: Mutex::new(Vec::new()),
            particles: Mutex::new(Vec::new()),
            warp: Mutex::new(None),
            ofx: shared_ofx_plugin_pool(),
            wasm: shared_wasm_plugin_pool(),
            scene3d_samples: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// Total 3D scene samples executed through this persistent pass bundle (including nested 3D
    /// compositions and motion-blur sub-frames).
    pub fn scene3d_samples_executed(&self) -> u64 {
        self.scene3d_samples
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn record_scene3d_sample(&self) {
        self.scene3d_samples
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    pub fn working(&self) -> WorkingFormat {
        self.working
    }

    /// Returns the number of persistent [`Scene3dAssetCache`] slots currently held in the pool.
    pub fn scene3d_cache_slot_count(&self) -> usize {
        self.scene3d_caches
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    /// Returns the number of persistent [`ParticlePass`] slots currently held in the pool.
    pub fn particle_pass_slot_count(&self) -> usize {
        self.particles
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    /// Sums `(hits, misses)` across all idle persistent [`Scene3dAssetCache`] static-layer caches.
    pub fn aggregate_static_layer_cache_stats(&self) -> (u64, u64) {
        self.scene3d_caches
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .fold((0u64, 0u64), |(h, m), c| {
                let (ch, cm) = c.static_layer_cache_stats();
                (h.saturating_add(ch), m.saturating_add(cm))
            })
    }

    /// Runs `f` with the persistent [`Scene3dRenderer`], a checked-out [`Scene3dAssetCache`], and
    /// optional [`ParticlePass`] (lazily initialized only when `need_particles` is true).
    /// Re-entrant safe for nested 3D compositions inside an active 3D scene.
    pub fn with_scene3d<R>(
        &self,
        device: &wgpu::Device,
        need_particles: bool,
        f: impl FnOnce(&Scene3dRenderer, &mut Scene3dAssetCache, Option<&mut ParticlePass>) -> R,
    ) -> R {
        let renderer = self.scene3d.get_or_init(|| {
            Scene3dRenderer::new(device, self.format, self.working, self.pool.clone())
        });
        with_pooled_slot(&self.scene3d_caches, Scene3dAssetCache::default, |cache| {
            if need_particles {
                with_pooled_slot(
                    &self.particles,
                    || ParticlePass::new(device, self.format, self.working, self.pool.clone()),
                    |ppass| f(renderer, cache, Some(ppass)),
                )
            } else {
                f(renderer, cache, None)
            }
        })
    }

    /// Runs `f` with the persistent [`WarpPass`] (Puppet Pin / Mesh Warp / Bezier Warp / Liquify).
    pub fn with_warp<R>(&self, device: &wgpu::Device, f: impl FnOnce(&WarpPass) -> R) -> R {
        let mut guard = self.warp.lock().unwrap_or_else(|e| e.into_inner());
        let pass = guard.get_or_insert_with(|| {
            WarpPass::new(device, self.format, self.working, self.pool.clone())
        });
        f(pass)
    }

    /// Runs `f` with the shared process-wide [`OfxPluginPool`].
    pub fn with_ofx<R>(&self, f: impl FnOnce(&mut OfxPluginPool) -> R) -> R {
        let mut guard = self.ofx.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut guard)
    }

    /// Runs `f` with the shared process-wide [`WasmPluginPool`].
    pub fn with_wasm<R>(
        &self,
        f: impl FnOnce(&mut WasmPluginPool) -> Result<R, String>,
    ) -> Result<R, String> {
        let mut guard = self.wasm.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            let pool = WasmPluginPool::with_default_limits()
                .map_err(|e| format!("failed to initialize WasmPluginPool: {e}"))?;
            *guard = Some(pool);
        }
        let Some(pool) = guard.as_mut() else {
            return Err("WasmPluginPool unavailable".into());
        };
        f(pool)
    }

    /// Releases cached 3D meshes (e.g. when parking kits or switching working format).
    /// Shared process-wide plugin pools are intentionally preserved so concurrent exports and
    /// N-API crash telemetry / registered WASM modules remain intact.
    pub fn clear_caches(&self) {
        let mut caches = self
            .scene3d_caches
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        for cache in caches.iter_mut() {
            cache.clear();
        }
    }
}
