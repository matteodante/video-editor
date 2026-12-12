use crate::color_kit::{ColorKit, OutputTarget, Signal};
use crate::render_graph::{PersistentScenePasses, RenderGraphDiagnostics, TwoTierNodeCache};
use crate::retime::RetimePasses;
use crate::text::{Faces, FontBook, face_for, measure_text, paint};
use crate::video::VideoFrame;
use editor_core::compose::{
    Scene, TextFrame, canvas_placement, layer_placement, needs_effect_pass, pin_layer,
    pre_pin_layer_placement, pre_pin_shape_frame, pre_pin_text_frame, shape_frame,
    shape_frame_with_modifiers, text_frame, transition_placement,
};
use editor_core::cube::{
    LOOK_SHAPER_SIZE, encode_look_grid_rgba16f, encode_look_shaper_rgba16f, parse_cube,
};
use editor_core::effects::{DataTextureKind, Effect, Pass, layer_ref};
use editor_core::keyframes::interpolate;
use editor_core::lottie::LottieTiming;
use editor_core::project::{
    ClipLook, Content, Draw, Layer, Project, ProjectError, ShadowPiece, ShadowRange,
    StabilizationSettings, Timeline, TrackMatteMode, TransitionDraw,
};
use editor_core::subtitle::resolve_subtitle_text;
use editor_core::text::{Font, Measurer, TextStyle};
use editor_core::time::{Rate, to_rate};
use editor_core::timeline::layer_styles::any_enabled;
use editor_core::timeline::video::{frame_seconds, source_seconds};
use editor_core::transitions::Property as TransitionProperty;
use editor_gpu::compositing::pin::PinWarper;
use editor_gpu::compositing::{
    CompositeSource, Compositor, LayerPlacement, Picture, StyledPicture,
};
use editor_gpu::effect_chain::{ChainDataTexture, ChainPass, DataBinding, EffectChain};
use editor_gpu::input_color::{InputColorSpace, InputTarget};
use editor_gpu::pool::TexturePool;
use editor_gpu::styles::LayerStyler;
use editor_gpu::text::TextPainter;
use editor_gpu::transitions::TransitionPainter;
use editor_types::property::PropertyId;
use editor_types::text::TextPaint;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Mutex, OnceLock};

struct CachedEncodedLook {
    key: String,
    grid_size: u32,
    grid_min: [f32; 3],
    grid_max: [f32; 3],
    grid_rgba16f: Vec<u16>,
    shaper: Option<([f32; 3], [f32; 3], Vec<u16>)>,
}

fn look_cache() -> &'static Mutex<VecDeque<CachedEncodedLook>> {
    static CACHE: OnceLock<Mutex<VecDeque<CachedEncodedLook>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(VecDeque::with_capacity(8)))
}

fn color_kit_hash(kit: &ColorKit) -> u64 {
    use std::hash::{Hash, Hasher};
    let settings = kit.settings();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    settings.config.hash(&mut hasher);
    settings.working_space.hash(&mut hasher);
    settings.display.hash(&mut hasher);
    settings.view.hash(&mut hasher);
    settings.hdr_view.hash(&mut hasher);
    hasher.finish()
}

fn inline_look_cache_key(look: &ClipLook, cube_text: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    cube_text.hash(&mut hasher);
    format!(
        "look:{}:{}:{}:{:016x}",
        look.id,
        look.blue_fastest,
        cube_text.len(),
        hasher.finish()
    )
}

fn shadow_piece_cache_key(media_id: &str, piece: &ShadowPiece) -> String {
    format!(
        "shadow:{}:{}:{}:{}",
        media_id, piece.job_id, piece.start_frame, piece.frames
    )
}

fn resolve_shadow_piece<'a>(
    shadow_pieces: &'a [ShadowPiece],
    shadow_ranges: &[ShadowRange],
    source_frame_idx: i64,
) -> Option<&'a ShadowPiece> {
    let mut newest_covering: Option<&ShadowPiece> = None;
    for piece in shadow_pieces.iter().rev() {
        let piece_frame = source_frame_idx - piece.start_frame;
        if piece_frame < 0 || piece_frame >= piece.frames {
            continue;
        }
        if !piece.job_id.is_empty()
            && shadow_ranges.iter().any(|r| {
                r.job_id == piece.job_id
                    && r.start_frame <= source_frame_idx
                    && source_frame_idx < r.end_frame
            })
        {
            return Some(piece);
        }
        if newest_covering.is_none() {
            newest_covering = Some(piece);
        }
    }
    newest_covering
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn fetch_video_source_frame(
    kit: &VideoKit<'_>,
    encoder: &mut wgpu::CommandEncoder,
    layer_id: &str,
    media_id: &str,
    orig_path: Option<&Path>,
    shadow_pieces: &[ShadowPiece],
    shadow_ranges: &[ShadowRange],
    source_fps: f64,
    seconds: f64,
) -> Result<Option<VideoFrame>, String> {
    if !shadow_pieces.is_empty()
        && let Some(from_path) = kit.frame_from_path
    {
        let source_rate = to_rate(source_fps);
        let source_frame_idx =
            (seconds * (source_rate.num as f64 / source_rate.den as f64)).round() as i64;
        if let Some(piece) = resolve_shadow_piece(shadow_pieces, shadow_ranges, source_frame_idx)
            && let Some(piece_file) = resolve_shadow_piece_path(piece, orig_path, kit.original_path)
        {
            let piece_start_seconds = frame_seconds(source_rate, piece.start_frame);
            let rel_seconds = (seconds - piece_start_seconds).max(0.0);
            let cache_key = shadow_piece_cache_key(media_id, piece);
            if let Some(frame) = from_path(encoder, layer_id, &cache_key, &piece_file, rel_seconds)
                .map_err(|e| format!("the shadow piece `{layer_id}`: {e}"))?
            {
                return Ok(Some(frame));
            }
        }
    }
    (kit.frames)(encoder, layer_id, media_id, seconds)
        .map_err(|e| format!("the video `{layer_id}`: {e}"))
}

fn apply_inline_look(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    chain: &EffectChain,
    look: &ClipLook,
    cube_text: &str,
    source: &Picture,
    size: (u32, u32),
) -> Result<Picture, String> {
    let cache_key = inline_look_cache_key(look, cube_text);
    let (grid_key, grid_size, grid_min, grid_max, grid_rgba16f, shaper_opt) = {
        let mut cache = look_cache().lock().map_err(|_| "look cache poisoned")?;
        if let Some(pos) = cache.iter().position(|e| e.key == cache_key) {
            let Some(e) = cache.remove(pos) else {
                return Err("look cache index out of bounds".into());
            };
            let tuple = (
                e.key.clone(),
                e.grid_size,
                e.grid_min,
                e.grid_max,
                e.grid_rgba16f.clone(),
                e.shaper.clone(),
            );
            cache.push_back(e);
            tuple
        } else {
            let parsed = parse_cube(cube_text, look.blue_fastest)?;
            let lut3d = parsed
                .lut3d
                .ok_or_else(|| format!("look `{}` has no LUT_3D_SIZE", look.id))?;
            let grid_rgba16f = encode_look_grid_rgba16f(&lut3d);
            let shaper = parsed
                .shaper
                .as_ref()
                .map(|s| (s.domain_min, s.domain_max, encode_look_shaper_rgba16f(s)));
            let entry = CachedEncodedLook {
                key: cache_key.clone(),
                grid_size: lut3d.size,
                grid_min: lut3d.domain_min,
                grid_max: lut3d.domain_max,
                grid_rgba16f: grid_rgba16f.clone(),
                shaper: shaper.clone(),
            };
            if cache.len() >= 8 {
                cache.pop_front();
            }
            cache.push_back(entry);
            (
                cache_key,
                lut3d.size,
                lut3d.domain_min,
                lut3d.domain_max,
                grid_rgba16f,
                shaper,
            )
        }
    };
    let (has_shaper, s_min, s_max, shaper_words) = match &shaper_opt {
        Some((mn, mx, words)) => (1.0f32, *mn, *mx, Some(words)),
        None => (0.0f32, [0.0f32; 3], [1.0f32; 3], None),
    };
    let uniforms: [f32; 16] = [
        grid_min[0],
        grid_min[1],
        grid_min[2],
        look.intensity as f32,
        grid_max[0],
        grid_max[1],
        grid_max[2],
        grid_size as f32,
        s_min[0],
        s_min[1],
        s_min[2],
        has_shaper,
        s_max[0],
        s_max[1],
        s_max[2],
        0.0,
    ];
    let grid_key_3d = format!("{grid_key}:3d");
    let shaper_key = format!("{grid_key}:shaper");
    chain.apply_look(
        device,
        encoder,
        source,
        size,
        &uniforms,
        ChainDataTexture {
            dimension: DataBinding::D3,
            key: &grid_key_3d,
            width: grid_size,
            height: grid_size,
            depth: grid_size,
            rgba16f: &grid_rgba16f,
        },
        shaper_words.map(|words| ChainDataTexture {
            dimension: DataBinding::D2,
            key: &shaper_key,
            width: LOOK_SHAPER_SIZE as u32,
            height: 1,
            depth: 1,
            rgba16f: words,
        }),
    )
}

#[derive(Clone)]
pub enum Source {
    Media(String),
    Drawn(Rc<Picture>),
    /// A layer with layer styles, left for the compositor to style as it draws it ([`StyledPicture`]): its underlying
    /// texture is inaccessible outside `editor-gpu`, so only the compositor's layer passes can read it via
    /// [`CompositeSource`].
    Styled(Rc<StyledPicture>),
}

/// How [`FrameDrawer::finish_layer`] obtains a layer's track matte picture.
pub(crate) enum MatteInput<'m> {
    /// Resolve the track matte on demand from `scene.timeline` (outside the render graph).
    OnDemand,
    /// Use a pre-evaluated track matte picture (`None` = empty matte) with `mode`.
    Resolved(Option<&'m Picture>, TrackMatteMode),
    /// Do not apply a track matte.
    None,
}

/// Callback invoked with the concrete pre-style canvas picture (after effects, before style
/// deferral) so the render-graph node cache can store it.
pub(crate) type PreStyleCanvasHook<'a> = &'a mut dyn FnMut(&mut wgpu::CommandEncoder, &Picture);

/// Options controlling the shared per-layer pipeline in [`FrameDrawer::finish_layer`].
#[derive(Clone, Copy)]
pub(crate) struct LayerFinishOptions {
    pub frame: i64,
    pub omit_guide_layers: bool,
    /// Strip layer masks and reset blend mode to Normal (for transition participants).
    pub strip_masks_and_blend: bool,
}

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
    pub project_size: (u32, u32),
    pub framing: Option<(f64, f64)>,
    pub settings: &'a StabilizationSettings,
}

pub type StageOutput = Option<(Picture, (u32, u32))>;

pub type PathLookupFn<'a> = dyn Fn(&str) -> Option<PathBuf> + 'a;

#[derive(Clone, Debug, PartialEq)]
pub struct VideoStagePrewarm {
    pub original_path: PathBuf,
    pub source_rate: Rate,
    pub project_size: (u32, u32),
    pub settings: StabilizationSettings,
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
}

fn is_safe_rel_piece_path(p: &Path) -> bool {
    let mut has_component = false;
    for comp in p.components() {
        match comp {
            std::path::Component::Normal(_) => has_component = true,
            _ => return false,
        }
    }
    has_component
}

fn is_single_file_name(name: &str) -> bool {
    !name.is_empty() && !name.contains('\0') && !name.contains('/') && !name.contains('\\') && {
        let mut comps = Path::new(name).components();
        matches!(comps.next(), Some(std::path::Component::Normal(_))) && comps.next().is_none()
    }
}

fn resolve_shadow_piece_path(
    piece: &ShadowPiece,
    orig_path: Option<&Path>,
    lookup: Option<&PathLookupFn<'_>>,
) -> Option<PathBuf> {
    if let Some(lookup) = lookup {
        if let Some(rel) = piece.path.as_deref()
            && is_safe_rel_piece_path(Path::new(rel))
            && let Some(p) = lookup(rel).filter(|p| p.is_file())
        {
            return Some(p);
        }
        if !piece.job_id.is_empty()
            && let Some(p) = lookup(&piece.job_id).filter(|p| p.is_file())
        {
            return Some(p);
        }
    }
    if let Some(raw) = piece.path.as_deref() {
        let p = Path::new(raw);
        if is_safe_rel_piece_path(p)
            && let Some(orig) = orig_path
        {
            let mut dir = orig.parent();
            for _ in 0..3 {
                let Some(base) = dir else { break };
                let candidate = base.join(p);
                if candidate.is_file() {
                    return Some(candidate);
                }
                dir = base.parent();
            }
        }
    }
    if let (Some(name), Some(orig)) = (piece.file_name.as_deref(), orig_path)
        && is_single_file_name(name)
        && let Some(dir) = orig.parent()
    {
        for sub in [dir.to_path_buf(), dir.join("shadow")] {
            let candidate = sub.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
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

pub struct FrameDrawer<'a, 'k> {
    pub device: &'a wgpu::Device,
    pub queue: Option<&'a wgpu::Queue>,
    pub compositor: &'a Compositor,
    pub format: wgpu::TextureFormat,
    pub project: &'a Project,
    pub pictures: &'a Pictures<'a>,
    pub place: &'a Place<'a>,
    pub text: Option<&'a TextKit<'k>>,
    pub lottie: Option<&'a LottieFrames<'a>>,
    pub transitions: Option<&'a TransitionKit<'a>>,
    pub effects: Option<&'a EffectKit<'a>>,
    pub pin: Option<&'a PinWarper>,
    pub video: Option<&'a VideoKit<'a>>,
    pub media_paths: Option<&'a HashMap<String, PathBuf>>,
    pub node_cache: Option<&'a TwoTierNodeCache>,
    /// The project's colour management (`None` for a project without it): each leaf layer enters its working space
    /// and [`FrameDrawer::composite_frame`] renders the frame for its target.
    pub color: Option<&'a ColorKit>,
}

pub type ResolvedLayer<'b> = (LayerPlacement, CompositeSource<'b>, Option<&'b Picture>);

#[derive(Clone)]
pub struct PlacedLayer {
    pub placement: LayerPlacement,
    pub source: Source,
    pub mask: Option<Rc<Picture>>,
}

impl<'a, 'k> FrameDrawer<'a, 'k> {
    pub fn layers(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: i64,
    ) -> Result<Vec<PlacedLayer>, String> {
        let size = (self.project.width, self.project.height);
        Ok(self.layers_with_diagnostics(encoder, frame, size, false)?.0)
    }

    pub fn layers_at(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: i64,
        size: (u32, u32),
    ) -> Result<Vec<PlacedLayer>, String> {
        Ok(self.layers_with_diagnostics(encoder, frame, size, false)?.0)
    }

    pub fn layers_for_export(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: i64,
    ) -> Result<Vec<PlacedLayer>, String> {
        let size = (self.project.width, self.project.height);
        Ok(self.layers_with_diagnostics(encoder, frame, size, true)?.0)
    }

    pub fn layers_at_for_export(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: i64,
        size: (u32, u32),
    ) -> Result<Vec<PlacedLayer>, String> {
        Ok(self.layers_with_diagnostics(encoder, frame, size, true)?.0)
    }

    pub fn layers_with_diagnostics(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: i64,
        size: (u32, u32),
        omit_guide_layers: bool,
    ) -> Result<(Vec<PlacedLayer>, RenderGraphDiagnostics), String> {
        crate::render_graph::execute_scene(self, encoder, frame, size, omit_guide_layers)
    }

    /// Evaluates the scene reusing caller-owned [`PersistentScenePasses`] (3D renderer/cache,
    /// particles, warps, OFX/WASM plugin pools) with optional 3D camera view options.
    pub fn layers_with_passes(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: i64,
        size: (u32, u32),
        omit_guide_layers: bool,
        view_options: crate::render_graph::Scene3dViewOptions,
        passes: Option<&PersistentScenePasses>,
    ) -> Result<(Vec<PlacedLayer>, RenderGraphDiagnostics), String> {
        crate::render_graph::execute_scene_with_passes(
            self,
            encoder,
            frame,
            size,
            omit_guide_layers,
            view_options,
            passes,
        )
    }

    /// Renders the scene from a specific 3D multi-camera view (`ActiveCamera`, `Top`, `Front`,
    /// `Left`, `Right`, `CustomView1`..`CustomView3`) with optional wireframe/frustum overlays.
    pub fn layers_for_camera_view(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: i64,
        size: (u32, u32),
        omit_guide_layers: bool,
        options: crate::render_graph::Scene3dViewOptions,
    ) -> Result<(Vec<PlacedLayer>, RenderGraphDiagnostics), String> {
        self.layers_with_passes(encoder, frame, size, omit_guide_layers, options, None)
    }

    /// A leaf layer's picture (`size` texels holding `signal`) in a colour-managed project's working space; the
    /// picture itself in a project without colour management, or where `signal` is `None` (already there).
    fn picture_in_working_space(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        picture: Rc<Picture>,
        size: (u32, u32),
        signal: Option<Signal>,
    ) -> Result<Rc<Picture>, String> {
        let (Some(kit), Some(signal)) = (self.color, signal) else {
            return Ok(picture);
        };
        let queue = self
            .queue
            .ok_or("a colour-managed project, with no GPU queue to bake its transforms")?;
        Ok(Rc::new(kit.to_working(
            self.device,
            queue,
            encoder,
            self.compositor.pool(),
            &picture,
            size,
            self.format,
            signal,
        )?))
    }

    /// Composites `layers` over `background` (display codes; in a colour-managed project, brought into the working
    /// space) onto `canvas`, without an output transform: a frame still in the working space.
    pub fn composite_over_background(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        canvas: &wgpu::Texture,
        background: [u8; 3],
        layers: &[ResolvedLayer<'_>],
    ) -> Result<(), String> {
        match self.color {
            None => {
                self.compositor
                    .encode_layers(self.device, encoder, canvas, background, layers);
            }
            Some(kit) => self.compositor.encode_layers_over(
                self.device,
                encoder,
                canvas,
                kit.background(background)?,
                layers,
            ),
        }
        Ok(())
    }

    /// The finished frame: `layers` composited over the project background onto `canvas`. A colour-managed project
    /// composites in its working space and renders the result for `target` through its output transform; a project
    /// without colour management draws exactly as [`Compositor::encode_layers`] does and ignores `target`.
    pub fn composite_frame(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        canvas: &wgpu::Texture,
        layers: &[ResolvedLayer<'_>],
        target: OutputTarget,
    ) -> Result<(), String> {
        let background = self.project.background;
        let Some(kit) = self.color else {
            return self.composite_over_background(encoder, canvas, background, layers);
        };
        let queue = self
            .queue
            .ok_or("a colour-managed project, with no GPU queue to bake its transforms")?;
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let working = self.compositor.pool().take(
            self.device,
            "working-space frame",
            (canvas.width(), canvas.height()),
            self.format,
            usage,
        );
        self.composite_over_background(encoder, working.texture(), background, layers)?;
        let view = working.texture().create_view(&Default::default());
        kit.to_target(self.device, queue, encoder, &view, canvas, target)
    }

    pub(crate) fn rasterize_mask(
        &self,
        masks: &editor_types::compose::MaskSet,
        size: (u32, u32),
    ) -> Result<Option<Rc<Picture>>, String> {
        if masks.count == 0 {
            return Ok(None);
        }
        let Some(kit) = self.text else {
            return Ok(None);
        };
        let pic = kit
            .painter
            .borrow_mut()
            .rasterize_masks(self.device, kit.queue, masks, size)?;
        Ok(pic.map(Rc::new))
    }

    /// One drawn layer alone on a canvas-size picture, straight colour, in one pass (its blend mode not applied); a
    /// layer that already covers the canvas exactly is that picture.
    pub(crate) fn place_on_canvas(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        drawn: &(LayerPlacement, Source),
        size: (u32, u32),
    ) -> Result<Rc<Picture>, String> {
        if let Some(picture) = Self::covering(std::slice::from_ref(drawn), size) {
            return Ok(picture);
        }
        let (placement, source) = drawn;
        if let Some(picture) = self.covering_picture((placement, source), size) {
            return Ok(Rc::new(picture));
        }
        let mask = self.rasterize_mask(&placement.masks, size)?;
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let target =
            self.compositor
                .pool()
                .take(self.device, "placed layer", size, self.format, usage);
        self.compositor.encode_placed(
            self.device,
            encoder,
            target.texture(),
            (placement, self.resolve_source(source)?, mask.as_deref()),
        );
        Ok(Rc::new(Picture::from_pooled(target)))
    }

    /// The picture of `raw`'s one layer when it is drawn at the canvas's exact size and place, untouched.
    fn covering(raw: &[(LayerPlacement, Source)], size: (u32, u32)) -> Option<Rc<Picture>> {
        if raw.len() == 1
            && let (p, Source::Drawn(pic)) = &raw[0]
            && untouched(p, size)
        {
            return Some(Rc::clone(pic));
        }
        None
    }

    /// The picture of a layer drawn untouched at the canvas's exact size and place from a picture of exactly the
    /// canvas's size: the same pixels a placement pass would write, without the pass.
    fn covering_picture(
        &self,
        (placement, source): (&LayerPlacement, &Source),
        size: (u32, u32),
    ) -> Option<Picture> {
        if !untouched(placement, size) || placement.mip_level != 0 {
            return None;
        }
        match source {
            Source::Media(id) => {
                let (picture, dims) = (self.pictures)(id)?;
                (dims == size).then(|| picture.clone())
            }
            Source::Drawn(picture) => picture
                .texture()
                .is_some_and(|t| (t.width(), t.height()) == size)
                .then(|| Picture::clone(picture)),
            Source::Styled(_) => None,
        }
    }

    pub(crate) fn flush_layers_to_picture(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        raw: &[(LayerPlacement, Source)],
        size: (u32, u32),
    ) -> Result<Rc<Picture>, String> {
        if let Some(picture) = Self::covering(raw, size) {
            return Ok(picture);
        }
        let mut prepared = Vec::with_capacity(raw.len());
        for (placement, source) in raw {
            let mask = self.rasterize_mask(&placement.masks, size)?;
            prepared.push((placement.clone(), source, mask));
        }
        let resolved: Vec<ResolvedLayer<'_>> = prepared
            .iter()
            .map(|(p, s, m)| Ok((p.clone(), self.resolve_source(s)?, m.as_deref())))
            .collect::<Result<_, String>>()?;
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let target = self.compositor.pool().take(
            self.device,
            "adjustment composite",
            size,
            self.format,
            usage,
        );
        self.compositor
            .encode_picture_layers(self.device, encoder, target.texture(), &resolved);
        Ok(Rc::new(Picture::from_pooled(target)))
    }

    fn scene_layers_mode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        frame: i64,
        omit_guide_layers: bool,
    ) -> Result<Vec<PlacedLayer>, String> {
        let mut raw = Vec::new();
        let draws = if omit_guide_layers {
            scene.timeline.draws_for_export(frame)
        } else {
            scene.timeline.draws_at(frame)
        };
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
        for draw in &draws {
            match draw {
                Draw::Layer(layer) => {
                    let mut drawn = Vec::new();
                    self.draw_layer(encoder, scene, layer, frame, omit_guide_layers, &mut drawn)?;
                    raw.extend(self.finish_layer(
                        encoder,
                        scene,
                        layer,
                        drawn,
                        MatteInput::OnDemand,
                        LayerFinishOptions {
                            frame,
                            omit_guide_layers,
                            strip_masks_and_blend: false,
                        },
                        None,
                    )?);
                }
                Draw::Transition(t) => {
                    raw.push(self.transition(encoder, scene, t, frame, omit_guide_layers)?);
                }
                Draw::Adjustment(adj) => {
                    let effects = scene.timeline.adjustment_effects(adj, frame);
                    if effects.is_empty() || raw.is_empty() {
                        continue;
                    }
                    let below_pic = self.flush_layers_to_picture(encoder, &raw, size)?;
                    raw.clear();
                    let result = self.run_effect_chain(
                        encoder,
                        scene,
                        &adj.id,
                        &below_pic,
                        &effects,
                        (frame, omit_guide_layers),
                    )?;
                    let (w, h) = (scene.canvas.0 as f32, scene.canvas.1 as f32);
                    let placement = LayerPlacement {
                        to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
                        media: [0.0, 0.0, w, h],
                        viewport: [0.0, 0.0, w, h],
                        opacity: 1.0,
                        blend_mode: 0,
                        rounded: None,
                        mip_level: 0,
                        feather: [0.0; 4],
                        masks: Default::default(),
                    };
                    raw.push((placement, Source::Drawn(Rc::new(result))));
                }
            }
        }
        raw.into_iter()
            .map(|(placement, source)| {
                let mask = self.rasterize_mask(&placement.masks, size)?;
                Ok(PlacedLayer {
                    placement,
                    source,
                    mask,
                })
            })
            .collect()
    }

    /// Shared per-layer finishing sequence: optional mask/blend stripping, track matte, effects,
    /// optional pre-style canvas caching hook, and deferred layer styles.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn finish_layer(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        raw: Vec<(LayerPlacement, Source)>,
        matte: MatteInput<'_>,
        options: LayerFinishOptions,
        on_pre_style_canvas: Option<PreStyleCanvasHook<'_>>,
    ) -> Result<Vec<(LayerPlacement, Source)>, String> {
        self.finish_layer_with_passes(
            encoder,
            scene,
            layer,
            raw,
            matte,
            options,
            on_pre_style_canvas,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn finish_layer_with_passes(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        mut raw: Vec<(LayerPlacement, Source)>,
        matte: MatteInput<'_>,
        options: LayerFinishOptions,
        on_pre_style_canvas: Option<PreStyleCanvasHook<'_>>,
        passes: Option<&PersistentScenePasses>,
    ) -> Result<Vec<(LayerPlacement, Source)>, String> {
        if raw.is_empty() {
            return Ok(raw);
        }
        if options.strip_masks_and_blend {
            for (p, _) in &mut raw {
                p.masks = Default::default();
            }
        }
        let effects = self.layer_effects(scene, layer, options.frame);
        let effects_follow = needs_effect_pass(layer, &effects);
        let has_styles = any_enabled(&layer.layer_styles);
        // When styles are enabled, hold the layer's opacity out through matte/effects so the
        // pre-style canvas is always at full opacity (matching the node cache contract) and
        // `LayerStyler::defer` scales the styled result uniformly by `styled_opacity`.
        let styled_opacity = if has_styles {
            let opacity = raw.last().map_or(1.0, |(p, _)| p.opacity);
            for (p, _) in &mut raw {
                p.opacity = 1.0;
            }
            opacity
        } else {
            1.0
        };
        raw = match matte {
            MatteInput::OnDemand => self.track_matted_now(
                encoder,
                scene,
                layer,
                raw,
                (options.frame, options.omit_guide_layers, effects_follow),
            )?,
            MatteInput::Resolved(picture, mode) => {
                self.apply_track_matte(encoder, scene, layer, raw, picture, mode, effects_follow)?
            }
            MatteInput::None => raw,
        };
        if effects_follow && let Some(drawn) = raw.pop() {
            let mut effected = self.finish_effects_and_styles_with_passes(
                encoder,
                scene,
                layer,
                drawn,
                &effects,
                styled_opacity,
                options.frame,
                options.omit_guide_layers,
                on_pre_style_canvas,
                passes,
            )?;
            if options.strip_masks_and_blend {
                effected.0.masks = Default::default();
                effected.0.blend_mode = 0;
            }
            raw.push(effected);
        }
        Ok(raw)
    }

    pub(crate) fn resolve_source<'b>(
        &'b self,
        source: &'b Source,
    ) -> Result<CompositeSource<'b>, String> {
        match source {
            Source::Media(id) => Ok(CompositeSource::Picture(
                (self.pictures)(id)
                    .ok_or_else(|| format!("the media `{id}` is not loaded"))?
                    .0,
            )),
            Source::Drawn(p) => Ok(CompositeSource::Picture(p)),
            Source::Styled(s) => Ok(CompositeSource::Styled(s)),
        }
    }

    pub(crate) fn resolve_picture<'b>(&'b self, source: &'b Source) -> Result<&'b Picture, String> {
        match source {
            Source::Media(id) => Ok((self.pictures)(id)
                .ok_or_else(|| format!("the media `{id}` is not loaded"))?
                .0),
            Source::Drawn(p) => Ok(p),
            Source::Styled(_) => Err("a styled picture can only be read by the compositor".into()),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn finish_media_layer(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        size: (u32, u32),
        source: Source,
        frame: i64,
        out: &mut Vec<(LayerPlacement, Source)>,
    ) -> Result<(), String> {
        if layer.pin.is_none() {
            if let Some(p) = (self.place)(scene, layer, size, frame).map_err(|e| e.0)? {
                out.push((p, source));
            }
            return Ok(());
        }
        let warper = self
            .pin
            .ok_or("a corner-pinned layer, with no corner pin shader loaded")?;
        let Some(pinned) = pin_layer(scene, layer, Some(size), None, frame).map_err(|e| e.0)?
        else {
            return Ok(());
        };
        let canvas = (scene.canvas.0 as u32, scene.canvas.1 as u32);
        let warped = if pinned.needs_pre_bake {
            let Some(mut pre_p) =
                pre_pin_layer_placement(scene, layer, size, frame).map_err(|e| e.0)?
            else {
                return Ok(());
            };
            let max_dim = self.device.limits().max_texture_dimension_2d.min(8192);
            let pre_size = (
                (pinned.mesh.size[0].ceil().max(1.0) as u32).min(max_dim),
                (pinned.mesh.size[1].ceil().max(1.0) as u32).min(max_dim),
            );
            pre_p.to_layer[2] += pinned.mesh.origin[0];
            pre_p.to_layer[5] += pinned.mesh.origin[1];
            let usage =
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let pre_target = self.compositor.pool().take(
                self.device,
                "pin pre-bake",
                pre_size,
                self.format,
                usage,
            );
            let pic = self.resolve_picture(&source)?;
            self.compositor.encode_picture(
                self.device,
                encoder,
                pre_target.texture(),
                &[(pre_p, pic)],
            );
            let pre_pic = Picture::from_pooled(pre_target);
            warper.warp(self.device, encoder, &pre_pic, &pinned.mesh, canvas)
        } else {
            let pic = self.resolve_picture(&source)?;
            warper.warp(self.device, encoder, pic, &pinned.mesh, canvas)
        };
        out.push((pinned.placement, Source::Drawn(Rc::new(warped))));
        Ok(())
    }

    pub(crate) fn draw_layer(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        frame: i64,
        omit_guide_layers: bool,
        out: &mut Vec<(LayerPlacement, Source)>,
    ) -> Result<(), String> {
        match &layer.content {
            Content::Null | Content::GltfModel(_) => {}
            Content::Image { media_id, .. } => {
                let (picture, size) = (self.pictures)(media_id)
                    .ok_or_else(|| format!("the media `{media_id}` is not loaded"))?;
                let source = if let Some(kit) = self.color {
                    let kit_hash = color_kit_hash(kit);
                    let converted = if let Some(cached) = self
                        .compositor
                        .cached_converted_still(media_id, kit_hash, picture, size)
                    {
                        cached
                    } else {
                        let queue = self.queue.ok_or(
                            "a colour-managed project, with no GPU queue to bake its transforms",
                        )?;
                        let in_working = kit.to_working(
                            self.device,
                            queue,
                            encoder,
                            self.compositor.pool(),
                            picture,
                            size,
                            self.format,
                            Signal::Sdr,
                        )?;
                        let mipped = self.compositor.build_mip_chain(
                            self.device,
                            encoder,
                            &in_working,
                            size,
                        );
                        self.compositor.store_converted_still(
                            media_id,
                            kit_hash,
                            picture,
                            size,
                            mipped.clone(),
                        );
                        mipped
                    };
                    Source::Drawn(Rc::new(converted))
                } else {
                    Source::Media(media_id.clone())
                };
                self.finish_media_layer(encoder, scene, layer, size, source, frame, out)?;
            }
            Content::Composition { .. } => {
                let Some((inner, local)) = scene.inside(self.project, layer, frame) else {
                    return Ok(());
                };
                let size = (inner.canvas.0 as u32, inner.canvas.1 as u32);
                if layer.pin.is_none()
                    && (self.place)(scene, layer, size, frame)
                        .map_err(|e| e.0)?
                        .is_none()
                {
                    return Ok(());
                }
                let children = self.scene_layers_mode(encoder, &inner, local, omit_guide_layers)?;
                let usage =
                    wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
                let target = self.compositor.pool().take(
                    self.device,
                    "sub-composition",
                    size,
                    self.format,
                    usage,
                );
                let refs = self.resolve(&children)?;
                self.compositor.encode_picture_layers(
                    self.device,
                    encoder,
                    target.texture(),
                    &refs,
                );
                let picture = Picture::from_pooled(target);
                self.finish_media_layer(
                    encoder,
                    scene,
                    layer,
                    size,
                    Source::Drawn(Rc::new(picture)),
                    frame,
                    out,
                )?;
            }
            Content::Video {
                media_id,
                clip,
                input_color,
                look,
                stabilization,
                motion_blur,
                shadow_pieces,
                shadow_ranges,
                ..
            } => {
                let kit = self.video.ok_or("a video layer, with no video decoder")?;
                let seconds = source_seconds(clip, frame, scene.fps);
                let orig_path = kit.original_path.and_then(|f| f(media_id));
                let resolve_framing = |stab: &StabilizationSettings| {
                    let rel_frame = (frame - layer.from) as f64;
                    scene.timeline.keyframes(&layer.id).map_or_else(
                        || match (stab.framing_x, stab.framing_y) {
                            (None, None) => None,
                            (x, y) => Some((x.unwrap_or(0.0), y.unwrap_or(0.0))),
                        },
                        |kf| {
                            let x_lane = kf.lane(&PropertyId::FramingX);
                            let y_lane = kf.lane(&PropertyId::FramingY);
                            let fx = if x_lane.is_empty() {
                                stab.framing_x.unwrap_or(0.0)
                            } else {
                                interpolate(x_lane, rel_frame, stab.framing_x.unwrap_or(0.0))
                            };
                            let fy = if y_lane.is_empty() {
                                stab.framing_y.unwrap_or(0.0)
                            } else {
                                interpolate(y_lane, rel_frame, stab.framing_y.unwrap_or(0.0))
                            };
                            if fx == 0.0 && fy == 0.0 {
                                None
                            } else {
                                Some((fx, fy))
                            }
                        },
                    )
                };

                let _resolved_path = kit.resolved_path.and_then(|f| f(media_id));
                let framing = stabilization.as_deref().and_then(resolve_framing);

                let mut picture: Rc<Picture>;
                let mut _backing_texture: Option<Rc<wgpu::Texture>> = None;
                let mut working_size: (u32, u32);
                let mut staged_size: Option<(u32, u32)> = None;
                let offline: bool;
                let mut input_color_applied = false;
                let mut signal: Option<Signal>;

                if let (Some(mb), Some(retime)) = (motion_blur, kit.retime) {
                    let Some(retimed) = retime.render_video_layer(
                        self.device,
                        self.queue.or(kit.queue),
                        encoder,
                        self.compositor.pool(),
                        kit,
                        self.effects,
                        self.color,
                        &layer.id,
                        media_id,
                        orig_path.as_deref(),
                        clip,
                        (self.project.width, self.project.height),
                        scene.fps,
                        frame,
                        stabilization.as_deref(),
                        framing,
                        input_color.as_deref(),
                        shadow_pieces,
                        shadow_ranges,
                        mb,
                    )?
                    else {
                        return Ok(());
                    };
                    picture = retimed.picture;
                    working_size = retimed.size;
                    offline = retimed.offline;
                    staged_size = retimed.staged.then_some(retimed.size);
                    input_color_applied = retimed.input_color_applied;
                    signal = retimed.signal;
                } else {
                    let source_fps = clip.source_fps.unwrap_or(scene.fps).max(1.0);
                    let Some(video) = fetch_video_source_frame(
                        kit,
                        encoder,
                        &layer.id,
                        media_id,
                        orig_path.as_deref(),
                        shadow_pieces,
                        shadow_ranges,
                        source_fps,
                        seconds,
                    )?
                    else {
                        return Ok(());
                    };
                    picture = video.picture;
                    _backing_texture = video.texture;
                    working_size = video.size;
                    offline = video.offline;
                    signal = Some(video.signal);
                    if !offline
                        && let Some(stab) = stabilization.as_deref()
                        && stab.enabled
                        && let (Some(src_tex), Some(stages), Some(queue), Some(original)) = (
                            _backing_texture.as_deref(),
                            kit.stages,
                            kit.queue,
                            orig_path.as_deref(),
                        )
                    {
                        let req = VideoStageRequest {
                            layer_id: &layer.id,
                            media_id,
                            original_path: original,
                            source_frame: seconds * source_fps,
                            source_rate: clip
                                .source_fps
                                .map(to_rate)
                                .unwrap_or_else(|| to_rate(scene.fps)),
                            input_size: working_size,
                            project_size: (self.project.width, self.project.height),
                            framing,
                            settings: stab,
                        };
                        if let Some((out_pic, out_dim)) = stages.apply_video_stage(
                            self.device,
                            queue,
                            encoder,
                            self.compositor.pool(),
                            self.format,
                            src_tex,
                            &req,
                        )? {
                            picture = Rc::new(out_pic);
                            _backing_texture = None;
                            working_size = out_dim;
                            staged_size = Some(out_dim);
                        }
                    }
                }
                if !offline
                    && !input_color_applied
                    && let (Some(color_id), Some(fx_kit)) = (input_color, self.effects)
                    && let Some(space) = fx_kit.chain.color_spaces().get(color_id)
                {
                    if let Some(color_kit) = self.color
                        && let Some(ocio_name) = space.ocio_space()
                        && color_kit.has_space(ocio_name)
                    {
                        let queue = self.queue.or(kit.queue).ok_or(
                            "a colour-managed project, with no GPU queue to bake its transforms",
                        )?;
                        picture = Rc::new(color_kit.to_working_from_space(
                            self.device,
                            queue,
                            encoder,
                            self.compositor.pool(),
                            &picture,
                            working_size,
                            self.format,
                            ocio_name,
                        )?);
                        _backing_texture = None;
                        signal = None;
                    } else {
                        picture = Rc::new(fx_kit.chain.apply_input_color(
                            self.device,
                            encoder,
                            &picture,
                            working_size,
                            space.as_ref(),
                        )?);
                        _backing_texture = None;
                        signal = Self::declared_signal(space.as_ref());
                    }
                }
                if input_color_applied
                    && signal.is_some()
                    && let (Some(color_id), Some(fx_kit)) = (input_color, self.effects)
                    && let Some(space) = fx_kit.chain.color_spaces().get(color_id)
                {
                    signal = Self::declared_signal(space.as_ref());
                }
                if offline {
                    signal = Some(Signal::Sdr);
                }
                if !offline
                    && let (Some(look), Some(fx_kit)) = (look, self.effects)
                    && let Some(cube_text) = &look.cube
                    && look.intensity > 0.0
                {
                    let (look_input, next_signal) = match (self.color, signal) {
                        (Some(kit), Some(hdr @ (Signal::Pq | Signal::Hlg))) => {
                            // Never apply an SDR .cube look on raw BT.2020 PQ/HLG codes before
                            // the OCIO input transform: enter the working space first, tone-map
                            // to SDR display codes for the look, then re-enter the working space.
                            let queue = self.queue.ok_or(
                                "a colour-managed project, with no GPU queue to bake its transforms",
                            )?;
                            let in_working = kit.to_working(
                                self.device,
                                queue,
                                encoder,
                                self.compositor.pool(),
                                &picture,
                                working_size,
                                self.format,
                                hdr,
                            )?;
                            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
                                | wgpu::TextureUsages::TEXTURE_BINDING;
                            let sdr = self.compositor.pool().take(
                                self.device,
                                "hdr look sdr",
                                working_size,
                                self.format,
                                usage,
                            );
                            kit.to_target(
                                self.device,
                                queue,
                                encoder,
                                in_working.level(0),
                                sdr.texture(),
                                OutputTarget::Sdr,
                            )?;
                            (Rc::new(Picture::from_pooled(sdr)), Some(Signal::Sdr))
                        }
                        (Some(kit), None) => {
                            // Already in scene-linear working space: tone-map to SDR display codes
                            // for the SDR .cube look, then re-enter the working space.
                            let queue = self.queue.ok_or(
                                "a colour-managed project, with no GPU queue to bake its transforms",
                            )?;
                            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
                                | wgpu::TextureUsages::TEXTURE_BINDING;
                            let sdr = self.compositor.pool().take(
                                self.device,
                                "scene-linear look sdr",
                                working_size,
                                self.format,
                                usage,
                            );
                            kit.to_target(
                                self.device,
                                queue,
                                encoder,
                                picture.level(0),
                                sdr.texture(),
                                OutputTarget::Sdr,
                            )?;
                            (Rc::new(Picture::from_pooled(sdr)), Some(Signal::Sdr))
                        }
                        _ => (picture, signal),
                    };
                    picture = Rc::new(apply_inline_look(
                        self.device,
                        encoder,
                        fx_kit.chain,
                        look,
                        cube_text,
                        &look_input,
                        working_size,
                    )?);
                    _backing_texture = None;
                    signal = next_signal;
                }
                picture = self.picture_in_working_space(encoder, picture, working_size, signal)?;
                let placement_size = if offline {
                    working_size
                } else if let Some(out_dim) = staged_size {
                    out_dim
                } else {
                    layer
                        .source_size
                        .map(|(w, h)| (w.round().max(1.0) as u32, h.round().max(1.0) as u32))
                        .unwrap_or(working_size)
                };
                self.finish_media_layer(
                    encoder,
                    scene,
                    layer,
                    placement_size,
                    Source::Drawn(picture),
                    frame,
                    out,
                )?;
            }
            Content::Lottie { media_id, timing } => {
                let frames = self.lottie.ok_or("a Lottie layer, with no Lottie player")?;
                let (w, h) = layer
                    .source_size
                    .ok_or("a Lottie layer without its raster's size")?;
                let size = (w as u32, h as u32);
                if layer.pin.is_none()
                    && (self.place)(scene, layer, size, frame)
                        .map_err(|e| e.0)?
                        .is_none()
                {
                    return Ok(());
                }
                let picture = frames(media_id, timing, frame - layer.from, scene.fps, size)
                    .map_err(|e| format!("the Lottie `{}`: {e}", layer.id))?;
                let picture =
                    self.picture_in_working_space(encoder, picture, size, Some(Signal::Sdr))?;
                self.finish_media_layer(
                    encoder,
                    scene,
                    layer,
                    size,
                    Source::Drawn(picture),
                    frame,
                    out,
                )?;
            }
            Content::Text(style) => {
                self.draw_text_style(encoder, scene, layer, style, frame, true, out)?;
            }
            Content::Subtitle(seg) => {
                if let Some(style) = resolve_subtitle_text(seg, frame, layer.from, scene.fps) {
                    self.draw_text_style(encoder, scene, layer, &style, frame, false, out)?;
                }
            }
            Content::Shape(style) => {
                let kit = self
                    .text
                    .ok_or("a vector shape layer, with no Vello painter loaded")?;
                let is_pinned = layer.pin.is_some();
                let modifiers =
                    editor_core::shape::shape_modifiers_from_metadata(layer.metadata.as_ref());
                let placed = if is_pinned {
                    pre_pin_shape_frame(scene, layer, style, frame)
                } else if !modifiers.is_empty() {
                    shape_frame_with_modifiers(
                        scene,
                        layer,
                        style,
                        &[],
                        &modifiers,
                        layer.auto_orient,
                        frame,
                    )
                } else {
                    shape_frame(scene, layer, style, frame)
                }
                .map_err(|e| e.0)?;
                let Some((placement, draws)) = placed else {
                    return Ok(());
                };
                let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
                if is_pinned {
                    let warper = self
                        .pin
                        .ok_or("a corner-pinned layer, with no corner pin shader loaded")?;
                    let Some(pinned) =
                        pin_layer(scene, layer, None, None, frame).map_err(|e| e.0)?
                    else {
                        return Ok(());
                    };
                    let max_dim = self.device.limits().max_texture_dimension_2d.min(8192);
                    let pre_size = (
                        (pinned.mesh.size[0].ceil().max(1.0) as u32).min(max_dim),
                        (pinned.mesh.size[1].ceil().max(1.0) as u32).min(max_dim),
                    );
                    let picture =
                        kit.painter
                            .borrow_mut()
                            .paint(self.device, kit.queue, &draws, pre_size)?;
                    let picture = self.picture_in_working_space(
                        encoder,
                        Rc::new(picture),
                        pre_size,
                        Some(Signal::Sdr),
                    )?;
                    let warped = warper.warp(self.device, encoder, &picture, &pinned.mesh, size);
                    out.push((pinned.placement, Source::Drawn(Rc::new(warped))));
                } else {
                    let picture =
                        kit.painter
                            .borrow_mut()
                            .paint(self.device, kit.queue, &draws, size)?;
                    let picture = self.picture_in_working_space(
                        encoder,
                        Rc::new(picture),
                        size,
                        Some(Signal::Sdr),
                    )?;
                    out.push((placement, Source::Drawn(picture)));
                }
            }
        }
        Ok(())
    }

    /// What a clip's picture holds after its declared input colour space: display codes, or (for a space that
    /// already gives working-space values) nothing left to transform.
    fn declared_signal(space: &dyn InputColorSpace) -> Option<Signal> {
        match space.target() {
            InputTarget::DisplayReferred => Some(Signal::Sdr),
            InputTarget::SceneLinear => None,
        }
    }

    /// A layer's effects at `frame`, keyframed and with their expressions applied.
    pub(crate) fn layer_effects(&self, scene: &Scene, layer: &Layer, frame: i64) -> Vec<Effect> {
        let mut effects = match self.effects {
            Some(kit) => (kit.effects_for)(scene.timeline, layer, frame),
            None => scene.timeline.effects_for(layer, frame),
        };
        editor_core::compose::express_effects(scene, layer, &mut effects, frame);
        effects
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text_style(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        style: &TextStyle,
        frame: i64,
        animate: bool,
        out: &mut Vec<(LayerPlacement, Source)>,
    ) -> Result<(), String> {
        let kit = self.text.ok_or("a text layer, with no fonts loaded")?;
        let is_pinned = layer.pin.is_some();
        let animated;
        let base_style = if animate {
            animated = (kit.animate)(scene, layer, style, frame)
                .map_err(|e| format!("the text `{}` {e}", layer.id))?;
            &animated
        } else {
            style
        };
        let by_font = |font: &Font| face_for(kit.fonts, font).ok();
        for span in &base_style.spans {
            face_for(kit.fonts, &span.font).map_err(|e| format!("the text `{}`: {e}", layer.id))?;
        }
        let m = Faces { by_font: &by_font };
        let Some(text) = (if is_pinned {
            pre_pin_text_frame(scene, layer, base_style, frame, &m)
        } else {
            (kit.place)(scene, layer, base_style, frame, &m)
        })
        .map_err(|e| e.0)?
        else {
            return Ok(());
        };
        let scaled_style;
        let paint_style = if scene.unscaled() {
            base_style
        } else {
            let (sx, sy, _) = scene.scale();
            scaled_style = base_style.scaled(sx, sy);
            &scaled_style
        };
        let mut draws = paint(&text, paint_style, &by_font)
            .map_err(|e| format!("the text `{}`: {e}", layer.id))?;
        (kit.retouch)(&mut draws);
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
        if is_pinned {
            let warper = self
                .pin
                .ok_or("a corner-pinned layer, with no corner pin shader loaded")?;
            let Some(pinned) =
                pin_layer(scene, layer, None, Some(text.box_size), frame).map_err(|e| e.0)?
            else {
                return Ok(());
            };
            let max_dim = self.device.limits().max_texture_dimension_2d.min(8192);
            let pre_size = (
                (text.box_size.0.ceil().max(1.0) as u32).min(max_dim),
                (text.box_size.1.ceil().max(1.0) as u32).min(max_dim),
            );
            let picture =
                kit.painter
                    .borrow_mut()
                    .paint(self.device, kit.queue, &draws, pre_size)?;
            let picture = self.picture_in_working_space(
                encoder,
                Rc::new(picture),
                pre_size,
                Some(Signal::Sdr),
            )?;
            let warped = warper.warp(self.device, encoder, &picture, &pinned.mesh, size);
            out.push((pinned.placement, Source::Drawn(Rc::new(warped))));
        } else {
            let picture = kit
                .painter
                .borrow_mut()
                .paint(self.device, kit.queue, &draws, size)?;
            let picture =
                self.picture_in_working_space(encoder, Rc::new(picture), size, Some(Signal::Sdr))?;
            out.push((text.placement, Source::Drawn(picture)));
        }
        Ok(())
    }

    fn plan_effect_passes(
        scene: &Scene,
        kit: &EffectKit<'_>,
        effects: &[Effect],
        frame: i64,
        owner_id: &str,
    ) -> Result<Vec<Pass>, String> {
        let time = frame as f64 / scene.fps;
        let missing = || format!("the layer `{owner_id}` has an effect v2 does not draw yet");
        if scene.unscaled() {
            return (kit.plan)(effects, scene.canvas.0, scene.canvas.1, time).ok_or_else(missing);
        }
        let scale = scene.scale().2;
        let mut out = Vec::new();
        let mut i = 0;
        while i < effects.len() {
            if editor_core::effects::uses_canvas_texels(&effects[i].kind) {
                let scaled = editor_core::effects::scale_texel_effect(&effects[i], scale);
                out.extend(
                    (kit.plan)(&[scaled], scene.canvas.0, scene.canvas.1, time)
                        .ok_or_else(missing)?,
                );
                i += 1;
            } else {
                let start = i;
                while i < effects.len()
                    && !editor_core::effects::uses_canvas_texels(&effects[i].kind)
                {
                    i += 1;
                }
                out.extend(
                    (kit.plan)(&effects[start..i], scene.logical.0, scene.logical.1, time)
                        .ok_or_else(missing)?,
                );
            }
        }
        Ok(out)
    }

    /// Runs `effects` (`owner_id`'s, on `scene` at `frame`) over the canvas-size `input`. A cross-layer effect's pass
    /// reads its source layer as [`FrameDrawer::layer_input`] draws it, and is skipped when that reads nothing.
    pub(crate) fn run_effect_chain(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        owner_id: &str,
        input: &Picture,
        effects: &[Effect],
        (frame, omit_guide_layers): (i64, bool),
    ) -> Result<Picture, String> {
        self.run_effect_chain_with_passes(
            encoder,
            scene,
            owner_id,
            input,
            effects,
            (frame, omit_guide_layers),
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run_effect_chain_with_passes(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        owner_id: &str,
        input: &Picture,
        effects: &[Effect],
        (frame, omit_guide_layers): (i64, bool),
        passes: Option<&PersistentScenePasses>,
    ) -> Result<Picture, String> {
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
        if size.0 < 2 || size.1 < 2 {
            return Err("effects on a canvas under two pixels, which v2 does not draw yet".into());
        }
        let has_special = effects.iter().any(|e| {
            crate::render_graph::warp::is_warp_effect_kind(&e.kind)
                || crate::render_graph::plugins::is_ofx_effect_kind(&e.kind)
                || crate::render_graph::plugins::is_wasm_effect_kind(&e.kind)
        });
        if !has_special {
            return self.run_builtin_effect_chain(
                encoder,
                scene,
                owner_id,
                input,
                effects,
                size,
                (frame, omit_guide_layers),
            );
        }

        let mut current: Option<Picture> = None;
        let mut idx = 0usize;
        let time_sec = frame as f64 / scene.fps.max(1.0);
        while idx < effects.len() {
            let eff = &effects[idx];
            if crate::render_graph::warp::is_warp_effect_kind(&eff.kind) {
                let mut ops = Vec::new();
                while idx < effects.len()
                    && crate::render_graph::warp::is_warp_effect_kind(&effects[idx].kind)
                {
                    if let Some(op) =
                        crate::render_graph::warp::parse_warp_op_from_effect(&effects[idx], size)?
                    {
                        ops.push(op);
                    }
                    idx += 1;
                }
                if !ops.is_empty() {
                    let queue = self
                        .queue
                        .or_else(|| self.video.and_then(|v| v.queue))
                        .or_else(|| self.text.map(|t| t.queue))
                        .ok_or("a warp effect, with no GPU queue available")?;
                    let src = current.as_ref().unwrap_or(input);
                    let warped = if let Some(p) = passes {
                        p.with_warp(self.device, |warp_pass| {
                            warp_pass.execute_stack(self.device, queue, encoder, src, size, &ops)
                        })?
                    } else {
                        let warp_pass = crate::render_graph::WarpPass::new(
                            self.device,
                            self.format,
                            self.compositor.working(),
                            self.compositor.pool().clone(),
                        );
                        warp_pass.execute_stack(self.device, queue, encoder, src, size, &ops)?
                    };
                    if let Some(tex) = warped {
                        current = Some(Picture::from_pooled(tex));
                    }
                }
            } else if crate::render_graph::plugins::is_ofx_effect_kind(&eff.kind) {
                let queue = self
                    .queue
                    .or_else(|| self.video.and_then(|v| v.queue))
                    .or_else(|| self.text.map(|t| t.queue))
                    .ok_or("an OpenFX effect, with no GPU queue available")?;
                let spec = crate::render_graph::plugins::build_ofx_spec_from_effect(
                    owner_id, eff, time_sec, size,
                );
                if !spec.bypassed {
                    let src = current.as_ref().unwrap_or(input);
                    let in_rgba = self.readback_picture_rgba_f32(encoder, queue, src, size)?;
                    let mut out_rgba = vec![0.0_f32; in_rgba.len()];
                    let apply_res = if let Some(p) = passes {
                        p.with_ofx(|pool| {
                            pool.apply_effect_rgba_f32(&spec, &in_rgba, &mut out_rgba)
                        })
                    } else {
                        let shared = crate::render_graph::shared_ofx_plugin_pool();
                        let mut pool = shared.lock().unwrap_or_else(|e| e.into_inner());
                        pool.apply_effect_rgba_f32(&spec, &in_rgba, &mut out_rgba)
                    };
                    match apply_res {
                        Ok(crate::render_graph::PluginOfxRenderOutcome::Rendered) => {
                            current = Some(self.upload_picture_rgba_f32(encoder, &out_rgba, size)?);
                        }
                        Ok(
                            crate::render_graph::PluginOfxRenderOutcome::Bypassed
                            | crate::render_graph::PluginOfxRenderOutcome::CrashedAndBypassed,
                        ) => {
                            // Unmodified pass-through when bypassed or after crash/spawn failure.
                        }
                        Err(e) => {
                            return Err(format!("OFX effect `{}` failed: {e}", eff.kind));
                        }
                    }
                }
                idx += 1;
            } else if crate::render_graph::plugins::is_wasm_effect_kind(&eff.kind) {
                let queue = self
                    .queue
                    .or_else(|| self.video.and_then(|v| v.queue))
                    .or_else(|| self.text.map(|t| t.queue))
                    .ok_or("a WASM plugin effect, with no GPU queue available")?;
                let spec = crate::render_graph::plugins::build_wasm_spec_from_effect(
                    owner_id, eff, time_sec, size,
                );
                if !spec.bypassed {
                    let src = current.as_ref().unwrap_or(input);
                    let in_rgba = self.readback_picture_rgba_f32(encoder, queue, src, size)?;
                    let mut out_rgba = vec![0.0_f32; in_rgba.len()];
                    let wasm_path = match eff.params.get("wasmPath") {
                        Some(editor_core::effects::Param::Text(p)) if !p.is_empty() => {
                            Some(p.clone())
                        }
                        _ => None,
                    };
                    let mut run_wasm =
                        |pool: &mut crate::render_graph::WasmPluginPool| -> Result<(), String> {
                            if let Some(path) = wasm_path.as_deref()
                                && !pool
                                    .list_plugins()
                                    .iter()
                                    .any(|d| d.manifest.id == spec.plugin_id)
                                && let Ok(bytes) = std::fs::read(path)
                            {
                                let _ = pool.register_wasm_bytes(&bytes, false);
                            }
                            pool.apply_rgba_f32(&spec, &in_rgba, &mut out_rgba)
                                .map(|_| ())
                                .map_err(|e| format!("WASM effect `{}` failed: {e}", eff.kind))
                        };
                    if let Some(p) = passes {
                        p.with_wasm(run_wasm)?;
                    } else {
                        let shared = crate::render_graph::shared_wasm_plugin_pool();
                        let mut guard = shared.lock().unwrap_or_else(|e| e.into_inner());
                        if guard.is_none() {
                            let pool = crate::render_graph::WasmPluginPool::with_default_limits()
                                .map_err(|e| format!("WasmPluginPool init failed: {e}"))?;
                            *guard = Some(pool);
                        }
                        let Some(pool) = guard.as_mut() else {
                            return Err("WasmPluginPool unavailable".into());
                        };
                        run_wasm(pool)?;
                    }
                    current = Some(self.upload_picture_rgba_f32(encoder, &out_rgba, size)?);
                }
                idx += 1;
            } else {
                let start = idx;
                while idx < effects.len()
                    && !crate::render_graph::warp::is_warp_effect_kind(&effects[idx].kind)
                    && !crate::render_graph::plugins::is_ofx_effect_kind(&effects[idx].kind)
                    && !crate::render_graph::plugins::is_wasm_effect_kind(&effects[idx].kind)
                {
                    idx += 1;
                }
                let src = current.as_ref().unwrap_or(input);
                let out_pic = self.run_builtin_effect_chain(
                    encoder,
                    scene,
                    owner_id,
                    src,
                    &effects[start..idx],
                    size,
                    (frame, omit_guide_layers),
                )?;
                current = Some(out_pic);
            }
        }
        if let Some(pic) = current {
            Ok(pic)
        } else {
            // Every effect in the stack was bypassed/no-op; return a copy of `input`.
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC;
            let copy = self.compositor.pool().take(
                self.device,
                "effect bypass copy",
                size,
                self.format,
                usage,
            );
            let placement = LayerPlacement {
                to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
                media: [0.0, 0.0, size.0 as f32, size.1 as f32],
                viewport: [0.0, 0.0, size.0 as f32, size.1 as f32],
                opacity: 1.0,
                blend_mode: 0,
                rounded: None,
                mip_level: 0,
                feather: [0.0; 4],
                masks: Default::default(),
            };
            self.compositor.encode_placed(
                self.device,
                encoder,
                copy.texture(),
                (&placement, CompositeSource::Picture(input), None),
            );
            Ok(Picture::from_pooled(copy))
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_builtin_effect_chain(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        owner_id: &str,
        input: &Picture,
        effects: &[Effect],
        size: (u32, u32),
        (frame, omit_guide_layers): (i64, bool),
    ) -> Result<Picture, String> {
        let kit = self
            .effects
            .ok_or("a layer with effects, with no effect shaders loaded")?;
        let passes = Self::plan_effect_passes(scene, kit, effects, frame, owner_id)?;
        let sources =
            self.layer_inputs(encoder, scene, owner_id, &passes, frame, omit_guide_layers)?;
        let chain: Vec<ChainPass<'_>> = passes
            .iter()
            .zip(&sources)
            .filter_map(|(p, source)| {
                Some(match p {
                    Pass::Single { kind, uniforms } => ChainPass::Single { kind, uniforms },
                    Pass::Batch { uniforms } => ChainPass::Batch { uniforms },
                    Pass::Data {
                        kind,
                        uniforms,
                        data,
                    } => ChainPass::Data {
                        kind,
                        uniforms,
                        data: ChainDataTexture {
                            dimension: match data.kind {
                                DataTextureKind::Tex2dRgba16F => DataBinding::D2,
                                DataTextureKind::Tex3dRgba16F => DataBinding::D3,
                            },
                            key: &data.key,
                            width: data.width,
                            height: data.height,
                            depth: data.depth,
                            rgba16f: &data.rgba16f,
                        },
                    },
                    Pass::Compute { kind, uniforms } => ChainPass::Compute { kind, uniforms },
                    Pass::Layer { kind, uniforms, .. } => ChainPass::Layer {
                        kind,
                        uniforms,
                        layer: source.as_deref()?,
                    },
                })
            })
            .collect();
        kit.chain.paint(self.device, encoder, input, size, &chain)
    }

    /// `drawn` (what `layer` drew last) baked at full canvas size with its placement, masks included, but no blend
    /// mode; returns the placement that draws the baked picture back where it belongs. `one_pass` bakes it with
    /// [`Compositor::encode_placed`]; layers with no layer style and no cross-layer effect keep the accumulated bake,
    /// so they draw exactly as they did before those existed.
    pub(crate) fn on_effect_canvas(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        (placement, source): (LayerPlacement, Source),
        (frame, one_pass): (i64, bool),
    ) -> Result<(LayerPlacement, Picture), String> {
        let kit = self
            .effects
            .ok_or("a layer with effects, with no effect shaders loaded")?;
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
        if size.0 < 2 || size.1 < 2 {
            return Err("effects on a canvas under two pixels, which v2 does not draw yet".into());
        }
        let resolved = self.resolve_source(&source)?;
        let mut before = placement;
        before.blend_mode = 0;
        if !kit.masks_before {
            before.masks = Default::default();
        }
        let after = |scene: &Scene| -> Result<LayerPlacement, String> {
            let mut after = canvas_placement(scene, layer, frame).map_err(|e| e.0)?;
            if kit.masks_before {
                after.masks = Default::default();
            }
            after.blend_mode = layer.blend_mode;
            Ok(after)
        };
        if one_pass && let Some(picture) = self.covering_picture((&before, &source), size) {
            return Ok((after(scene)?, picture));
        }
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let canvas =
            self.compositor
                .pool()
                .take(self.device, "effect canvas", size, self.format, usage);
        let before_mask = self.rasterize_mask(&before.masks, size)?;
        if one_pass {
            self.compositor.encode_placed(
                self.device,
                encoder,
                canvas.texture(),
                (&before, resolved, before_mask.as_deref()),
            );
        } else {
            self.compositor.encode_picture_layers(
                self.device,
                encoder,
                canvas.texture(),
                &[(before, resolved, before_mask.as_deref())],
            );
        }
        Ok((after(scene)?, Picture::from_pooled(canvas)))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn effected_with_passes(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        drawn: (LayerPlacement, Source),
        effects: &[Effect],
        (frame, omit_guide_layers): (i64, bool),
        passes: Option<&PersistentScenePasses>,
    ) -> Result<(LayerPlacement, Source), String> {
        let one_pass = effects.iter().any(|e| layer_ref(e).is_some());
        let (after, canvas_pic) =
            self.on_effect_canvas(encoder, scene, layer, drawn, (frame, one_pass))?;
        let result = self.run_effect_chain_with_passes(
            encoder,
            scene,
            &layer.id,
            &canvas_pic,
            effects,
            (frame, omit_guide_layers),
            passes,
        )?;
        Ok((after, Source::Drawn(Rc::new(result))))
    }

    fn readback_picture_rgba_f32(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        queue: &wgpu::Queue,
        picture: &Picture,
        size: (u32, u32),
    ) -> Result<Vec<f32>, String> {
        let (w, h) = (size.0.max(1), size.1.max(1));
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC;
        let blit = self.compositor.pool().take(
            self.device,
            "plugin readback src",
            (w, h),
            self.format,
            usage,
        );
        let placement = LayerPlacement {
            to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            media: [0.0, 0.0, w as f32, h as f32],
            viewport: [0.0, 0.0, w as f32, h as f32],
            opacity: 1.0,
            blend_mode: 0,
            rounded: None,
            mip_level: 0,
            feather: [0.0; 4],
            masks: Default::default(),
        };
        self.compositor.encode_placed(
            self.device,
            encoder,
            blit.texture(),
            (&placement, CompositeSource::Picture(picture), None),
        );
        let bpp: u32 = match self.format {
            wgpu::TextureFormat::Rgba32Float => 16,
            wgpu::TextureFormat::Rgba16Float => 8,
            wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm => 4,
            other => return Err(format!("unsupported plugin readback format {other:?}")),
        };
        let row_bytes = (w * bpp).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("plugin readback staging"),
            size: u64::from(row_bytes) * u64::from(h),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            blit.texture().as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row_bytes),
                    rows_per_image: Some(h),
                },
            },
            blit.texture().size(),
        );
        let prev = std::mem::replace(
            encoder,
            self.device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("post-plugin encoder"),
                }),
        );
        queue.submit([prev.finish()]);

        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv()
            .map_err(|_| "plugin readback map channel closed".to_string())?
            .map_err(|e| format!("plugin readback map failed: {e}"))?;
        let mapped = slice
            .get_mapped_range()
            .map_err(|e| format!("plugin readback mapped range failed: {e}"))?;
        let mut out = vec![0.0_f32; (w as usize) * (h as usize) * 4];
        for y in 0..(h as usize) {
            let row = &mapped[y * (row_bytes as usize)..];
            let dst_row = &mut out[y * (w as usize) * 4..(y + 1) * (w as usize) * 4];
            match self.format {
                wgpu::TextureFormat::Rgba32Float => {
                    for (dst, &chunk) in dst_row.iter_mut().zip(row.as_chunks::<4>().0) {
                        *dst = f32::from_le_bytes(chunk);
                    }
                }
                wgpu::TextureFormat::Rgba16Float => {
                    for (dst, &chunk) in dst_row.iter_mut().zip(row.as_chunks::<2>().0) {
                        *dst = exr::prelude::f16::from_bits(u16::from_le_bytes(chunk)).to_f32();
                    }
                }
                wgpu::TextureFormat::Rgba8Unorm => {
                    for (dst, &byte) in dst_row.iter_mut().zip(row.iter()) {
                        *dst = f32::from(byte) / 255.0;
                    }
                }
                wgpu::TextureFormat::Bgra8Unorm => {
                    for (dst, &chunk) in dst_row
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(row.as_chunks::<4>().0)
                    {
                        dst[0] = f32::from(chunk[2]) / 255.0;
                        dst[1] = f32::from(chunk[1]) / 255.0;
                        dst[2] = f32::from(chunk[0]) / 255.0;
                        dst[3] = f32::from(chunk[3]) / 255.0;
                    }
                }
                _ => {}
            }
        }
        drop(mapped);
        staging.unmap();
        Ok(out)
    }

    fn upload_picture_rgba_f32(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        rgba: &[f32],
        size: (u32, u32),
    ) -> Result<Picture, String> {
        use wgpu::util::DeviceExt;
        let (w, h) = (size.0.max(1), size.1.max(1));
        let bpp: u32 = match self.format {
            wgpu::TextureFormat::Rgba32Float => 16,
            wgpu::TextureFormat::Rgba16Float => 8,
            wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm => 4,
            other => return Err(format!("unsupported plugin upload format {other:?}")),
        };
        let row_bytes = (w * bpp).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let mut raw = vec![0u8; (row_bytes as usize) * (h as usize)];
        for y in 0..(h as usize) {
            let src_row = &rgba[y * (w as usize) * 4..(y + 1) * (w as usize) * 4];
            let dst_row = &mut raw[y * (row_bytes as usize)..];
            match self.format {
                wgpu::TextureFormat::Rgba32Float => {
                    for (chunk, &val) in dst_row
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(src_row.iter())
                    {
                        *chunk = val.to_le_bytes();
                    }
                }
                wgpu::TextureFormat::Rgba16Float => {
                    for (chunk, &val) in dst_row
                        .as_chunks_mut::<2>()
                        .0
                        .iter_mut()
                        .zip(src_row.iter())
                    {
                        *chunk = exr::prelude::f16::from_f32(val).to_bits().to_le_bytes();
                    }
                }
                wgpu::TextureFormat::Rgba8Unorm => {
                    for (dst, &val) in dst_row.iter_mut().zip(src_row.iter()) {
                        *dst = (val.clamp(0.0, 1.0) * 255.0).round() as u8;
                    }
                }
                wgpu::TextureFormat::Bgra8Unorm => {
                    for (dst, src) in dst_row
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(src_row.as_chunks::<4>().0)
                    {
                        dst[0] = (src[2].clamp(0.0, 1.0) * 255.0).round() as u8;
                        dst[1] = (src[1].clamp(0.0, 1.0) * 255.0).round() as u8;
                        dst[2] = (src[0].clamp(0.0, 1.0) * 255.0).round() as u8;
                        dst[3] = (src[3].clamp(0.0, 1.0) * 255.0).round() as u8;
                    }
                }
                _ => {}
            }
        }
        let staging = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("plugin upload staging"),
                contents: &raw,
                usage: wgpu::BufferUsages::COPY_SRC,
            });
        let tex = self.compositor.pool().take(
            self.device,
            "plugin output picture",
            (w, h),
            self.format,
            wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC,
        );
        encoder.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row_bytes),
                    rows_per_image: Some(h),
                },
            },
            tex.texture().as_image_copy(),
            tex.texture().size(),
        );
        Ok(Picture::from_pooled(tex))
    }

    /// A transition's properties with its picked `color` (display codes) in a colour-managed project's working
    /// space; the properties as they are without colour management or without a colour.
    fn transition_properties<'p>(
        &self,
        properties: &'p BTreeMap<String, TransitionProperty>,
    ) -> Result<Cow<'p, BTreeMap<String, TransitionProperty>>, String> {
        let (Some(kit), Some(TransitionProperty::List(list))) =
            (self.color, properties.get("color"))
        else {
            return Ok(Cow::Borrowed(properties));
        };
        let channel = |i: usize| list.get(i).copied().flatten().unwrap_or(0.0) as f32;
        let rgb = kit.picked([channel(0), channel(1), channel(2)])?;
        let mut list = list.clone();
        list.resize(list.len().max(3), None);
        for (slot, value) in list.iter_mut().zip(rgb) {
            *slot = Some(f64::from(value));
        }
        let mut converted = properties.clone();
        converted.insert("color".to_owned(), TransitionProperty::List(list));
        Ok(Cow::Owned(converted))
    }

    pub(crate) fn transition(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        draw: &TransitionDraw,
        frame: i64,
        omit_guide_layers: bool,
    ) -> Result<(LayerPlacement, Source), String> {
        let kit = self
            .transitions
            .ok_or("a transition, with no transition shaders loaded")?;
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
        if size.0 < 2 || size.1 < 2 {
            return Err(
                "a transition on a canvas under two pixels, which v2 does not draw yet".into(),
            );
        }
        let mut pictures = Vec::new();
        for participant in [&draw.left, &draw.right] {
            let mut part_layers = Vec::new();
            self.draw_layer(
                encoder,
                scene,
                participant,
                frame,
                omit_guide_layers,
                &mut part_layers,
            )?;
            let part_layers = self.finish_layer(
                encoder,
                scene,
                participant,
                part_layers,
                MatteInput::OnDemand,
                LayerFinishOptions {
                    frame,
                    omit_guide_layers,
                    strip_masks_and_blend: true,
                },
                None,
            )?;
            let usage =
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let target = self.compositor.pool().take(
                self.device,
                "transition participant",
                size,
                self.format,
                usage,
            );
            let layers: Vec<ResolvedLayer<'_>> = part_layers
                .iter()
                .map(|(p, s)| Ok((p.clone(), self.resolve_source(s)?, None)))
                .collect::<Result<_, String>>()?;
            self.compositor
                .encode_picture_layers(self.device, encoder, target.texture(), &layers);
            pictures.push(Picture::from_pooled(target));
        }
        let t = draw.transition;
        let progress = (kit.progress)(draw, frame);
        let properties = self.transition_properties(&t.properties)?;
        let result = if let Some(uniforms) = editor_core::transitions::uniforms(
            &t.presentation,
            progress,
            scene.logical.0,
            scene.logical.1,
            t.direction,
            &properties,
        ) {
            kit.painter.paint(
                self.device,
                encoder,
                &t.presentation,
                &uniforms,
                [&pictures[0], &pictures[1]],
                size,
            )?
        } else if let Some(mask_draw) = editor_core::transitions::mask_transition(
            &t.presentation,
            progress,
            scene.canvas.0,
            scene.canvas.1,
            t.direction,
            &t.properties,
        ) {
            let text_kit = self.text.ok_or_else(|| {
                format!(
                    "the transition `{}` (`{}`) needs the Vello mask painter loaded",
                    t.id, t.presentation
                )
            })?;
            let mask_pic = text_kit.painter.borrow_mut().paint(
                self.device,
                text_kit.queue,
                &mask_draw.paint,
                size,
            )?;
            kit.painter.paint_masked(
                self.device,
                encoder,
                [&pictures[0], &pictures[1]],
                &mask_pic,
                mask_draw.left_alpha,
                mask_draw.right_alpha,
                mask_draw.invert_mask,
                size,
            )
        } else {
            return Err(format!(
                "the transition `{}` is a `{}`, which has no shader",
                t.id, t.presentation
            ));
        };
        let placement = transition_placement(scene, draw, frame).map_err(|e| e.0)?;
        Ok((placement, Source::Drawn(Rc::new(result))))
    }

    pub fn resolve<'b>(
        &'b self,
        layers: &'b [PlacedLayer],
    ) -> Result<Vec<ResolvedLayer<'b>>, String> {
        layers
            .iter()
            .map(|l| {
                let picture = self.resolve_source(&l.source)?;
                Ok((l.placement.clone(), picture, l.mask.as_deref()))
            })
            .collect()
    }
}

pub fn offline_slate_picture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
) -> (Rc<Picture>, (u32, u32)) {
    const W: u32 = 640;
    const H: u32 = 360;
    let mut rgba = vec![0u8; (W * H * 4) as usize];
    for y in 0..H {
        for x in 0..W {
            let idx = ((y * W + x) * 4) as usize;
            let border = !(14..W - 14).contains(&x) || !(14..H - 14).contains(&y);
            let stripe = ((x + y) / 14).is_multiple_of(2);
            let (r, g, b) = if border {
                if stripe { (185, 34, 46) } else { (44, 16, 22) }
            } else if ((x + y) / 36).is_multiple_of(2) {
                (28, 17, 22)
            } else {
                (22, 13, 18)
            };
            rgba[idx] = r;
            rgba[idx + 1] = g;
            rgba[idx + 2] = b;
            rgba[idx + 3] = 255;
        }
    }
    let bx0 = 104u32;
    let bx1 = W - 104;
    let by0 = 132u32;
    let by1 = H - 132;
    for y in by0..by1 {
        for x in bx0..bx1 {
            let idx = ((y * W + x) * 4) as usize;
            let edge = x <= bx0 + 2 || x >= bx1 - 3 || y <= by0 + 2 || y >= by1 - 3;
            let (r, g, b) = if edge { (220, 62, 72) } else { (16, 12, 16) };
            rgba[idx] = r;
            rgba[idx + 1] = g;
            rgba[idx + 2] = b;
            rgba[idx + 3] = 255;
        }
    }
    let glyph = |ch: u8| -> [u8; 7] {
        match ch {
            b'M' => [
                0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001,
            ],
            b'E' => [
                0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
            ],
            b'D' => [
                0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110,
            ],
            b'I' => [
                0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
            ],
            b'A' => [
                0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
            ],
            b'O' => [
                0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
            ],
            b'F' => [
                0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000,
            ],
            b'L' => [
                0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111,
            ],
            b'N' => [
                0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001,
            ],
            _ => [0; 7],
        }
    };
    let text = b"MEDIA OFFLINE";
    let scale = 4u32;
    let total_w = (text.len() as u32 * 6 - 1) * scale;
    let start_x = (W - total_w) / 2;
    let start_y = (H - 7 * scale) / 2;
    for (ci, &ch) in text.iter().enumerate() {
        let rows = glyph(ch);
        for (ry, &bits) in rows.iter().enumerate() {
            for rx in 0..5u32 {
                if (bits >> (4 - rx)) & 1 == 0 {
                    continue;
                }
                for dy in 0..scale {
                    for dx in 0..scale {
                        let px = start_x + (ci as u32 * 6 + rx) * scale + dx;
                        let py = start_y + ry as u32 * scale + dy;
                        let idx = ((py * W + px) * 4) as usize;
                        rgba[idx] = 248;
                        rgba[idx + 1] = 232;
                        rgba[idx + 2] = 232;
                        rgba[idx + 3] = 255;
                    }
                }
            }
        }
    }
    (
        Rc::new(Picture::upload(device, queue, &rgba, (W, H))),
        (W, H),
    )
}

/// A placement that draws its picture at the canvas's exact size and place with nothing applied: no turn, scale,
/// crop, opacity, blend mode, rounding, feather or mask.
fn untouched(p: &LayerPlacement, size: (u32, u32)) -> bool {
    p.to_layer == [1.0, 0.0, 0.0, 0.0, 1.0, 0.0]
        && p.media == [0.0, 0.0, size.0 as f32, size.1 as f32]
        && p.viewport == [0.0, 0.0, size.0 as f32, size.1 as f32]
        && p.opacity == 1.0
        && p.blend_mode == 0
        && p.rounded.is_none()
        && p.feather == [0.0; 4]
        && p.masks.count == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_look_cache_key_distinguishes_same_length_cube_texts() {
        let cube_a = "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n";
        let cube_b = "LUT_3D_SIZE 2\n1 1 1\n0 1 1\n1 0 1\n0 0 1\n1 1 0\n0 1 0\n1 0 0\n0 0 0\n";
        assert_eq!(cube_a.len(), cube_b.len());
        let look = ClipLook {
            id: "same-look".into(),
            cube: Some(cube_a.into()),
            intensity: 1.0,
            blue_fastest: false,
        };
        assert_ne!(
            inline_look_cache_key(&look, cube_a),
            inline_look_cache_key(&look, cube_b)
        );
    }

    #[test]
    fn shadow_piece_cache_key_includes_job_id() {
        let p1 = ShadowPiece {
            job_id: "job-a".into(),
            path: None,
            file_name: None,
            start_frame: 10,
            frames: 5,
        };
        let p2 = ShadowPiece {
            job_id: "job-b".into(),
            path: None,
            file_name: None,
            start_frame: 10,
            frames: 5,
        };
        let k1 = shadow_piece_cache_key("media-1", &p1);
        let k2 = shadow_piece_cache_key("media-1", &p2);
        assert_ne!(k1, k2);
        assert!(k1.starts_with("shadow:media-1:"));
        assert!(k1.contains("job-a"));
    }
}
