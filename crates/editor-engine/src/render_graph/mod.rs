pub mod cache;
pub mod executor;
mod layer_inputs;
mod matte;
pub mod multicam;
pub mod particles;
pub mod plugins;
mod precomp;
pub mod scene3d;
mod styles;
pub mod warp;

pub use cache::{RenderGraphDiagnostics, TwoTierNodeCache};
pub use executor::{execute_scene, execute_scene_with_passes, media_fingerprints_from_paths};
pub use particles::{
    ParticleLayerInput, ParticlePass, build_sim_uniforms, collect_scene_particle_emitters,
};
pub use plugins::{
    OfxNodeRenderSpec, OfxPluginPool, OfxPoolLimits, OfxPoolStats, WasmNodeRenderSpec,
    WasmPluginPool, WasmPoolLimits, WasmPoolStats, resolve_ofx_worker_binary,
};
pub use scene3d::{
    Scene3dAssetCache, Scene3dViewOptions, execute_scene_3d, execute_scene_3d_with_cache,
    execute_scene_3d_with_passes, execute_scene_3d_with_renderer,
};
pub use warp::{WarpOp, WarpPass};

use editor_gpu::pool::TexturePool;
use editor_gpu::scene3d::Scene3dRenderer;
use editor_gpu::working::WorkingFormat;
use std::sync::Mutex;

/// Owned, thread-safe collection of lazily-compiled 2.1.0 render passes and plugin pools
/// persisted across frames in playback (`ProjectKits`), export, CLI, and MCP rendering.
///
/// Zero pipelines or plugin runtimes are compiled until the first frame that actually uses
/// 3D scenes, particles, warps, OFX, or WASM plugins — keeping 2D startup cost unchanged
/// while eliminating per-frame shader recompilation and glTF/extrusion reloading.
pub struct PersistentScenePasses {
    format: wgpu::TextureFormat,
    working: WorkingFormat,
    pool: TexturePool,
    scene3d: Mutex<Option<Scene3dRenderer>>,
    scene3d_cache: Mutex<Scene3dAssetCache>,
    particles: Mutex<Option<ParticlePass>>,
    warp: Mutex<Option<WarpPass>>,
    ofx: Mutex<Option<OfxPluginPool>>,
    wasm: Mutex<Option<WasmPluginPool>>,
}

impl PersistentScenePasses {
    pub fn new(format: wgpu::TextureFormat, working: WorkingFormat, pool: TexturePool) -> Self {
        Self {
            format,
            working,
            pool,
            scene3d: Mutex::new(None),
            scene3d_cache: Mutex::new(Scene3dAssetCache::default()),
            particles: Mutex::new(None),
            warp: Mutex::new(None),
            ofx: Mutex::new(None),
            wasm: Mutex::new(None),
        }
    }

    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    pub fn working(&self) -> WorkingFormat {
        self.working
    }

    /// Runs `f` with the persistent [`Scene3dRenderer`], [`Scene3dAssetCache`], and optional
    /// [`ParticlePass`] (lazily initialized only when `need_particles` is true).
    pub fn with_scene3d<R>(
        &self,
        device: &wgpu::Device,
        need_particles: bool,
        f: impl FnOnce(&Scene3dRenderer, &mut Scene3dAssetCache, Option<&mut ParticlePass>) -> R,
    ) -> R {
        let mut s3d_guard = self.scene3d.lock().unwrap_or_else(|e| e.into_inner());
        let renderer = s3d_guard.get_or_insert_with(|| {
            Scene3dRenderer::new(device, self.format, self.working, self.pool.clone())
        });
        let mut cache_guard = self.scene3d_cache.lock().unwrap_or_else(|e| e.into_inner());
        if need_particles {
            let mut p_guard = self.particles.lock().unwrap_or_else(|e| e.into_inner());
            let ppass = p_guard.get_or_insert_with(|| {
                ParticlePass::new(device, self.format, self.working, self.pool.clone())
            });
            f(renderer, &mut cache_guard, Some(ppass))
        } else {
            f(renderer, &mut cache_guard, None)
        }
    }

    /// Runs `f` with the persistent [`WarpPass`] (Puppet Pin / Mesh Warp / Bezier Warp / Liquify).
    pub fn with_warp<R>(&self, device: &wgpu::Device, f: impl FnOnce(&WarpPass) -> R) -> R {
        let mut guard = self.warp.lock().unwrap_or_else(|e| e.into_inner());
        let pass = guard.get_or_insert_with(|| {
            WarpPass::new(device, self.format, self.working, self.pool.clone())
        });
        f(pass)
    }

    /// Runs `f` with the persistent [`OfxPluginPool`].
    pub fn with_ofx<R>(&self, f: impl FnOnce(&mut OfxPluginPool) -> R) -> R {
        let mut guard = self.ofx.lock().unwrap_or_else(|e| e.into_inner());
        let pool = guard.get_or_insert_with(|| {
            OfxPluginPool::with_default_limits(resolve_ofx_worker_binary(None).ok())
        });
        f(pool)
    }

    /// Runs `f` with the persistent [`WasmPluginPool`].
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

    /// Releases cached 3D meshes and idle plugin instances (e.g. when parking kits or switching working format).
    pub fn clear_caches(&self) {
        self.scene3d_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        if let Some(ofx) = self.ofx.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            ofx.clear();
        }
        if let Some(wasm) = self.wasm.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            wasm.clear();
        }
    }
}
