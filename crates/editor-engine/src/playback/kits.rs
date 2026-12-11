use crate::kits::{Effects, Texts, Transitions};
use crate::player::{EngineError, PICTURE};
use crate::render_graph::PersistentScenePasses;
use editor_gpu::color::{ColorSpaceRegistry, YuvToLinear};
use editor_gpu::compositing::Compositor;
use editor_gpu::compositing::pin::PinWarper;
use editor_gpu::device::Gpu;
use editor_gpu::viewport::Blit;
use editor_gpu::working::WorkingFormat;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

pub(super) struct ProjectKits {
    device: wgpu::Device,
    pub(super) working: WorkingFormat,
    /// Decodes the playback's rendered-frame cache, which holds half-float display frames in either format.
    pub(super) to_code: YuvToLinear,
    pub(super) compositor: Compositor,
    pub(super) pin: PinWarper,
    pub(super) effects: Effects,
    pub(super) texts: Texts,
    pub(super) transitions: Transitions,
    pub(super) passes: PersistentScenePasses,
    blit_bgra: Option<Blit>,
    blit_rgba: Option<Blit>,
}

/// Kit sets compiled for one device and not in use. A playback takes one instead of compiling its shaders (40 ms on an
/// M4, on the opener's thread) and parks it back when it closes. The program and each media viewer hold one while open.
struct ParkedKits {
    ready: Vec<ProjectKits>,
    /// The device a set is compiling for in the background.
    warming: Option<wgpu::Device>,
}

/// The sets kept back: one per media viewer key.
const PARKED_KIT_SETS: usize = 3;

static PARKED_KITS: Mutex<ParkedKits> = Mutex::new(ParkedKits {
    ready: Vec::new(),
    warming: None,
});
static KITS_PARKED: Condvar = Condvar::new();

fn parked_kits() -> MutexGuard<'static, ParkedKits> {
    PARKED_KITS.lock().unwrap_or_else(|e| e.into_inner())
}

impl ParkedKits {
    /// Keeps only `device`'s sets: one pool serves one device at a time.
    fn keep_for(&mut self, device: &wgpu::Device) {
        self.ready.retain(|kits| kits.device == *device);
    }

    fn park(&mut self, kits: ProjectKits) {
        self.keep_for(&kits.device);
        if self.ready.len() < PARKED_KIT_SETS {
            self.ready.push(kits);
        }
    }

    /// Starts a set compiling for `gpu` on its own thread; `warming` names the device from now on.
    fn refill(&mut self, gpu: &Gpu, color_spaces: &Arc<ColorSpaceRegistry>) {
        let (gpu, color_spaces) = (gpu.clone(), color_spaces.clone());
        self.warming = Some(gpu.device.clone());
        let spawned = std::thread::Builder::new()
            .name("kits-refill".into())
            .spawn(move || {
                let mut warming = Warming(&gpu.device, None);
                match ProjectKits::compile(&gpu, color_spaces, WorkingFormat::Float16) {
                    Ok(kits) => warming.1 = Some(kits),
                    Err(e) => eprintln!("[rust-diag] kits_refill err={e}"),
                }
            });
        if spawned.is_err() {
            self.warming = None;
        }
    }
}

/// Compiles one kit set for `gpu` and parks it, unless one is parked or compiling already.
pub fn prewarm_project_kits(
    gpu: &Gpu,
    color_spaces: Arc<ColorSpaceRegistry>,
) -> Result<(), EngineError> {
    {
        let mut pool = parked_kits();
        pool.keep_for(&gpu.device);
        if pool
            .ready
            .iter()
            .any(|kits| kits.working == WorkingFormat::Float16)
            || pool.warming.as_ref() == Some(&gpu.device)
        {
            return Ok(());
        }
        pool.warming = Some(gpu.device.clone());
    }
    let mut warming = Warming(&gpu.device, None);
    warming.1 = Some(ProjectKits::compile(
        gpu,
        color_spaces,
        WorkingFormat::Float16,
    )?);
    Ok(())
}

/// The number of kit sets parked for `gpu`'s device, and whether one is compiling for it.
pub fn parked_project_kits(gpu: &Gpu) -> (usize, bool) {
    let pool = parked_kits();
    let ready = pool
        .ready
        .iter()
        .filter(|kits| kits.device == gpu.device)
        .count();
    (ready, pool.warming.as_ref() == Some(&gpu.device))
}

struct Warming<'a>(&'a wgpu::Device, Option<ProjectKits>);

impl Drop for Warming<'_> {
    fn drop(&mut self) {
        let mut pool = parked_kits();
        if pool.warming.as_ref() == Some(self.0) {
            pool.warming = None;
            if let Some(kits) = self.1.take() {
                pool.park(kits);
            }
        }
        KITS_PARKED.notify_all();
    }
}

impl ProjectKits {
    /// A parked set drawing in `working`, waiting for one compiling for this device, or a new one. Taking the last parked
    /// set starts the next one compiling in the background, so the playback opened after this one finds it ready.
    pub(super) fn take(
        gpu: &Gpu,
        color_spaces: Arc<ColorSpaceRegistry>,
        working: WorkingFormat,
    ) -> Result<Self, EngineError> {
        let mut pool = parked_kits();
        loop {
            pool.keep_for(&gpu.device);
            if let Some(index) = pool.ready.iter().position(|kits| kits.working == working) {
                let mut kits = pool.ready.swap_remove(index);
                if pool.ready.is_empty() && pool.warming.as_ref() != Some(&gpu.device) {
                    pool.refill(gpu, &color_spaces);
                }
                drop(pool);
                kits.effects.set_color_spaces(color_spaces);
                return Ok(kits);
            }
            if pool.warming.as_ref() != Some(&gpu.device) {
                break;
            }
            pool = KITS_PARKED.wait(pool).unwrap_or_else(|e| e.into_inner());
        }
        drop(pool);
        Self::compile(gpu, color_spaces, working)
    }

    pub(super) fn compile(
        gpu: &Gpu,
        color_spaces: Arc<ColorSpaceRegistry>,
        working: WorkingFormat,
    ) -> Result<Self, EngineError> {
        let device = &gpu.device;
        let compositor = Compositor::new(device, PICTURE, working);
        let pool = compositor.pool().clone();
        let pin = PinWarper::with_pool(device, PICTURE, pool.clone());
        let (effects, transitions, texts) = std::thread::scope(|scope| {
            let transitions =
                scope.spawn(|| Transitions::with_pool(device, PICTURE, working, pool.clone()));
            let texts = scope.spawn(|| {
                let texts = Texts::new(device, PICTURE);
                texts.warm(device, &gpu.queue);
                texts
            });
            let effects = Effects::with_pool_and_color_spaces(
                device,
                PICTURE,
                working,
                pool.clone(),
                color_spaces,
            );
            let transitions = transitions
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            let texts = texts
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            (effects, transitions, texts)
        });
        let effects = effects.map_err(|e| EngineError(format!("0.1.11's effect shaders: {e}")))?;
        let transitions =
            transitions.map_err(|e| EngineError(format!("0.1.11's transition shaders: {e}")))?;
        Ok(Self {
            device: device.clone(),
            working,
            to_code: YuvToLinear::new(device, WorkingFormat::Float16),
            compositor,
            pin,
            effects,
            texts,
            transitions,
            passes: PersistentScenePasses::new(PICTURE, working, pool),
            blit_bgra: Some(Blit::new(device, wgpu::TextureFormat::Bgra8Unorm)),
            blit_rgba: Some(Blit::new(device, wgpu::TextureFormat::Rgba8Unorm)),
        })
    }

    pub(super) fn take_blit(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat) -> Blit {
        match format {
            wgpu::TextureFormat::Bgra8Unorm => self
                .blit_bgra
                .take()
                .unwrap_or_else(|| Blit::new(device, format)),
            wgpu::TextureFormat::Rgba8Unorm => self
                .blit_rgba
                .take()
                .unwrap_or_else(|| Blit::new(device, format)),
            other => Blit::new(device, other),
        }
    }

    pub(super) fn return_blit(&mut self, format: wgpu::TextureFormat, blit: Blit) {
        match format {
            wgpu::TextureFormat::Bgra8Unorm => self.blit_bgra = Some(blit),
            wgpu::TextureFormat::Rgba8Unorm => self.blit_rgba = Some(blit),
            _ => {}
        }
    }

    pub(super) fn park(mut self) {
        self.passes.clear_caches();
        self.compositor.pool().clear();
        self.texts.clear_cache();
        self.effects.clear_data_cache();
        parked_kits().park(self);
        KITS_PARKED.notify_all();
    }
}
