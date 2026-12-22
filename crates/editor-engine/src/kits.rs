use crate::color_kit::ColorKit;
use crate::fonts::BundledFontBook;
use crate::scene::{
    AnimateText, EffectKit, PlaceText, PlanEffects, TextKit, TransitionKit, place_text,
};
use editor_core::compose::text_style_at;
use editor_core::effects::{Effect, EffectColorConvert, Pass, passes, passes_with_color};
use editor_core::project::{Layer, Timeline, TransitionDraw};
use editor_gpu::color::ColorSpaceRegistry;
use editor_gpu::effect_chain::EffectChain;
use editor_gpu::pool::TexturePool;
use editor_gpu::styles::LayerStyler;
use editor_gpu::text::TextPainter;
use editor_gpu::transitions::TransitionPainter;
use editor_gpu::working::WorkingFormat;
use editor_types::text::TextPaint;
use std::cell::RefCell;
use std::sync::Arc;

type EffectsFor = dyn Fn(&Timeline, &Layer, i64) -> Vec<Effect> + Sync;
type Plan = dyn Fn(&[Effect], f64, f64, f64) -> Option<Vec<Pass>> + Sync;

static EFFECTS_FOR: &EffectsFor =
    &|timeline: &Timeline, layer: &Layer, frame: i64| timeline.effects_for(layer, frame);

static PLAN: &Plan =
    &|effects: &[Effect], width: f64, height: f64, time: f64| passes(effects, width, height, time);

/// Plans GPU effect passes, converting display-referred colour parameters (hex colours, chroma key,
/// dither palettes, gradient map stops, and Expression Color Controls) into the working space when
/// `color` is active.
pub fn plan_effects_for_color(
    color: Option<&ColorKit>,
    effects: &[Effect],
    width: f64,
    height: f64,
    time: f64,
) -> Option<Vec<Pass>> {
    match color {
        Some(kit) => {
            let convert = |rgb: [f32; 3]| kit.picked(rgb).unwrap_or(rgb);
            let conv = EffectColorConvert {
                cache_key: kit.cache_salt(),
                convert_rgb: &convert,
            };
            passes_with_color(effects, width, height, time, Some(&conv))
        }
        None => passes(effects, width, height, time),
    }
}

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

static PLACE_TEXT: &PlaceTextFn = &place_text;

static NO_RETOUCH: &(dyn Fn(&mut TextPaint) + Sync) = &|_| {};

static ANIMATE_TEXT: &AnimateTextFn = &text_style_at;

static TRANSITION_PROGRESS: &(dyn Fn(&TransitionDraw<'_>, i64) -> f64 + Sync) =
    &|draw: &TransitionDraw<'_>, _frame: i64| draw.progress;

/// The working format `device` renders a project that asks for `requested` in: `requested`, or `Float16` (with a note
/// on stderr) on an adapter that cannot filter 32-bit float textures.
pub fn working_format_for(device: &wgpu::Device, requested: WorkingFormat) -> WorkingFormat {
    let (working, fallback) = editor_gpu::working::resolve(device, requested);
    if let Some(reason) = fallback {
        eprintln!("[gpu] {reason}");
    }
    working
}

pub struct Effects {
    chain: EffectChain,
    styler: LayerStyler,
    reading: RefCell<Vec<(usize, String)>>,
}

impl Effects {
    /// `format` is the format of the pictures the effects return; `working` is the precision between their passes.
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        working: WorkingFormat,
    ) -> Result<Self, String> {
        Self::with_pool(device, format, working, TexturePool::default())
    }

    pub fn with_pool(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        working: WorkingFormat,
        pool: TexturePool,
    ) -> Result<Self, String> {
        Ok(Self {
            styler: LayerStyler::new(device, format, pool.clone())?,
            chain: EffectChain::with_pool(device, format, working, pool)?,
            reading: RefCell::default(),
        })
    }

    pub fn with_pool_and_color_spaces(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        working: WorkingFormat,
        pool: TexturePool,
        color_spaces: Arc<ColorSpaceRegistry>,
    ) -> Result<Self, String> {
        Ok(Self {
            styler: LayerStyler::new(device, format, pool.clone())?,
            chain: EffectChain::with_pool_and_color_spaces(
                device,
                format,
                working,
                pool,
                color_spaces,
            )?,
            reading: RefCell::default(),
        })
    }

    pub fn color_spaces(&self) -> &Arc<ColorSpaceRegistry> {
        self.chain.color_spaces()
    }

    pub fn set_color_spaces(&mut self, color_spaces: Arc<ColorSpaceRegistry>) {
        self.chain.set_color_spaces(color_spaces);
    }

    pub fn clear_data_cache(&mut self) {
        self.chain.clear_data_cache();
    }

    pub fn kit(&self) -> EffectKit<'_> {
        self.kit_with_plan(PLAN)
    }

    pub fn kit_with_plan<'a>(&'a self, plan: &'a PlanEffects<'a>) -> EffectKit<'a> {
        EffectKit {
            chain: &self.chain,
            effects_for: EFFECTS_FOR,
            plan,
            masks_before: true,
            styles: Some(&self.styler),
            reading: &self.reading,
        }
    }
}

pub struct Texts {
    fonts: BundledFontBook,
    painter: RefCell<TextPainter>,
}

impl Texts {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        Self::with_font_book(device, format, BundledFontBook::shared().clone())
    }

    pub fn with_font_book(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        fonts: BundledFontBook,
    ) -> Self {
        Self {
            fonts,
            painter: RefCell::new(TextPainter::new(device, format)),
        }
    }

    pub fn set_font_book(&mut self, fonts: BundledFontBook) {
        if !self.fonts.ptr_eq(&fonts) {
            self.fonts = fonts;
            self.clear_cache();
        }
    }

    pub fn warm(&self, device: &wgpu::Device, queue: &wgpu::Queue) {
        self.painter.borrow_mut().warm(device, queue);
    }

    pub fn kit<'a>(&'a self, queue: &'a wgpu::Queue) -> TextKit<'a> {
        TextKit {
            queue,
            fonts: &self.fonts,
            painter: &self.painter,
            place: PLACE_TEXT as &PlaceText<'a>,
            retouch: NO_RETOUCH,
            animate: ANIMATE_TEXT as &AnimateText<'a>,
        }
    }

    pub fn clear_cache(&self) {
        self.painter.borrow_mut().clear_cache();
    }

    /// Releases quarantined text/shape output textures back into the reusable pool once the
    /// caller has submitted the command encoder that sampled them.
    pub fn after_submit(&self) {
        self.painter.borrow_mut().after_submit();
    }
}

pub struct Transitions {
    painter: TransitionPainter,
}

impl Transitions {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        working: WorkingFormat,
    ) -> Result<Self, String> {
        Self::with_pool(device, format, working, TexturePool::default())
    }

    pub fn with_pool(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        working: WorkingFormat,
        pool: TexturePool,
    ) -> Result<Self, String> {
        Ok(Self {
            painter: TransitionPainter::with_pool(device, format, working, pool)?,
        })
    }

    pub fn kit(&self) -> TransitionKit<'_> {
        TransitionKit {
            painter: &self.painter,
            progress: TRANSITION_PROGRESS,
        }
    }
}
