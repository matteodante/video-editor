use crate::retime::RetimePasses;
use crate::text::{FontBook, face_for, measure_text};
use crate::video::VideoFrame;
use editor_core::compose::{Scene, TextFrame, layer_placement, text_frame};
use editor_core::effects::{Effect, Pass};
use editor_core::lottie::LottieTiming;
use editor_core::project::{Layer, ProjectError, StabilizationSettings, Timeline, TransitionDraw};
use editor_core::text::{Font, Measurer, TextStyle};
use editor_core::time::Rate;
use editor_gpu::compositing::{LayerPlacement, Picture};
use editor_gpu::effect_chain::EffectChain;
use editor_gpu::pool::TexturePool;
use editor_gpu::styles::LayerStyler;
use editor_gpu::text::TextPainter;
use editor_gpu::transitions::TransitionPainter;
use editor_types::text::TextPaint;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub type Place<'a> =
    dyn Fn(&Scene, &Layer, (u32, u32), i64) -> Result<Option<LayerPlacement>, ProjectError> + 'a;

pub type Pictures<'a> = dyn Fn(&str) -> Option<(&'a Picture, (u32, u32))> + 'a;

pub type PlaceText<'a> = dyn Fn(&Scene, &Layer, &TextStyle, i64, &dyn Measurer) -> Result<Option<TextFrame>, ProjectError>
    + 'a;

pub type LottieFrames<'a> =
    dyn Fn(&str, &LottieTiming, i64, f64, (u32, u32)) -> Result<Rc<Picture>, String> + 'a;

pub type VideoFrames<'a> =
    dyn Fn(&mut wgpu::CommandEncoder, &str, &str, f64) -> Result<Option<VideoFrame>, String> + 'a;

pub type PathVideoFrames<'a> = dyn Fn(&mut wgpu::CommandEncoder, &str, &str, &Path, f64) -> Result<Option<VideoFrame>, String>
    + 'a;

pub struct VideoStageRequest<'a> {
    pub layer_id: &'a str,
    pub media_id: &'a str,
    pub original_path: &'a Path,
    pub source_frame: f64,
    pub source_rate: Rate,
    pub input_size: (u32, u32),
    /// The frame the clip is placed in: its composition's, or the project's on the main timeline.
    pub project_size: (u32, u32),
    pub framing: Option<(f64, f64)>,
    pub settings: &'a StabilizationSettings,
    /// `true` during final export renders; `false` during interactive preview.
    pub is_export: bool,
    /// Inclusive source-time span `(start, end)` in seconds when the clip is trimmed
    /// relative to its full media duration; `None` when untrimmed.
    pub source_trim: Option<(f64, f64)>,
}

impl VideoStageRequest<'_> {
    /// Returns the trimmed source-time span in seconds when `layer` uses a strict subset
    /// of `clip`'s full media duration, or `None` when untrimmed.
    pub(crate) fn trimmed_source_span(
        clip: &editor_core::timeline::video::VideoClip,
        layer: &Layer,
        project_fps: f64,
    ) -> Option<(f64, f64)> {
        if layer.duration_in_frames <= 0 {
            return None;
        }
        let source_fps = clip.source_fps.unwrap_or(project_fps).max(1.0);
        let a = editor_core::timeline::video::source_seconds(clip, layer.from, project_fps);
        let b = editor_core::timeline::video::source_seconds(
            clip,
            layer.from + layer.duration_in_frames.saturating_sub(1),
            project_fps,
        );
        let (lo, hi) = (a.min(b), a.max(b));
        let trimmed_head = lo > 0.5 / source_fps;
        let trimmed_tail = clip
            .source_duration
            .filter(|d| d.is_finite() && *d > 0.0)
            .is_some_and(|frames| hi + 1.5 / source_fps < frames / source_fps);
        (trimmed_head || trimmed_tail).then_some((lo, hi))
    }
}

pub type StageOutput = Option<(Picture, (u32, u32))>;

pub type PathLookupFn<'a> = dyn Fn(&str) -> Option<PathBuf> + 'a;

#[derive(Clone, Debug, PartialEq)]
pub struct VideoStagePrewarm {
    pub original_path: PathBuf,
    pub source_rate: Rate,
    /// The frame the clip is placed in: its composition's, or the project's on the main timeline.
    pub project_size: (u32, u32),
    pub settings: StabilizationSettings,
    /// Inclusive source-time span `(start, end)` in seconds when the clip is trimmed
    /// relative to its full media duration; `None` when untrimmed.
    pub source_trim: Option<(f64, f64)>,
}

pub trait ClipStageProvider: Send + Sync {
    #[allow(clippy::too_many_arguments)]
    fn apply_video_stage(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        pool: &TexturePool,
        format: wgpu::TextureFormat,
        source_texture: &wgpu::Texture,
        req: &VideoStageRequest<'_>,
    ) -> Result<StageOutput, String>;

    fn prewarm_video_stages(&self, _requests: &[VideoStagePrewarm]) {}

    fn prewarm_gpu_stages(
        &self,
        _device: &wgpu::Device,
        _input: wgpu::TextureFormat,
        _output: wgpu::TextureFormat,
    ) {
    }

    fn set_cache_dir(&self, _dir: Option<std::path::PathBuf>) {}

    fn cancel_prewarm(&self) {}
}

pub struct VideoKit<'a> {
    pub frames: &'a VideoFrames<'a>,
    pub frame_from_path: Option<&'a PathVideoFrames<'a>>,
    pub original_path: Option<&'a PathLookupFn<'a>>,
    pub resolved_path: Option<&'a PathLookupFn<'a>>,
    pub stages: Option<&'a dyn ClipStageProvider>,
    pub queue: Option<&'a wgpu::Queue>,
    pub retime: Option<&'a RetimePasses>,
    /// Fails on a clip whose stabilization or input color has no provider, or whose cleaned piece cannot be read,
    /// instead of drawing it without them.
    pub require_providers: bool,
}

pub struct TransitionKit<'a> {
    pub painter: &'a TransitionPainter,
    pub progress: &'a dyn Fn(&TransitionDraw<'_>, i64) -> f64,
}

pub type PlanEffects<'a> = dyn Fn(&[Effect], f64, f64, f64) -> Option<Vec<Pass>> + 'a;

pub struct EffectKit<'a> {
    pub chain: &'a EffectChain,
    pub effects_for: &'a dyn Fn(&Timeline, &Layer, i64) -> Vec<Effect>,
    pub plan: &'a PlanEffects<'a>,
    pub masks_before: bool,
    /// Draws layer styles; a layer with styles and no styler is an error.
    pub styles: Option<&'a LayerStyler>,
    /// The layers (by their timeline's address and id) whose cross-layer effect inputs are being drawn, so a layer
    /// reading itself, or two layers reading each other, read nothing instead of recursing.
    pub reading: &'a RefCell<Vec<(usize, String)>>,
}

pub struct TextKit<'a> {
    pub queue: &'a wgpu::Queue,
    pub fonts: &'a dyn FontBook,
    pub painter: &'a RefCell<TextPainter>,
    pub place: &'a PlaceText<'a>,
    pub retouch: &'a dyn Fn(&mut TextPaint),
    pub animate: &'a AnimateText<'a>,
}

/// Text measured with the loaded faces, so expressions can call `sourceRectAtTime()`.
impl Measurer for TextKit<'_> {
    fn measure(&self, font: &Font, text: &str, letter_spacing: f64) -> f64 {
        face_for(self.fonts, font)
            .map_or(f64::NAN, |d| measure_text(&d, font, text, letter_spacing))
    }

    fn metrics(&self, font: &Font) -> (f64, f64) {
        face_for(self.fonts, font).map_or((f64::NAN, f64::NAN), |d| d.face.metrics(font.size))
    }
}

/// Text measured with a font book alone (no GPU), for evaluating expressions outside a frame
/// draw: the session's expression reports.
pub struct FontMeasurer<'a>(pub &'a dyn FontBook);

impl Measurer for FontMeasurer<'_> {
    fn measure(&self, font: &Font, text: &str, letter_spacing: f64) -> f64 {
        face_for(self.0, font).map_or(f64::NAN, |d| measure_text(&d, font, text, letter_spacing))
    }

    fn metrics(&self, font: &Font) -> (f64, f64) {
        face_for(self.0, font).map_or((f64::NAN, f64::NAN), |d| d.face.metrics(font.size))
    }
}

/// A text layer's style at a frame: its keyframes and text expressions applied.
pub type AnimateText<'a> =
    dyn Fn(&Scene, &Layer, &TextStyle, i64) -> Result<TextStyle, String> + 'a;

pub fn place_text(
    scene: &Scene,
    layer: &Layer,
    style: &TextStyle,
    frame: i64,
    m: &dyn Measurer,
) -> Result<Option<TextFrame>, ProjectError> {
    text_frame(scene, layer, style, frame, m)
}

pub fn place(
    scene: &Scene,
    layer: &Layer,
    picture: (u32, u32),
    frame: i64,
) -> Result<Option<LayerPlacement>, ProjectError> {
    layer_placement(scene, layer, picture, frame)
}
