//! The product's kits for [`crate::scene::FrameDrawer`] (M4 & M6): what a project's playback, `editor render` and
//! `editor export` draw effects, adjustment layers, text, captions, vector shapes, and all 44 transitions with.

use crate::fonts::BundledFontBook;
use crate::scene::{AnimateText, EffectKit, PlaceText, TextKit, TransitionKit, place_text};
use editor_core::compose::animated_text;
use editor_core::effects::{Effect, Pass, passes};
use editor_core::project::{Layer, Timeline, TransitionDraw};
use editor_gpu::color::ColorSpaceRegistry;
use editor_gpu::effect_chain::EffectChain;
use editor_gpu::pool::TexturePool;
use editor_gpu::text::TextPainter;
use editor_gpu::transitions::TransitionPainter;
use editor_types::text::TextPaint;
use std::cell::RefCell;
use std::sync::Arc;

/// Which effects run on a layer at a frame.
type EffectsFor = dyn Fn(&Timeline, &Layer, i64) -> Vec<Effect> + Sync;
/// How effects are cut into passes at a canvas size and a time.
type Plan = dyn Fn(&[Effect], f64, f64, f64) -> Option<Vec<Pass>> + Sync;

/// The product's rule for which effects run.
static EFFECTS_FOR: &EffectsFor =
    &|timeline: &Timeline, layer: &Layer, frame: i64| timeline.effects_for(layer, frame);

/// The product's rule for the passes.
static PLAN: &Plan =
    &|effects: &[Effect], width: f64, height: f64, time: f64| passes(effects, width, height, time);

type PlaceTextFn = dyn Fn(
        &editor_core::compose::Scene,
        &Layer,
        &editor_core::text::TextStyle,
        i64,
        &dyn editor_core::text::Measurer,
    ) -> Result<Option<editor_core::compose::TextFrame>, editor_core::project::ProjectError>
    + Sync;
type AnimateTextFn = dyn Fn(
        &editor_core::text::TextStyle,
        Option<&editor_core::keyframes::ItemKeyframes>,
        f64,
    ) -> Result<editor_core::text::TextStyle, String>
    + Sync;

/// Default text layout function for product kits.
static PLACE_TEXT: &PlaceTextFn = &place_text;

/// No-op retouch for product text rendering.
static NO_RETOUCH: &(dyn Fn(&mut TextPaint) + Sync) = &|_| {};

/// Default text keyframe resolver for product kits.
static ANIMATE_TEXT: &AnimateTextFn = &animated_text;

/// Default transition progress rule for product kits.
static TRANSITION_PROGRESS: &(dyn Fn(&TransitionDraw<'_>, i64) -> f64 + Sync) =
    &|draw: &TransitionDraw<'_>, _frame: i64| draw.progress;

/// 0.1.11's effect shaders compiled for the pictures a drawer draws into.
pub struct Effects {
    chain: EffectChain,
}

impl Effects {
    /// The shaders for pictures of `format` (the product's half-float pictures, or a check's).
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Result<Self, String> {
        Self::with_pool(device, format, TexturePool::default())
    }

    /// The shaders sharing `pool` for intermediate textures.
    pub fn with_pool(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        pool: TexturePool,
    ) -> Result<Self, String> {
        Ok(Self {
            chain: EffectChain::with_pool(device, format, pool)?,
        })
    }

    /// The shaders sharing `pool` and a custom [`ColorSpaceRegistry`] (used by verticals in M11).
    pub fn with_pool_and_color_spaces(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        pool: TexturePool,
        color_spaces: Arc<ColorSpaceRegistry>,
    ) -> Result<Self, String> {
        Ok(Self {
            chain: EffectChain::with_pool_and_color_spaces(device, format, pool, color_spaces)?,
        })
    }

    /// The active input color transform registry.
    pub fn color_spaces(&self) -> &Arc<ColorSpaceRegistry> {
        self.chain.color_spaces()
    }

    /// Resolves input colour with `color_spaces` from now on (`EffectChain::set_color_spaces`).
    pub fn set_color_spaces(&mut self, color_spaces: Arc<ColorSpaceRegistry>) {
        self.chain.set_color_spaces(color_spaces);
    }

    /// Lets go of the data textures uploaded so far (`EffectChain::clear_data_cache`).
    pub fn clear_data_cache(&mut self) {
        self.chain.clear_data_cache();
    }

    /// The kit a [`crate::scene::FrameDrawer`] takes.
    pub fn kit(&self) -> EffectKit<'_> {
        EffectKit {
            chain: &self.chain,
            effects_for: EFFECTS_FOR,
            plan: PLAN,
            masks_before: true,
        }
    }
}

/// Bundled Latin fonts + `vello_gpu` text/vector/mask painter for product playback, render, and export (M6).
pub struct Texts {
    fonts: &'static BundledFontBook,
    painter: RefCell<TextPainter>,
}

impl Texts {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        Self {
            fonts: BundledFontBook::shared(),
            painter: RefCell::new(TextPainter::new(device, format)),
        }
    }

    /// Compiles the painter's vello pipelines now rather than at the first text drawn ([`TextPainter::warm`]).
    pub fn warm(&self, device: &wgpu::Device, queue: &wgpu::Queue) {
        self.painter.borrow_mut().warm(device, queue);
    }

    pub fn kit<'a>(&'a self, queue: &'a wgpu::Queue) -> TextKit<'a> {
        TextKit {
            queue,
            fonts: self.fonts,
            painter: &self.painter,
            place: PLACE_TEXT as &PlaceText<'a>,
            retouch: NO_RETOUCH,
            animate: ANIMATE_TEXT as &AnimateText<'a>,
        }
    }

    pub fn clear_cache(&self) {
        self.painter.borrow_mut().clear_cache();
    }
}

/// All 44 transition shaders (21 WGSL + 23 Vello mask composite) for product playback, render, and export (M6).
pub struct Transitions {
    painter: TransitionPainter,
}

impl Transitions {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Result<Self, String> {
        Self::with_pool(device, format, TexturePool::default())
    }

    pub fn with_pool(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        pool: TexturePool,
    ) -> Result<Self, String> {
        Ok(Self {
            painter: TransitionPainter::with_pool(device, format, pool)?,
        })
    }

    pub fn kit(&self) -> TransitionKit<'_> {
        TransitionKit {
            painter: &self.painter,
            progress: TRANSITION_PROGRESS,
        }
    }
}
