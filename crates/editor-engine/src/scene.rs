//! A project's frame as the compositor draws it (Gate C, `v2/gates/c1-layer`): each layer of a timeline placed by
//! `editor_core::compose`, a composition layer's sub-composition drawn first into a picture of its own, at the layer's
//! instance size and the sub-composition's own frame, then placed as a picture stretched to the layer's box (0.1.11's
//! `renderCompositionItem`), to any depth. Masks and keyframes stay inside the timeline that holds them. A text layer is
//! laid out by `editor_core::compose::text_frame`, its draws made by [`crate::text`] and filled by
//! `editor_gpu::text` into a picture the size of its canvas, laid unmoved. A Lottie layer's raster comes from the
//! caller's [`LottieFrames`] at its own frame and is placed as a picture. A video layer's frame comes from the caller's
//! [`VideoFrames`] (`crate::video::Videos` for the product) at the source time `editor_core::timeline::video` gives for
//! the frame of the timeline that holds it, and is placed as a picture of its decoded size, as any picture is.

use crate::retime::RetimePasses;
use crate::text::{Faces, FontBook, face_for, paint};
use crate::video::VideoFrame;
use editor_core::compose::{
    Scene, TextFrame, canvas_placement, layer_placement, pin_layer, pre_pin_layer_placement,
    pre_pin_shape_frame, pre_pin_text_frame, shape_frame, text_frame, transition_placement,
};
use editor_core::cube::{
    LOOK_SHAPER_SIZE, encode_look_grid_rgba16f, encode_look_shaper_rgba16f, parse_cube,
};
use editor_core::effects::{DataTextureKind, Effect, Pass};
use editor_core::keyframes::{ItemKeyframes, Property, interpolate};
use editor_core::lottie::LottieTiming;
use editor_core::project::{
    ClipLook, Content, Draw, Layer, Project, ProjectError, ShadowPiece, ShadowRange,
    StabilizationSettings, Timeline, TransitionDraw,
};
use editor_core::subtitle::resolve_subtitle_text;
use editor_core::text::{Font, Measurer, TextStyle};
use editor_core::time::{Rate, to_rate};
use editor_core::timeline::video::{frame_seconds, source_seconds};
use editor_gpu::compositing::pin::PinWarper;
use editor_gpu::compositing::{Compositor, LayerPlacement, Picture};
use editor_gpu::effect_chain::{ChainDataTexture, ChainPass, DataBinding, EffectChain};
use editor_gpu::pool::TexturePool;
use editor_gpu::text::TextPainter;
use editor_gpu::transitions::TransitionPainter;
use editor_types::text::TextPaint;
use std::cell::RefCell;
use std::collections::VecDeque;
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
            let e = cache.remove(pos).expect("valid index");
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

/// What a placed layer draws: a picture of the media library (by its id), or a sub-composition drawn for this frame.
#[derive(Clone)]
pub enum Source {
    Media(String),
    Drawn(Rc<Picture>),
}

/// How a layer is placed: `editor_core::compose::layer_placement`, or a check's variant of it (the gate's mutations).
pub type Place<'a> =
    dyn Fn(&Scene, &Layer, (u32, u32), i64) -> Result<Option<LayerPlacement>, ProjectError> + 'a;

/// A media picture and its size, by media id.
pub type Pictures<'a> = dyn Fn(&str) -> Option<(&'a Picture, (u32, u32))> + 'a;

/// How a text layer is laid out: `editor_core::compose::text_frame`, or a check's variant of it.
pub type PlaceText<'a> = dyn Fn(&Scene, &Layer, &TextStyle, i64, &dyn Measurer) -> Result<Option<TextFrame>, ProjectError>
    + 'a;

/// A Lottie layer's raster for one frame: its animation (media id), its timing, the frames since the layer began and its
/// timeline's frame rate, the raster's size. The engine links no Lottie player; whoever draws with it does
/// (`editor-lottie`, through `editor_core::lottie::lottie_frame`).
pub type LottieFrames<'a> =
    dyn Fn(&str, &LottieTiming, i64, f64, (u32, u32)) -> Result<Rc<Picture>, String> + 'a;

/// A video layer's frame: the layer, its media, the source time in seconds, converted by work recorded into the encoder;
/// `None` when the file has no frame to show. Whoever provides it keeps the frames it imported valid until that work
/// has run (`crate::video::Videos`).
pub type VideoFrames<'a> =
    dyn Fn(&mut wgpu::CommandEncoder, &str, &str, f64) -> Result<Option<VideoFrame>, String> + 'a;

/// Decodes a frame from an explicit file path (for cleaned shadow pieces) using the caller's decoder LRU.
pub type PathVideoFrames<'a> = dyn Fn(&mut wgpu::CommandEncoder, &str, &str, &Path, f64) -> Result<Option<VideoFrame>, String>
    + 'a;

/// Inputs passed to [`ClipStageProvider::apply_video_stage`] before input color transforms and look LUTs run.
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

/// Pre-color GPU video stage output: a transformed picture and its pixel dimensions.
pub type StageOutput = Option<(Picture, (u32, u32))>;

/// Lookup callback mapping a media/piece key to an on-disk path.
pub type PathLookupFn<'a> = dyn Fn(&str) -> Option<PathBuf> + 'a;

/// Description of a stabilized video layer used to warm stage caches ahead of playback.
#[derive(Clone, Debug, PartialEq)]
pub struct VideoStagePrewarm {
    pub original_path: PathBuf,
    pub source_rate: Rate,
    pub project_size: (u32, u32),
    pub settings: StabilizationSettings,
}

/// Extensible native GPU video stage hook (e.g., GPLv3 Gyroflow lens+gyro warp registered by `droneclean`).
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

    /// Optionally warms CPU/metadata caches for stabilized clips on a background thread. A newer list replaces the
    /// pending one; clips already in flight or cached are skipped, so asking twice for the same clips costs nothing.
    fn prewarm_video_stages(&self, _requests: &[VideoStagePrewarm]) {}

    /// Optionally compiles the GPU stages of the clips being warmed on `device`, reading pictures in `input` and
    /// writing them in `output` (the formats [`Self::apply_video_stage`] will be given), so the first frame does not
    /// wait for their pipelines. Called once the device exists, before or after the clips' warming has read what each
    /// stage needs.
    fn prewarm_gpu_stages(
        &self,
        _device: &wgpu::Device,
        _input: wgpu::TextureFormat,
        _output: wgpu::TextureFormat,
    ) {
    }

    /// Updates the host-managed cache directory used for external stage sidecars.
    fn set_cache_dir(&self, _dir: Option<std::path::PathBuf>) {}
}

/// Small bounded LRU cache of pre-composited video layer pictures (post-decode, post-Gyroflow,
/// post-retime, post-color/LUT) so live transform/crop/effect drags reuse the source picture.
#[derive(Default)]
pub struct LayerSourceCache {
    entries: RefCell<VecDeque<LayerSourceEntry>>,
}

/// Cached pre-composited video layer picture with its working and optional staged dimensions.
#[derive(Clone)]
pub struct LayerSourceEntry {
    key: u64,
    pub picture: Rc<Picture>,
    /// Retains ownership of un-pooled decoded `VideoFrame` textures while cached so `Videos::recycle_texture`
    /// cannot return an aliased backing texture to `Videos::pool`.
    pub _backing_texture: Option<Rc<wgpu::Texture>>,
    pub working_size: (u32, u32),
    pub staged_size: Option<(u32, u32)>,
}

impl LayerSourceCache {
    const MAX_ENTRIES: usize = 4;

    pub fn get(&self, key: u64) -> Option<LayerSourceEntry> {
        let mut entries = self.entries.borrow_mut();
        let pos = entries.iter().position(|e| e.key == key)?;
        let entry = entries.remove(pos).expect("valid index");
        let res = entry.clone();
        entries.push_back(entry);
        Some(res)
    }

    pub fn insert(
        &self,
        key: u64,
        picture: Rc<Picture>,
        backing_texture: Option<Rc<wgpu::Texture>>,
        working_size: (u32, u32),
        staged_size: Option<(u32, u32)>,
    ) {
        let mut entries = self.entries.borrow_mut();
        if let Some(pos) = entries.iter().position(|e| e.key == key) {
            entries.remove(pos);
        }
        while entries.len() >= Self::MAX_ENTRIES {
            entries.pop_front();
        }
        entries.push_back(LayerSourceEntry {
            key,
            picture,
            _backing_texture: backing_texture,
            working_size,
            staged_size,
        });
    }

    pub fn clear(&self) {
        self.entries.borrow_mut().clear();
    }
}

#[allow(clippy::too_many_arguments)]
fn video_layer_source_cache_key(
    layer_id: &str,
    frame: i64,
    media_id: &str,
    resolved_path: Option<&Path>,
    orig_path: Option<&Path>,
    clip: &editor_core::timeline::video::VideoClip,
    input_color: Option<&str>,
    look: Option<&ClipLook>,
    stabilization: Option<&StabilizationSettings>,
    framing: Option<(f64, f64)>,
    motion_blur: Option<&editor_core::project::MotionBlurSpec>,
    shadow_pieces: &[ShadowPiece],
    shadow_ranges: &[ShadowRange],
    project_size: (u32, u32),
    canvas_size: (f64, f64),
    fps: f64,
    format: wgpu::TextureFormat,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    layer_id.hash(&mut hasher);
    frame.hash(&mut hasher);
    media_id.hash(&mut hasher);
    resolved_path.hash(&mut hasher);
    orig_path.hash(&mut hasher);
    format!("{clip:?}").hash(&mut hasher);
    input_color.hash(&mut hasher);
    format!("{look:?}").hash(&mut hasher);
    format!("{stabilization:?}").hash(&mut hasher);
    framing
        .map(|(x, y)| (x.to_bits(), y.to_bits()))
        .hash(&mut hasher);
    format!("{motion_blur:?}").hash(&mut hasher);
    format!("{shadow_pieces:?}").hash(&mut hasher);
    format!("{shadow_ranges:?}").hash(&mut hasher);
    project_size.hash(&mut hasher);
    (canvas_size.0.to_bits(), canvas_size.1.to_bits()).hash(&mut hasher);
    fps.to_bits().hash(&mut hasher);
    format.hash(&mut hasher);
    hasher.finish()
}

/// What video layers are drawn with: their frames and optional native clip stages / shadow piece paths / retime passes.
pub struct VideoKit<'a> {
    pub frames: &'a VideoFrames<'a>,
    pub frame_from_path: Option<&'a PathVideoFrames<'a>>,
    pub original_path: Option<&'a PathLookupFn<'a>>,
    pub resolved_path: Option<&'a PathLookupFn<'a>>,
    pub stages: Option<&'a dyn ClipStageProvider>,
    pub queue: Option<&'a wgpu::Queue>,
    pub retime: Option<&'a RetimePasses>,
    pub source_cache: Option<&'a LayerSourceCache>,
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

/// What transitions are drawn with: 0.1.11's shaders, and the progress of a transition at its frame (`draw.progress`;
/// a check's variant otherwise).
pub struct TransitionKit<'a> {
    pub painter: &'a TransitionPainter,
    pub progress: &'a dyn Fn(&TransitionDraw<'_>, i64) -> f64,
}

/// How a layer's effects are cut into passes at a canvas width and height and a time in seconds.
pub type PlanEffects<'a> = dyn Fn(&[Effect], f64, f64, f64) -> Option<Vec<Pass>> + 'a;

/// What effects are drawn with: 0.1.11's effect shaders, which effects run on a layer at a frame
/// (`Timeline::effects_for`), how they are cut into passes (`editor_core::effects::passes`, at a canvas size and the
/// timeline's time in seconds), and whether the layer's masks cut its canvas before the chain as well as after it
/// (0.1.11's 2D compositing: yes); the last three a check's variant otherwise.
pub struct EffectKit<'a> {
    pub chain: &'a EffectChain,
    pub effects_for: &'a dyn Fn(&Timeline, &Layer, i64) -> Vec<Effect>,
    pub plan: &'a PlanEffects<'a>,
    pub masks_before: bool,
}

/// What text layers are drawn with.
pub struct TextKit<'a> {
    pub queue: &'a wgpu::Queue,
    pub fonts: &'a dyn FontBook,
    pub painter: &'a RefCell<TextPainter>,
    pub place: &'a PlaceText<'a>,
    /// Changes the draws before they are painted: nothing for the product, a check's variant otherwise.
    pub retouch: &'a dyn Fn(&mut TextPaint),
    /// A text's style at a frame under its keyframes: [`editor_core::compose::animated_text`] for the product, a
    /// check's variant otherwise.
    pub animate: &'a AnimateText<'a>,
}

/// How a text's style is resolved at a frame (relative to the item's start) under its keyframes.
pub type AnimateText<'a> =
    dyn Fn(&TextStyle, Option<&ItemKeyframes>, f64) -> Result<TextStyle, String> + 'a;

/// The default text layout.
pub fn place_text(
    scene: &Scene,
    layer: &Layer,
    style: &TextStyle,
    frame: i64,
    m: &dyn Measurer,
) -> Result<Option<TextFrame>, ProjectError> {
    text_frame(scene, layer, style, frame, m)
}

/// The default placement.
pub fn place(
    scene: &Scene,
    layer: &Layer,
    picture: (u32, u32),
    frame: i64,
) -> Result<Option<LayerPlacement>, ProjectError> {
    layer_placement(scene, layer, picture, frame)
}

/// Draws frames of one project with one compositor (`'k`: what text layers are drawn with, kept across projects).
pub struct FrameDrawer<'a, 'k> {
    pub device: &'a wgpu::Device,
    pub compositor: &'a Compositor,
    /// The compositor's format, the sub-compositions' pictures are drawn in.
    pub format: wgpu::TextureFormat,
    pub project: &'a Project,
    /// A media picture and its size, by media id.
    pub pictures: &'a Pictures<'a>,
    pub place: &'a Place<'a>,
    /// Fonts and the text painter, for a project with text layers (`None`: they are refused).
    pub text: Option<&'a TextKit<'k>>,
    /// Lottie rasters, for a project with Lottie layers (`None`: they are refused).
    pub lottie: Option<&'a LottieFrames<'a>>,
    /// Transitions' shaders, for a project with transitions (`None`: they are refused).
    pub transitions: Option<&'a TransitionKit<'a>>,
    /// Effects' shaders, for a project with effects or adjustment layers (`None`: they are refused).
    pub effects: Option<&'a EffectKit<'a>>,
    /// The corner pin's drawing, for a project with pinned layers (`None`: they are refused).
    pub pin: Option<&'a PinWarper>,
    /// Video frames, for a project with video layers (`None`: they are refused).
    pub video: Option<&'a VideoKit<'a>>,
}

/// One resolved layer `(placement, picture, optional_raster_mask)` for [`Compositor::encode_layers`].
pub type ResolvedLayer<'b> = (LayerPlacement, &'b Picture, Option<&'b Picture>);

/// A resolved scene layer ready for [`FrameDrawer::resolve`] and [`Compositor::encode_layers`],
/// optionally carrying a Vello-rasterized vector/feathered mask picture.
#[derive(Clone)]
pub struct PlacedLayer {
    pub placement: LayerPlacement,
    pub source: Source,
    pub mask: Option<Rc<Picture>>,
}

impl<'a, 'k> FrameDrawer<'a, 'k> {
    /// The project's layers at `frame`, bottom first, each with what it draws; every sub-composition they play is
    /// recorded into `encoder` on the way (before the caller records the frame itself, as `encode_layers` asks).
    pub fn layers(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: i64,
    ) -> Result<Vec<PlacedLayer>, String> {
        self.scene_layers(encoder, &Scene::root(self.project), frame)
    }

    /// [`Self::layers`] drawn at `size` pixels, the project's items scaled to it as 0.1.11's preview scales them
    /// (`editor_core::preview`, `Scene::root_at`).
    pub fn layers_at(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: i64,
        size: (u32, u32),
    ) -> Result<Vec<PlacedLayer>, String> {
        self.scene_layers(encoder, &Scene::root_at(self.project, size), frame)
    }

    fn rasterize_mask(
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

    fn scene_layers(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        frame: i64,
    ) -> Result<Vec<PlacedLayer>, String> {
        let mut raw = Vec::new();
        let draws = scene.timeline.draws_at(frame);
        for draw in &draws {
            let layer = match draw {
                Draw::Layer(layer) => *layer,
                Draw::Transition(t) => {
                    raw.push(self.transition(encoder, scene, t, frame)?);
                    continue;
                }
            };
            let before = raw.len();
            self.draw_layer(encoder, scene, layer, frame, &mut raw)?;
            // the layer's effects (its own and the adjustment layers' over it): its canvas run through the chain
            if raw.len() > before {
                let effects = match self.effects {
                    Some(kit) => (kit.effects_for)(scene.timeline, layer, frame),
                    None => scene.timeline.effects_for(layer, frame),
                };
                if !effects.is_empty() {
                    let drawn = raw.pop().expect("the layer just placed");
                    raw.push(self.effected(encoder, scene, layer, drawn, &effects, frame)?);
                }
            }
        }
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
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

    fn resolve_source<'b>(&'b self, source: &'b Source) -> Result<&'b Picture, String> {
        match source {
            Source::Media(id) => Ok((self.pictures)(id)
                .ok_or_else(|| format!("the media `{id}` is not loaded"))?
                .0),
            Source::Drawn(p) => Ok(p),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_media_layer(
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
            let Some(pre_p) =
                pre_pin_layer_placement(scene, layer, size, frame).map_err(|e| e.0)?
            else {
                return Ok(());
            };
            let usage =
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let pre_target = self.compositor.pool().take(
                self.device,
                "pin pre-bake",
                canvas,
                self.format,
                usage,
            );
            let pic = self.resolve_source(&source)?;
            self.compositor.encode_picture(
                self.device,
                encoder,
                pre_target.texture(),
                &[(pre_p, pic)],
            );
            let pre_pic = Picture::from_pooled(pre_target);
            warper.warp(self.device, encoder, &pre_pic, &pinned.mesh, canvas)
        } else {
            let pic = self.resolve_source(&source)?;
            warper.warp(self.device, encoder, pic, &pinned.mesh, canvas)
        };
        out.push((pinned.placement, Source::Drawn(Rc::new(warped))));
        Ok(())
    }

    /// Draw a single layer (image, video, composition, Lottie, text, subtitle, or vector shape)
    /// into `out`. Shared between `scene_layers` and `transition` so transitions work on every clip kind.
    fn draw_layer(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        frame: i64,
        out: &mut Vec<(LayerPlacement, Source)>,
    ) -> Result<(), String> {
        match &layer.content {
            Content::Image { media_id } => {
                let (_, size) = (self.pictures)(media_id)
                    .ok_or_else(|| format!("the media `{media_id}` is not loaded"))?;
                self.finish_media_layer(
                    encoder,
                    scene,
                    layer,
                    size,
                    Source::Media(media_id.clone()),
                    frame,
                    out,
                )?;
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
                let children = self.scene_layers(encoder, &inner, local)?;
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
                            let x_lane = kf.lane(Property::FramingX);
                            let y_lane = kf.lane(Property::FramingY);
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

                let resolved_path = kit.resolved_path.and_then(|f| f(media_id));
                let framing = stabilization.as_deref().and_then(resolve_framing);
                let source_key = kit.source_cache.map(|_| {
                    video_layer_source_cache_key(
                        &layer.id,
                        frame,
                        media_id,
                        resolved_path.as_deref(),
                        orig_path.as_deref(),
                        clip,
                        input_color.as_deref(),
                        look.as_ref(),
                        stabilization.as_deref(),
                        framing,
                        motion_blur.as_ref(),
                        shadow_pieces,
                        shadow_ranges,
                        (self.project.width, self.project.height),
                        scene.canvas,
                        scene.fps,
                        self.format,
                    )
                });

                if let (Some(cache), Some(key)) = (kit.source_cache, source_key)
                    && let Some(cached) = cache.get(key)
                {
                    let placement_size = cached.staged_size.unwrap_or_else(|| {
                        layer
                            .source_size
                            .map(|(w, h)| (w.round().max(1.0) as u32, h.round().max(1.0) as u32))
                            .unwrap_or(cached.working_size)
                    });
                    self.finish_media_layer(
                        encoder,
                        scene,
                        layer,
                        placement_size,
                        Source::Drawn(cached.picture),
                        frame,
                        out,
                    )?;
                    return Ok(());
                }

                let mut picture: Rc<Picture>;
                let mut backing_texture: Option<Rc<wgpu::Texture>> = None;
                let mut working_size: (u32, u32);
                let mut staged_size: Option<(u32, u32)> = None;
                let offline: bool;
                let mut input_color_applied = false;

                if let (Some(mb), Some(retime)) = (motion_blur, kit.retime) {
                    let Some(retimed) = retime.render_video_layer(
                        self.device,
                        encoder,
                        self.compositor.pool(),
                        kit,
                        self.effects,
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
                    backing_texture = video.texture;
                    working_size = video.size;
                    offline = video.offline;
                    if !offline
                        && let Some(stab) = stabilization.as_deref()
                        && stab.enabled
                        && let (Some(src_tex), Some(stages), Some(queue), Some(original)) = (
                            backing_texture.as_deref(),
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
                            backing_texture = None;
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
                    picture = Rc::new(fx_kit.chain.apply_input_color(
                        self.device,
                        encoder,
                        &picture,
                        working_size,
                        space.as_ref(),
                    )?);
                    backing_texture = None;
                }
                if !offline
                    && let (Some(look), Some(fx_kit)) = (look, self.effects)
                    && let Some(cube_text) = &look.cube
                    && look.intensity > 0.0
                {
                    picture = Rc::new(apply_inline_look(
                        self.device,
                        encoder,
                        fx_kit.chain,
                        look,
                        cube_text,
                        &picture,
                        working_size,
                    )?);
                    backing_texture = None;
                }
                if !offline && let (Some(cache), Some(key)) = (kit.source_cache, source_key) {
                    cache.insert(
                        key,
                        Rc::clone(&picture),
                        backing_texture,
                        working_size,
                        staged_size,
                    );
                }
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
                let placed = if is_pinned {
                    pre_pin_shape_frame(scene, layer, style, frame)
                } else {
                    shape_frame(scene, layer, style, frame)
                }
                .map_err(|e| e.0)?;
                let Some((placement, draws)) = placed else {
                    return Ok(());
                };
                let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
                let picture =
                    kit.painter
                        .borrow_mut()
                        .paint(self.device, kit.queue, &draws, size)?;
                if is_pinned {
                    let warper = self
                        .pin
                        .ok_or("a corner-pinned layer, with no corner pin shader loaded")?;
                    let Some(pinned) =
                        pin_layer(scene, layer, None, None, frame).map_err(|e| e.0)?
                    else {
                        return Ok(());
                    };
                    let warped = warper.warp(self.device, encoder, &picture, &pinned.mesh, size);
                    out.push((pinned.placement, Source::Drawn(Rc::new(warped))));
                } else {
                    out.push((placement, Source::Drawn(Rc::new(picture))));
                }
            }
        }
        Ok(())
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
            animated = (kit.animate)(
                style,
                scene.timeline.keyframes(&layer.id),
                (frame - layer.from) as f64,
            )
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
        let picture = kit
            .painter
            .borrow_mut()
            .paint(self.device, kit.queue, &draws, size)?;
        if is_pinned {
            let warper = self
                .pin
                .ok_or("a corner-pinned layer, with no corner pin shader loaded")?;
            let Some(pinned) =
                pin_layer(scene, layer, None, Some(text.box_size), frame).map_err(|e| e.0)?
            else {
                return Ok(());
            };
            // Composite through text.placement first so overflow text is clipped to its box before warping
            let usage =
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let pre_target =
                self.compositor
                    .pool()
                    .take(self.device, "pin text clip", size, self.format, usage);
            self.compositor.encode_picture(
                self.device,
                encoder,
                pre_target.texture(),
                &[(text.placement, &picture)],
            );
            let pre_pic = Picture::from_pooled(pre_target);
            let warped = warper.warp(self.device, encoder, &pre_pic, &pinned.mesh, size);
            out.push((pinned.placement, Source::Drawn(Rc::new(warped))));
        } else {
            out.push((text.placement, Source::Drawn(Rc::new(picture))));
        }
        Ok(())
    }

    /// A layer's canvas through its effect chain into a half-float canvas, cut by its masks,
    /// preserving the layer's blend mode on the resulting canvas placement.
    fn effected(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        (placement, source): (LayerPlacement, Source),
        effects: &[Effect],
        frame: i64,
    ) -> Result<(LayerPlacement, Source), String> {
        let kit = self
            .effects
            .ok_or("a layer with effects, with no effect shaders loaded")?;
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
        if size.0 < 2 || size.1 < 2 {
            return Err("effects on a canvas under two pixels, which v2 does not draw yet".into());
        }
        let picture: &Picture = match &source {
            Source::Media(id) => {
                (self.pictures)(id)
                    .ok_or_else(|| format!("the media `{id}` is not loaded"))?
                    .0
            }
            Source::Drawn(p) => p,
        };
        let mut before = placement;
        before.blend_mode = 0;
        if !kit.masks_before {
            before.masks = Default::default();
        }
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let canvas =
            self.compositor
                .pool()
                .take(self.device, "effect canvas", size, self.format, usage);
        let before_mask = self.rasterize_mask(&before.masks, size)?;
        self.compositor.encode_picture_layers(
            self.device,
            encoder,
            canvas.texture(),
            &[(before, picture, before_mask.as_deref())],
        );
        let canvas_pic = Picture::from_pooled(canvas);
        // `timelineTimeSeconds`: the frame over its timeline's rate
        let time = frame as f64 / scene.fps;
        let passes =
            (kit.plan)(effects, scene.canvas.0, scene.canvas.1, time).ok_or_else(|| {
                format!(
                    "the layer `{}` has an effect v2 does not draw yet",
                    layer.id
                )
            })?;
        let chain: Vec<ChainPass<'_>> = passes
            .iter()
            .map(|p| match p {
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
            })
            .collect();
        let result = kit
            .chain
            .paint(self.device, encoder, &canvas_pic, size, &chain)?;
        let mut after = canvas_placement(scene, layer, frame).map_err(|e| e.0)?;
        after.blend_mode = layer.blend_mode;
        Ok((after, Source::Drawn(Rc::new(result))))
    }

    /// A transition's result at `frame`: each participant drawn (with its effects if any) into a
    /// canvas-sized picture, then the transition shader between them, cut by the track's masks.
    fn transition(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        draw: &TransitionDraw,
        frame: i64,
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
            self.draw_layer(encoder, scene, participant, frame, &mut part_layers)?;
            for (p, _) in &mut part_layers {
                p.masks = Default::default();
            }
            let effects = match self.effects {
                Some(kit) => (kit.effects_for)(scene.timeline, participant, frame),
                None => scene.timeline.effects_for(participant, frame),
            };
            if !effects.is_empty() && !part_layers.is_empty() {
                let drawn = part_layers.pop().expect("participant layer");
                let mut effected =
                    self.effected(encoder, scene, participant, drawn, &effects, frame)?;
                effected.0.masks = Default::default();
                effected.0.blend_mode = 0;
                part_layers.push(effected);
            }
            let usage =
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let target = self.compositor.pool().take(
                self.device,
                "transition participant",
                size,
                self.format,
                usage,
            );
            let layers: Vec<(LayerPlacement, &Picture)> = part_layers
                .iter()
                .map(|(p, s)| Ok((p.clone(), self.resolve_source(s)?)))
                .collect::<Result<_, String>>()?;
            self.compositor
                .encode_picture(self.device, encoder, target.texture(), &layers);
            pictures.push(Picture::from_pooled(target));
        }
        let t = draw.transition;
        let progress = (kit.progress)(draw, frame);
        let result = if let Some(uniforms) = editor_core::transitions::uniforms(
            &t.presentation,
            progress,
            scene.canvas.0,
            scene.canvas.1,
            t.direction,
            &t.properties,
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

    /// A resolved layer tuple for [`Compositor::encode_layers`].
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

/// Builds a `640x360` GPU "MEDIA OFFLINE" placeholder slate used by preview when a clip file is missing.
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

    #[test]
    fn layer_source_cache_evicts_lru_and_clear_empties() {
        let gpu = editor_gpu::device::Gpu::new(false).expect("gpu");
        let pic = Rc::new(Picture::upload(
            &gpu.device,
            &gpu.queue,
            &[255, 0, 0, 255],
            (1, 1),
        ));
        let cache = LayerSourceCache::default();
        for k in 1u64..=5 {
            cache.insert(k, Rc::clone(&pic), None, (1, 1), None);
        }
        assert!(cache.get(1).is_none(), "oldest entry must be evicted");
        assert!(cache.get(2).is_some());
        assert!(cache.get(5).is_some());
        cache.clear();
        assert!(cache.get(5).is_none());
    }
}
