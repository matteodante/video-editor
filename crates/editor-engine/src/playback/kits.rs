use crate::fonts::BundledFontBook;
use crate::player::{EngineError, PICTURE};
use crate::render_graph::PersistentScenePasses;
use crate::scene::{
    AnimateText, EffectKit, PlaceText, PlanEffects, TextKit, TransitionKit, place_text,
};
use editor_core::compose::text_style_at;
use editor_core::effects::Effect;
use editor_core::project::{Layer, Timeline, TransitionDraw};
use editor_gpu::color::{ColorSpaceRegistry, LinearToYuv, YuvToLinear};
use editor_gpu::compositing::Compositor;
use editor_gpu::compositing::pin::PinWarper;
use editor_gpu::device::Gpu;
use editor_gpu::effect_chain::{EffectChain, EffectChainPipelines};
use editor_gpu::pool::TexturePool;
use editor_gpu::styles::LayerStyler;
use editor_gpu::text::{TextPainter, TextPainterPipelines};
use editor_gpu::transitions::{TransitionPainter, TransitionPipelines};
use editor_gpu::viewport::Blit;
use editor_gpu::working::WorkingFormat;
use editor_types::text::TextPaint;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Deref;
use std::sync::{Arc, Mutex, MutexGuard};

const MAX_POOLED_BLITS: usize = 4;

type EffectsFor = dyn Fn(&Timeline, &Layer, i64) -> Vec<Effect> + Sync;
type PlaceTextFn = dyn Fn(
        &editor_core::compose::Scene,
        &Layer,
        &editor_core::text::TextStyle,
        i64,
        &dyn editor_core::text::Measurer,
    ) -> Result<Option<editor_core::compose::TextFrame>, editor_core::project::ProjectError>
    + Sync;
type AnimateTextFn = dyn Fn(
        &editor_core::compose::Scene,
        &Layer,
        &editor_core::text::TextStyle,
        i64,
    ) -> Result<editor_core::text::TextStyle, String>
    + Sync;

static EFFECTS_FOR: &EffectsFor =
    &|timeline: &Timeline, layer: &Layer, frame: i64| timeline.effects_for(layer, frame);
static PLACE_TEXT: &PlaceTextFn = &place_text;
static NO_RETOUCH: &(dyn Fn(&mut TextPaint) + Sync) = &|_| {};
static ANIMATE_TEXT: &AnimateTextFn = &text_style_at;
static TRANSITION_PROGRESS: &(dyn Fn(&TransitionDraw<'_>, i64) -> f64 + Sync) =
    &|draw: &TransitionDraw<'_>, _frame: i64| draw.progress;

/// Lightweight per-playback/export wrapper around shared [`TransitionPipelines`] bound to a
/// caller-owned [`TexturePool`].
pub(crate) struct SharedTransitions {
    painter: TransitionPainter,
}

impl SharedTransitions {
    pub(crate) fn with_pool(pipelines: Arc<TransitionPipelines>, pool: TexturePool) -> Self {
        Self {
            painter: TransitionPainter::with_shared_pipelines(pipelines, pool),
        }
    }

    pub(crate) fn kit(&self) -> TransitionKit<'_> {
        TransitionKit {
            painter: &self.painter,
            progress: TRANSITION_PROGRESS,
        }
    }
}

/// Immutable GPU pipelines shared per `(Device, format, WorkingFormat)` across program playback,
/// media viewers, and export. Effect shaders and `vello_gpu::Renderer` instances compile lazily
/// on first use instead of blocking playback open or export startup.
pub(crate) struct SharedPipelines {
    pub(crate) format: wgpu::TextureFormat,
    pub(crate) working: WorkingFormat,
    /// Decodes the playback's rendered-frame cache, which holds half-float display frames.
    pub(crate) to_code: YuvToLinear,
    /// Converts working-space RGBA to YCbCr planes for hardware video export.
    pub(crate) to_yuv: LinearToYuv,
    pub(crate) compositor: Compositor,
    pub(crate) pin: PinWarper,
    pub(crate) styler: Arc<LayerStyler>,
    pub(crate) transition_pipelines: Arc<TransitionPipelines>,
    pub(crate) transitions: SharedTransitions,
    pub(crate) effect_pipelines: Arc<EffectChainPipelines>,
    pub(crate) text_pipelines: Arc<TextPainterPipelines>,
    blits: Mutex<HashMap<wgpu::TextureFormat, Vec<Blit>>>,
}

impl SharedPipelines {
    fn compile(
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        working: WorkingFormat,
    ) -> Result<Self, EngineError> {
        let device = &gpu.device;
        let compositor = Compositor::new(device, format, working);
        let pool = compositor.pool().clone();
        let pin = PinWarper::with_pool(device, format, pool.clone());
        let (styler, transition_pipelines, text_pipelines, effect_pipelines) =
            std::thread::scope(|scope| {
                let transition_pipelines =
                    scope.spawn(|| TransitionPipelines::new(device, format, working));
                let styler = scope.spawn(|| LayerStyler::new(device, format, pool.clone()));
                let text_pipelines =
                    scope.spawn(|| Arc::new(TextPainterPipelines::new(device, format)));
                let effect_pipelines = Arc::new(EffectChainPipelines::new(device, format, working));
                let transition_pipelines = transition_pipelines
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
                let styler = styler
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
                let text_pipelines = text_pipelines
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
                (
                    styler,
                    transition_pipelines,
                    text_pipelines,
                    effect_pipelines,
                )
            });
        let styler =
            Arc::new(styler.map_err(|e| EngineError(format!("layer style shaders: {e}")))?);
        let transition_pipelines = Arc::new(
            transition_pipelines
                .map_err(|e| EngineError(format!("0.1.11's transition shaders: {e}")))?,
        );
        let transitions = SharedTransitions::with_pool(Arc::clone(&transition_pipelines), pool);
        Ok(Self {
            format,
            working,
            to_code: YuvToLinear::new(device, WorkingFormat::Float16),
            to_yuv: LinearToYuv::new(device),
            compositor,
            pin,
            styler,
            transition_pipelines,
            transitions,
            effect_pipelines,
            text_pipelines,
            blits: Mutex::new(HashMap::new()),
        })
    }

    /// Creates a lightweight per-export transition wrapper reusing shared transition pipelines
    /// while allocating all transition intermediates and outputs from `pool` (never from
    /// playback's shared compositor pool).
    pub(crate) fn transitions_for_export(&self, pool: TexturePool) -> SharedTransitions {
        SharedTransitions::with_pool(Arc::clone(&self.transition_pipelines), pool)
    }

    pub(crate) fn take_blit(&self, device: &wgpu::Device, format: wgpu::TextureFormat) -> Blit {
        self.blits
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(&format)
            .and_then(Vec::pop)
            .unwrap_or_else(|| Blit::new(device, format))
    }

    pub(crate) fn return_blit(&self, format: wgpu::TextureFormat, blit: Blit) {
        let mut guard = self.blits.lock().unwrap_or_else(|e| e.into_inner());
        let bucket = guard.entry(format).or_default();
        if bucket.len() < MAX_POOLED_BLITS {
            bucket.push(blit);
        }
    }
}

/// Lightweight per-playback/export wrapper around shared [`EffectChainPipelines`].
pub(crate) struct SharedEffects {
    chain: EffectChain,
    styler: Option<Arc<LayerStyler>>,
    reading: RefCell<Vec<(usize, String)>>,
}

impl SharedEffects {
    fn from_shared(shared: &Arc<SharedPipelines>, color_spaces: Arc<ColorSpaceRegistry>) -> Self {
        let pool = shared.compositor.pool().clone();
        let chain =
            EffectChain::with_shared_pipelines(shared.effect_pipelines.clone(), pool, color_spaces);
        Self {
            chain,
            styler: Some(Arc::clone(&shared.styler)),
            reading: RefCell::default(),
        }
    }

    /// Export variant: reuses shared effect shader pipelines while binding export's isolated
    /// `pool` (preserving `live_wait_ceiling`) and an optional per-export `LayerStyler`.
    pub(crate) fn for_export(
        shared: &Arc<SharedPipelines>,
        pool: TexturePool,
        color_spaces: Arc<ColorSpaceRegistry>,
        styler: Option<LayerStyler>,
    ) -> Self {
        let chain =
            EffectChain::with_shared_pipelines(shared.effect_pipelines.clone(), pool, color_spaces);
        Self {
            chain,
            styler: styler.map(Arc::new),
            reading: RefCell::default(),
        }
    }

    pub(crate) fn trim_data_cache(&self) {
        self.chain.trim_data_cache();
    }

    pub(crate) fn kit_with_plan<'a>(&'a self, plan: &'a PlanEffects<'a>) -> EffectKit<'a> {
        EffectKit {
            chain: &self.chain,
            effects_for: EFFECTS_FOR,
            plan,
            masks_before: true,
            styles: self.styler.as_deref(),
            reading: &self.reading,
        }
    }
}

/// Lightweight per-playback/export wrapper around shared [`TextPainterPipelines`] and pooled
/// `vello_gpu::Renderer` instances.
pub(crate) struct SharedTexts {
    fonts: BundledFontBook,
    painter: RefCell<TextPainter>,
}

impl SharedTexts {
    pub(crate) fn from_shared(shared: &Arc<SharedPipelines>, fonts: BundledFontBook) -> Self {
        Self {
            fonts,
            painter: RefCell::new(TextPainter::with_shared_pipelines(
                shared.text_pipelines.clone(),
            )),
        }
    }

    pub(super) fn set_font_book(&mut self, fonts: BundledFontBook) {
        if !self.fonts.ptr_eq(&fonts) {
            self.fonts = fonts;
            self.clear_cache();
        }
    }

    pub(crate) fn kit<'a>(&'a self, queue: &'a wgpu::Queue) -> TextKit<'a> {
        TextKit {
            queue,
            fonts: &self.fonts,
            painter: &self.painter,
            place: PLACE_TEXT as &PlaceText<'a>,
            retouch: NO_RETOUCH,
            animate: ANIMATE_TEXT as &AnimateText<'a>,
        }
    }

    pub(crate) fn clear_cache(&self) {
        self.painter.borrow_mut().clear_cache();
    }

    pub(crate) fn after_submit(&self) {
        self.painter.borrow_mut().after_submit();
    }
}

pub(super) struct ProjectKits {
    shared: Arc<SharedPipelines>,
    pub(super) working: WorkingFormat,
    pub(super) effects: SharedEffects,
    pub(super) texts: SharedTexts,
    pub(super) passes: PersistentScenePasses,
}

impl Deref for ProjectKits {
    type Target = SharedPipelines;

    fn deref(&self) -> &Self::Target {
        &self.shared
    }
}

/// Device-keyed cache of shared immutable pipelines. Keeps only the active device's entries so
/// switching devices in tests or after GPU reset drops the previous device's pipelines cleanly.
struct ParkedKits {
    device: Option<wgpu::Device>,
    shared: Vec<Arc<SharedPipelines>>,
}

static PARKED_KITS: Mutex<ParkedKits> = Mutex::new(ParkedKits {
    device: None,
    shared: Vec::new(),
});

fn parked_kits() -> MutexGuard<'static, ParkedKits> {
    PARKED_KITS.lock().unwrap_or_else(|e| e.into_inner())
}

impl ParkedKits {
    fn keep_for(&mut self, device: &wgpu::Device) {
        if self.device.as_ref() != Some(device) {
            self.shared.clear();
            self.device = Some(device.clone());
        }
    }
}

/// Returns the shared immutable [`SharedPipelines`] for `(gpu.device, format, working)`,
/// compiling it once per `(device, format, working)` key.
pub(crate) fn shared_pipelines(
    gpu: &Gpu,
    format: wgpu::TextureFormat,
    working: WorkingFormat,
) -> Result<Arc<SharedPipelines>, EngineError> {
    {
        let mut cache = parked_kits();
        cache.keep_for(&gpu.device);
        if let Some(hit) = cache
            .shared
            .iter()
            .find(|p| p.format == format && p.working == working)
        {
            return Ok(Arc::clone(hit));
        }
    }
    let built = Arc::new(SharedPipelines::compile(gpu, format, working)?);
    let mut cache = parked_kits();
    cache.keep_for(&gpu.device);
    if let Some(hit) = cache
        .shared
        .iter()
        .find(|p| p.format == format && p.working == working)
    {
        return Ok(Arc::clone(hit));
    }
    cache.shared.push(Arc::clone(&built));
    Ok(built)
}

/// Prewarms the shared immutable pipeline set for `(gpu.device, PICTURE, Float16)`.
pub fn prewarm_project_kits(
    gpu: &Gpu,
    _color_spaces: Arc<ColorSpaceRegistry>,
) -> Result<(), EngineError> {
    let _ = shared_pipelines(gpu, PICTURE, WorkingFormat::Float16)?;
    Ok(())
}

/// Number of shared immutable pipeline sets cached for `gpu`'s device, and whether a background
/// refill is compiling (always `false` since shared pipelines require no background refills).
pub fn parked_project_kits(gpu: &Gpu) -> (usize, bool) {
    let cache = parked_kits();
    let ready = if cache.device.as_ref() == Some(&gpu.device) {
        cache.shared.len()
    } else {
        0
    };
    (ready, false)
}

impl ProjectKits {
    fn from_shared(shared: Arc<SharedPipelines>, color_spaces: Arc<ColorSpaceRegistry>) -> Self {
        let working = shared.working;
        let pool = shared.compositor.pool().clone();
        let texts = SharedTexts::from_shared(&shared, BundledFontBook::shared().clone());
        let effects = SharedEffects::from_shared(&shared, color_spaces);
        let passes = PersistentScenePasses::new(shared.format, working, pool);
        Self {
            shared,
            working,
            effects,
            texts,
            passes,
        }
    }

    pub(super) fn take(
        gpu: &Gpu,
        color_spaces: Arc<ColorSpaceRegistry>,
        working: WorkingFormat,
    ) -> Result<Self, EngineError> {
        let shared = shared_pipelines(gpu, PICTURE, working)?;
        Ok(Self::from_shared(shared, color_spaces))
    }

    pub(super) fn compile(
        gpu: &Gpu,
        color_spaces: Arc<ColorSpaceRegistry>,
        working: WorkingFormat,
    ) -> Result<Self, EngineError> {
        Self::take(gpu, color_spaces, working)
    }

    /// Configures the shared texture pool budget: sets the exact budget when this playback is the
    /// sole holder, or takes the maximum when multiple playbacks/viewers share the device.
    pub(super) fn apply_pool_budget(&self, budget_bytes: u64) {
        let pool = self.shared.compositor.pool();
        if Arc::strong_count(&self.shared) <= 2 {
            pool.set_budget_bytes(budget_bytes);
        } else {
            let current = pool.budget_bytes();
            if budget_bytes > current {
                pool.set_budget_bytes(budget_bytes);
            }
        }
    }

    pub(super) fn take_blit(&self, device: &wgpu::Device, format: wgpu::TextureFormat) -> Blit {
        self.shared.take_blit(device, format)
    }

    pub(super) fn return_blit(&self, format: wgpu::TextureFormat, blit: Blit) {
        self.shared.return_blit(format, blit);
    }

    /// Releases per-playback transient caches and trims the shared texture pool when no other
    /// live playback is using it.
    pub(super) fn trim_idle(&self) {
        self.passes.clear_caches();
        self.texts.clear_cache();
        self.effects.trim_data_cache();
        if Arc::strong_count(&self.shared) <= 2 {
            self.shared.compositor.pool().clear();
        }
    }

    pub(super) fn park(self) {
        self.trim_idle();
    }
}

pub(super) type UploadedPictures = (
    HashMap<String, (editor_gpu::compositing::Picture, (u32, u32))>,
    HashMap<String, std::path::PathBuf>,
    HashMap<String, (u32, u32)>,
);

pub(super) fn upload_project_pictures(
    gpu: &Gpu,
    project: &editor_core::project::RenderProject,
    pictures: HashMap<String, (Vec<u8>, (u32, u32))>,
    size: (u32, u32),
) -> UploadedPictures {
    let uploaded: HashMap<String, (editor_gpu::compositing::Picture, (u32, u32))> = pictures
        .into_iter()
        .map(|(id, (rgba, sz))| {
            (
                id,
                (
                    editor_gpu::compositing::Picture::upload(&gpu.device, &gpu.queue, &rgba, sz),
                    sz,
                ),
            )
        })
        .collect();
    let paths: HashMap<String, std::path::PathBuf> = project
        .media
        .iter()
        .filter_map(|(id, raw)| {
            let p = std::path::PathBuf::from(raw);
            (uploaded.contains_key(id) && editor_media::picture::is_picture(&p))
                .then_some((id.clone(), p))
        })
        .collect();
    let svg_targets = crate::svg_targets::project_svg_target_sizes(project, Some(size));
    (uploaded, paths, svg_targets)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_playback_videos<'a>(
    gpu: &'a Gpu,
    importer: &'a editor_gpu::interop::Importer,
    files: HashMap<String, std::path::PathBuf>,
    offline_slate: (std::rc::Rc<editor_gpu::compositing::Picture>, (u32, u32)),
    size: (u32, u32),
    budget: crate::ram_cache::MemoryBudget,
    working: WorkingFormat,
    has_gop: bool,
) -> crate::video::Videos<'a> {
    let video_cache_bytes = if has_gop {
        0
    } else {
        budget.video_frame_cache_bytes
    };
    let mut videos = crate::video::Videos::new(&gpu.device, &gpu.queue, importer, files)
        .with_offline_slate(Some(offline_slate))
        .with_preview_size(size)
        .with_max_decoders(budget.max_decoders)
        .with_weighted_decoder_ceiling(if !has_gop {
            budget.max_decoders.saturating_mul(4).min(16)
        } else {
            budget.max_decoders
        })
        .with_frame_cache_bytes(video_cache_bytes)
        .with_retain_previous(false)
        .with_decoder_surface_cap(budget.decoder_surface_cap)
        .with_lookahead(!has_gop)
        .with_working_format(working);
    if let Some(idle_frames) = budget.idle_decoder_frames {
        videos = videos.with_idle_close(idle_frames);
    }
    videos
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_project_maker<'a>(
    gpu: &'a Gpu,
    kits: &'a ProjectKits,
    color_spaces: Arc<ColorSpaceRegistry>,
    budget: crate::ram_cache::MemoryBudget,
    videos: &'a crate::video::Videos<'a>,
    disk_cache: Option<crate::disk_cache::DiskCacheConfig>,
    lotties: crate::lottie::LottieKit,
    stage_provider: Option<Arc<dyn crate::scene::ClipStageProvider>>,
    initial_prewarms: Vec<crate::scene::VideoStagePrewarm>,
    project: editor_core::project::RenderProject,
    uploaded: UploadedPictures,
    offline_slate: (std::rc::Rc<editor_gpu::compositing::Picture>, (u32, u32)),
    size: (u32, u32),
    shared: &'a super::Shared,
    hdr_view: bool,
) -> super::maker::ProjectMaker<'a> {
    let node_vram_budget = (budget.texture_pool_bytes / 2).max(64 * 1024 * 1024);
    let node_cache = crate::render_graph::TwoTierNodeCache::open(node_vram_budget, disk_cache)
        .unwrap_or_else(|_| {
            crate::render_graph::TwoTierNodeCache::with_vram_budget(node_vram_budget)
        });
    let (pictures, picture_paths, picture_svg_targets) = uploaded;
    super::maker::ProjectMaker {
        gpu,
        device: &gpu.device,
        queue: &gpu.queue,
        kits,
        switched: None,
        color_spaces,
        texture_pool_bytes: budget.texture_pool_bytes,
        videos,
        retime: crate::retime::RetimePasses::for_preview(kits.working),
        node_cache,
        lotties,
        stage_provider,
        last_prewarms: initial_prewarms,
        last_prewarm_playhead: 0,
        project,
        revision: 0,
        pictures,
        picture_paths,
        picture_svg_targets,
        svg_cache: crate::svg_targets::SvgRasterCache::new(),
        offline_slate,
        size,
        color: None,
        failed_color: None,
        shared: Some(shared),
        output: crate::color_kit::OutputTarget::Sdr,
        hdr_view,
        camera_view: crate::render_graph::Scene3dViewOptions::default(),
        multicam_layout: None,
        playing_mode: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sole_project_kits_strong_count_allows_lowering_budget_and_trim_idle_clear() {
        let gpu = Gpu::new(true).expect("GPU");
        let cs = Arc::new(ColorSpaceRegistry::with_defaults());
        // Simulate the parked `PARKED_KITS` slot locally so parallel `--lib` tests on other
        // `Gpu` instances cannot race on the process-wide `PARKED_KITS` cache.
        let parked = Arc::new(
            SharedPipelines::compile(&gpu, PICTURE, WorkingFormat::Float16).expect("compile"),
        );
        let kits = ProjectKits::from_shared(Arc::clone(&parked), cs.clone());
        assert_eq!(
            Arc::strong_count(&kits.shared),
            2,
            "expected 1 (parked) + 1 (sole ProjectKits)"
        );

        let pool = kits.shared.compositor.pool().clone();
        let low_budget = 64 * 1024 * 1024;
        kits.apply_pool_budget(low_budget);
        assert_eq!(
            pool.budget_bytes(),
            low_budget,
            "sole holder must be able to lower shared pool budget"
        );

        let tex = pool.take(
            &gpu.device,
            "trim-idle-check",
            (128, 128),
            PICTURE,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        drop(tex);
        assert!(pool.pooled_bytes() > 0);
        kits.trim_idle();
        assert_eq!(
            pool.pooled_bytes(),
            0,
            "trim_idle must clear shared pool when sole holder"
        );

        // Second concurrent holder bumps strong_count to 3: lowering budget and trim_idle pool
        // clear must be skipped while another playback shares the pool.
        let kits2 = ProjectKits::from_shared(Arc::clone(&parked), cs);
        assert_eq!(Arc::strong_count(&kits.shared), 3);
        let tex2 = pool.take(
            &gpu.device,
            "trim-idle-shared",
            (128, 128),
            PICTURE,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        drop(tex2);
        let pooled_before = pool.pooled_bytes();
        assert!(pooled_before > 0);
        kits.apply_pool_budget(16 * 1024 * 1024);
        assert_eq!(pool.budget_bytes(), low_budget);
        kits.trim_idle();
        assert_eq!(pool.pooled_bytes(), pooled_before);

        drop(kits2);
        assert_eq!(Arc::strong_count(&kits.shared), 2);
        kits.park();
        assert_eq!(pool.pooled_bytes(), 0);
        drop(parked);
    }
}
