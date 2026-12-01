use crate::audio_dsp::{AudioDuckingSettings, AudioEqSettings};
use crate::effects::Effect;
use crate::graph::Binding;
use crate::keyframes::ItemKeyframes;
use crate::lottie::LottieTiming;
use crate::motion::{MotionAnimationLayer, MotionModifier};
use crate::pin::CornerPin;
use crate::shape::ShapeStyle;
use crate::subtitle::SubtitleSegment;
use crate::text::TextStyle;
use crate::timeline::video::VideoClip;
use crate::transforms::{CropSettings, TransformOverride, TransformProperties};
use crate::transitions::{Transition, Window};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

/// A project: its canvas, background, timeline, sub-compositions, and non-fatal parser warnings.
#[derive(Debug, Clone, PartialEq)]
pub struct Project {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    /// The master bus's gain in dB (`timeline.masterBusDb`), applied to the mix after its soft clip.
    pub master_bus_db: f64,
    /// Master bus EQ (`timeline.busAudioEq`).
    pub bus_audio_eq: Option<AudioEqSettings>,
    /// The background colour's 8-bit codes (`metadata.backgroundColor`; black when absent).
    pub background: [u8; 3],
    pub timeline: Timeline,
    /// `timeline.compositions` by id.
    pub compositions: HashMap<String, Composition>,
    /// Optional top-level `media` map (`id -> native disk path`), ignoring browser URLs.
    pub media: HashMap<String, String>,
    /// Non-fatal warnings emitted while reading (e.g. unknown extra UI fields).
    pub warnings: Vec<String>,
}

/// A timeline's tracks, layers, masks and keyframes: the project's own, or a sub-composition's.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Timeline {
    pub(super) tracks: Vec<Track>,
    pub(super) layers: Vec<Layer>,
    pub(super) masks: Vec<MaskLayer>,
    /// The nulls, which only other items' transforms read.
    pub(super) controllers: Vec<Controller>,
    /// The timeline's `keyframes` by item id (a repeated id: the last entry).
    pub(super) keyframes: HashMap<String, ItemKeyframes>,
    /// The timeline's transitions (`timeline.transitions`) and their windows, resolved once.
    pub(super) transitions: Vec<Transition>,
    pub(super) windows: Vec<Window>,
    pub(super) adjustments: Vec<AdjustmentLayer>,
    /// The audio items, in the list's order.
    pub(super) audio: Vec<AudioItem>,
    /// The end of the timeline's last item.
    pub(super) last_end: i64,
}

/// An audio item as stored (`AudioItem`), before the mix plan joins its track (`Project::audio`).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct AudioItem {
    pub id: String,
    pub track_id: String,
    pub media_id: String,
    pub composition_id: Option<String>,
    pub from: i64,
    pub duration_in_frames: i64,
    /// `sourceStart ?? trimStart ?? 0`, whole source frames.
    pub source_start: i64,
    /// Exact fractional `sourceStart` in source frames.
    pub source_start_exact: f64,
    pub source_fps: Option<f64>,
    pub volume: f64,
    /// Each fade's seconds, curve and curve point (`audioFade*`), resolved to frames by the plan.
    pub fade_in: (f64, f64, f64),
    pub fade_out: (f64, f64, f64),
    pub speed: f64,
    pub is_reversed: bool,
    pub pitch_semitones: f64,
    pub eq: Option<AudioEqSettings>,
    pub ducking: Option<AudioDuckingSettings>,
    /// Extensible per-clip metadata (preserved without parser warnings).
    pub metadata: Option<Value>,
}

/// What a frame draws, bottom first (`Timeline::draws_at`).
#[derive(Debug)]
pub enum Draw<'a> {
    Layer(&'a Layer),
    Transition(Box<TransitionDraw<'a>>),
}

/// An active transition at a frame: its two participants, each with its window stretched over the transition's,
/// and its eased progress.
#[derive(Debug)]
pub struct TransitionDraw<'a> {
    pub transition: &'a Transition,
    pub window: &'a Window,
    /// The outgoing clip, as drawn during the window.
    pub left: Layer,
    /// The incoming clip, as drawn during the window.
    pub right: Layer,
    pub progress: f64,
}

/// A sub-composition (`timeline.compositions[]`): its timeline, frame rate and length.
#[derive(Debug, Clone, PartialEq)]
pub struct Composition {
    pub timeline: Timeline,
    pub fps: f64,
    pub duration_in_frames: i64,
    pub width: f64,
    pub height: f64,
}

/// Audio metadata attached to a `Content::Video` item (`volume`, fades, pitch, EQ, ducking).
#[derive(Debug, Clone, PartialEq)]
pub struct EmbeddedAudio {
    pub muted: bool,
    pub has_src: bool,
    pub volume: f64,
    pub fade_in: (f64, f64, f64),
    pub fade_out: (f64, f64, f64),
    pub speed: f64,
    pub is_reversed: bool,
    pub pitch_semitones: f64,
    pub source_start_exact: f64,
    pub source_fps: Option<f64>,
    pub eq: Option<AudioEqSettings>,
    pub ducking: Option<AudioDuckingSettings>,
}

/// What a visual layer shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    /// A picture of the media library (`mediaId`).
    Image { media_id: String },
    /// A sub-composition (`compositionId`), laid out at `width` × `height` (`compositionWidth`, `compositionHeight`).
    Composition {
        id: String,
        width: f64,
        height: f64,
        source_start: i64,
        speed: f64,
        source_fps: Option<f64>,
    },
    /// A text item (`crate::text`): its style, laid out in its transform's box.
    Text(TextStyle),
    /// A Lottie item: its animation (a media of the library) and its timing (`crate::lottie`).
    Lottie {
        media_id: String,
        timing: LottieTiming,
    },
    /// A video item (`mediaId`).
    Video {
        media_id: String,
        clip: VideoClip,
        speaks: bool,
        embedded_audio: Box<EmbeddedAudio>,
        input_color: Option<String>,
        look: Option<ClipLook>,
        stabilization: Option<Box<StabilizationSettings>>,
        motion_blur: Option<MotionBlurSpec>,
        shadow_pieces: Vec<ShadowPiece>,
        shadow_ranges: Vec<ShadowRange>,
    },
    /// A drawn vector shape (`type: 'shape'`, `isMask: false`, M6): rasterized by `vello_gpu`.
    Shape(Box<ShapeStyle>),
    /// A timed subtitle segment (`type: 'subtitle'`, M6): resolved per frame into a `TextStyle`.
    Subtitle(Box<SubtitleSegment>),
}

/// A creative `.cube` LUT look attached to a clip (`VideoItem.look`).
#[derive(Debug, Clone, PartialEq)]
pub struct ClipLook {
    pub id: String,
    pub intensity: f64,
    /// Optional inline `.cube` text embedded for self-contained projects and tests.
    pub cube: Option<String>,
    pub blue_fastest: bool,
}

/// Vector motion blur & optical-flow slow-motion settings (`VideoItem.motionBlur`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionBlurSpec {
    pub shutter_degrees: f64,
    pub smooth_slow_motion: Option<crate::timeline::motion_blur::SmoothSlowMotion>,
    pub high_detail: bool,
    pub nearest_edges: bool,
}

/// Stabilization settings attached to a video clip (`VideoItem.stabilization`).
#[derive(Debug, Clone, PartialEq)]
pub struct StabilizationSettings {
    pub enabled: bool,
    pub method: String,
    pub params: BTreeMap<String, f64>,
    pub fov: f64,
    pub horizon_lock_percent: f64,
    pub horizon_lock_roll: f64,
    pub adaptive_zoom_seconds: f64,
    pub framing_x: Option<f64>,
    pub framing_y: Option<f64>,
    pub lens_profile: Option<String>,
}

/// One cleaned shadow-removal video piece covering source frames `[start_frame, start_frame + frames)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShadowPiece {
    pub job_id: String,
    pub start_frame: i64,
    pub frames: i64,
    pub file_name: Option<String>,
    pub path: Option<String>,
}

/// One billed shadow-removal frame span `[start_frame, end_frame)` produced by `job_id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShadowRange {
    pub job_id: String,
    pub start_frame: i64,
    pub end_frame: i64,
}

/// The shapes a mask can be (`shapeType`).
#[derive(Debug, Clone, PartialEq)]
pub enum MaskShapeKind {
    Rectangle,
    Ellipse,
    Circle,
    Triangle(TriangleDirection),
    Star { points: f64, inner_radius: f64 },
    Polygon { points: f64 },
    Heart,
    Path(Vec<MaskVertex>),
}

/// The way a triangle points (`direction`, absent: up).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriangleDirection {
    Up,
    Down,
    Left,
    Right,
}

/// A vertex of a path mask (`MaskVertex`): its position and the two handles, normalized to the shape's box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaskVertex {
    pub position: [f64; 2],
    pub in_handle: [f64; 2],
    pub out_handle: [f64; 2],
}

/// A mask: a shape item with `isMask` on its own track, cutting every track below it.
#[derive(Debug, Clone, PartialEq)]
pub struct MaskLayer {
    pub id: String,
    pub track_id: String,
    pub from: i64,
    pub duration_in_frames: i64,
    pub shape: MaskShapeKind,
    pub transform: Option<TransformProperties>,
    /// `maskType: 'clip'` (absent: clip) or `'alpha'`.
    pub clip: bool,
    pub invert: bool,
    /// `maskOpacity` / 100, limited to 0..1 (absent: 1).
    pub opacity: f64,
    /// `maskFeather` in pixels on an alpha mask (0 on a clip; absent: 0).
    pub feather: f64,
    /// The item's `cornerRadius` (absent: 0).
    pub corner_radius: f64,
    /// `transform.aspectRatioLocked` (absent: locked).
    pub aspect_locked: bool,
    /// Its transform parent (`transformParent`, `crate::graph`).
    pub parent: Option<Binding>,
    /// Motion Library live animation layers (`motionLayers`, `crate::motion`).
    pub motion_layers: Vec<MotionAnimationLayer>,
    /// Motion Library live procedural modifiers (`motionModifiers`, `crate::motion`).
    pub motion_modifiers: Vec<MotionModifier>,
    /// What an editor holding it draws in place of its transform (`livePreview.transform`, M4).
    pub live: Option<TransformOverride>,
    /// What an editor holding its path mask draws in place of animated path vertices (`livePreview.pathVertices`, M5).
    pub live_path_vertices: Option<Vec<MaskVertex>>,
}

/// A null (`type: 'controller'`, `controllerKind: 'null'`): a transform other items follow (`crate::graph`), drawn as nothing.
#[derive(Debug, Clone, PartialEq)]
pub struct Controller {
    pub id: String,
    pub track_id: String,
    pub from: i64,
    pub duration_in_frames: i64,
    pub transform: Option<TransformProperties>,
    pub parent: Option<Binding>,
    /// Motion Library live animation layers (`motionLayers`, `crate::motion`).
    pub motion_layers: Vec<MotionAnimationLayer>,
    /// Motion Library live procedural modifiers (`motionModifiers`, `crate::motion`).
    pub motion_modifiers: Vec<MotionModifier>,
    /// What an editor holding it draws in place of its transform (`livePreview.transform`, M4).
    pub live: Option<TransformOverride>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Track {
    pub id: String,
    pub order: f64,
    pub visible: bool,
    pub solo: bool,
    /// Silences its audio items (`muted`).
    pub muted: bool,
    /// Its gain in dB, added to each of its audio items' (`volume`).
    pub volume: f64,
}

/// A visual item on a timeline.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub id: String,
    pub track_id: String,
    pub from: i64,
    pub duration_in_frames: i64,
    pub content: Content,
    /// The picture's size as the item records it (`sourceWidth`, `sourceHeight`).
    pub source_size: Option<(f64, f64)>,
    pub transform: Option<TransformProperties>,
    pub crop: Option<CropSettings>,
    /// The layer's blend mode, its index in `editor_types::blend::BLEND_MODES` (0 normal, also when absent).
    pub blend_mode: u32,
    /// The layer's own enabled effects, in order (`effects`; `crate::effects`).
    pub effects: Vec<Effect>,
    /// Its transform parent (`transformParent`, `crate::graph`).
    pub parent: Option<Binding>,
    /// Motion Library live animation layers (`motionLayers`, `crate::motion`).
    pub motion_layers: Vec<MotionAnimationLayer>,
    /// Motion Library live procedural modifiers (`motionModifiers`, `crate::motion`).
    pub motion_modifiers: Vec<MotionModifier>,
    /// Its corner pin (`cornerPin`, `crate::pin`), when it moves a corner.
    pub pin: Option<CornerPin>,
    /// What an editor holding it draws in place of its transform (`livePreview.transform`, M4).
    pub live: Option<TransformOverride>,
    /// What an editor adjusting its effects draws in place of animated effect params (`livePreview.effects`, M5).
    pub live_effects: Option<Vec<Effect>>,
    /// Extensible per-clip metadata (preserved without parser warnings).
    pub metadata: Option<Value>,
}

/// An adjustment layer (`type: 'adjustment'`).
#[derive(Debug, Clone, PartialEq)]
pub struct AdjustmentLayer {
    pub id: String,
    pub track_id: String,
    pub from: i64,
    pub duration_in_frames: i64,
    pub effects: Vec<Effect>,
    /// What an editor adjusting its effects draws in place of animated effect params (`livePreview.effects`, M5).
    pub live_effects: Option<Vec<Effect>>,
    /// Extensible per-clip metadata (preserved without parser warnings).
    pub metadata: Option<Value>,
}

/// An item of the timeline.
#[derive(Clone)]
pub(super) enum Item {
    Image(Box<Layer>),
    Mask(MaskLayer),
    Controller(Controller),
    Adjustment(AdjustmentLayer),
    Audio(AudioItem),
}

/// Parsed `livePreview` overrides (M4/M5).
#[derive(Default)]
pub(super) struct LivePreview {
    pub transform: Option<TransformOverride>,
    pub path_vertices: Option<Vec<MaskVertex>>,
    pub effects: Option<Vec<Effect>>,
}

/// Cache of previously parsed root items and keyframes (`Project::from_value_memo`).
#[derive(Default)]
pub struct ReadMemo {
    pub(super) items: HashMap<String, (Value, Item, Vec<String>)>,
    pub(super) keyframes: HashMap<String, (Value, ItemKeyframes, Vec<String>)>,
}
