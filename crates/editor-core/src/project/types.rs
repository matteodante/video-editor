use crate::audio::mixer::{AudioBus, Routing};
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
pub use editor_types::WorkingFormat;
pub use editor_types::layer::{
    AutoOrientMode, LayerStyle, MaskBooleanMode, MetadataValue, PathVertex as MaskVertex,
    TrackMatte, TrackMatteMode, Transform3D,
};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, PartialEq)]
pub struct Project {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub master_bus_db: f64,
    pub bus_audio_eq: Option<AudioEqSettings>,
    pub background: [u8; 3],
    /// The precision the engine keeps the project's pictures in (`metadata.workingFormat`, `float16` when absent).
    pub working_format: WorkingFormat,
    /// The project's OpenColorIO pipeline (`metadata.colorManagement`); absent, the project is not colour managed
    /// and renders display-referred.
    pub color_management: Option<ColorManagement>,
    pub timeline: Timeline,
    pub compositions: HashMap<String, Composition>,
    pub media: HashMap<String, String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Timeline {
    pub(crate) tracks: Vec<Track>,
    pub(crate) layers: Vec<Layer>,
    pub(crate) masks: Vec<MaskLayer>,
    pub(crate) controllers: Vec<Controller>,
    pub(crate) keyframes: HashMap<String, ItemKeyframes>,
    pub(crate) transitions: Vec<Transition>,
    pub(crate) windows: Vec<Window>,
    pub(crate) adjustments: Vec<AdjustmentLayer>,
    pub(crate) audio: Vec<AudioItem>,
    pub(crate) last_end: i64,
    /// Submix buses; only the root timeline routes through buses.
    pub(crate) audio_buses: Vec<AudioBus>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AudioItem {
    pub id: String,
    pub track_id: String,
    pub media_id: String,
    pub composition_id: Option<String>,
    pub from: i64,
    pub duration_in_frames: i64,
    pub source_start: i64,
    pub source_start_exact: f64,
    pub source_fps: Option<f64>,
    pub volume: f64,
    pub fade_in: (f64, f64, f64),
    pub fade_out: (f64, f64, f64),
    pub speed: f64,
    pub is_reversed: bool,
    pub pitch_semitones: f64,
    pub eq: Option<AudioEqSettings>,
    pub ducking: Option<AudioDuckingSettings>,
    pub metadata: Option<MetadataValue>,
    /// The source channels this item plays (0-based, in decoded order): one for a mono item, two for a
    /// stereo pair. `None` plays the source downmixed to stereo.
    pub channel_map: Option<Vec<u16>>,
    /// `linkedGroupId`: for a composition's sound, its link to the composition clip it belongs to.
    pub linked_group: Option<String>,
}

#[derive(Debug)]
pub enum Draw<'a> {
    Layer(&'a Layer),
    Transition(Box<TransitionDraw<'a>>),
    Adjustment(&'a AdjustmentLayer),
}

#[derive(Debug)]
pub struct TransitionDraw<'a> {
    pub transition: &'a Transition,
    pub window: &'a Window,
    pub left: Layer,
    pub right: Layer,
    pub left_span: (i64, i64),
    pub right_span: (i64, i64),
    pub progress: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Composition {
    pub timeline: Timeline,
    pub fps: f64,
    pub duration_in_frames: i64,
    pub width: f64,
    pub height: f64,
    pub background: Option<[u8; 3]>,
    pub bus_audio_eq: Option<AudioEqSettings>,
    /// Template controls this composition promotes (empty for an ordinary composition).
    pub controls: Vec<crate::template::PromotedControl>,
}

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
    /// As [`AudioItem::channel_map`].
    pub channel_map: Option<Vec<u16>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    Image {
        media_id: String,
    },
    Composition {
        id: String,
        width: f64,
        height: f64,
        source_start: i64,
        speed: f64,
        source_fps: Option<f64>,
        /// `linkedGroupId`: the clip's link to its sound, an audio item of the same composition in the same group.
        linked_group: Option<String>,
    },
    Text(TextStyle),
    Lottie {
        media_id: String,
        timing: LottieTiming,
    },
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
    Shape(Box<ShapeStyle>),
    Subtitle(Box<SubtitleSegment>),
    Null,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClipLook {
    pub id: String,
    pub intensity: f64,
    pub cube: Option<String>,
    pub blue_fastest: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionBlurSpec {
    pub shutter_degrees: f64,
    pub smooth_slow_motion: Option<crate::timeline::motion_blur::SmoothSlowMotion>,
    pub high_detail: bool,
    pub nearest_edges: bool,
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShadowPiece {
    pub job_id: String,
    pub start_frame: i64,
    pub frames: i64,
    pub file_name: Option<String>,
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShadowRange {
    pub job_id: String,
    pub start_frame: i64,
    pub end_frame: i64,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriangleDirection {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MaskLayer {
    pub id: String,
    pub track_id: String,
    pub from: i64,
    pub duration_in_frames: i64,
    pub shape: MaskShapeKind,
    pub transform: Option<TransformProperties>,
    pub clip: bool,
    pub boolean_mode: MaskBooleanMode,
    pub expansion: f64,
    pub invert: bool,
    pub opacity: f64,
    pub feather: f64,
    pub corner_radius: f64,
    pub aspect_locked: bool,
    pub parent: Option<Binding>,
    pub motion_layers: Vec<MotionAnimationLayer>,
    pub motion_modifiers: Vec<MotionModifier>,
    pub live: Option<TransformOverride>,
    pub live_path_vertices: Option<Vec<MaskVertex>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Controller {
    pub id: String,
    pub track_id: String,
    pub from: i64,
    pub duration_in_frames: i64,
    pub transform: Option<TransformProperties>,
    pub parent: Option<Binding>,
    pub motion_layers: Vec<MotionAnimationLayer>,
    pub motion_modifiers: Vec<MotionModifier>,
    pub live: Option<TransformOverride>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Track {
    pub id: String,
    pub order: f64,
    pub visible: bool,
    pub solo: bool,
    pub muted: bool,
    pub volume: f64,
    /// Pan, output, sends and automation; read on root tracks only (a nested composition plays through
    /// the root track that holds it).
    pub routing: Routing,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub id: String,
    pub track_id: String,
    pub from: i64,
    pub duration_in_frames: i64,
    pub content: Content,
    pub source_size: Option<(f64, f64)>,
    pub transform: Option<TransformProperties>,
    pub transform_3d: Transform3D,
    pub crop: Option<CropSettings>,
    pub blend_mode: u32,
    pub effects: Vec<Effect>,
    pub layer_styles: Vec<LayerStyle>,
    pub is_guide: bool,
    pub auto_orient: AutoOrientMode,
    pub time_remap: Option<f64>,
    pub parent: Option<Binding>,
    pub motion_layers: Vec<MotionAnimationLayer>,
    pub motion_modifiers: Vec<MotionModifier>,
    pub pin: Option<CornerPin>,
    pub live: Option<TransformOverride>,
    pub live_effects: Option<Vec<Effect>>,
    pub fade_in_seconds: f64,
    pub fade_out_seconds: f64,
    pub metadata: Option<MetadataValue>,
    /// The layer of the same composition this one shows through, and what it reads from it.
    pub track_matte: Option<TrackMatte>,
    /// A composition layer's values for its template's promoted controls, by control id.
    pub control_overrides: std::collections::BTreeMap<String, crate::template::ControlValue>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdjustmentLayer {
    pub id: String,
    pub track_id: String,
    pub from: i64,
    pub duration_in_frames: i64,
    pub effects: Vec<Effect>,
    pub live_effects: Option<Vec<Effect>>,
    pub metadata: Option<MetadataValue>,
}

#[derive(Clone)]
pub(super) enum Item {
    Image(Box<Layer>),
    Mask(MaskLayer),
    Controller(Controller),
    Adjustment(AdjustmentLayer),
    Audio(AudioItem),
}

#[derive(Default)]
pub(super) struct LivePreview {
    pub transform: Option<TransformOverride>,
    pub path_vertices: Option<Vec<MaskVertex>>,
    pub effects: Option<Vec<Effect>>,
}

/// A colour-managed project's OpenColorIO pipeline: every layer enters `working_space` through an input transform,
/// effects and compositing run there, and the picture leaves through `display` and `view` (or, for HDR viewing and
/// export, the config's PQ or HLG display under `hdr_view`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ColorManagement {
    /// A built-in config's versioned `ocio://` URI, or the absolute path of a `.ocio` file.
    pub config: String,
    pub working_space: String,
    pub display: String,
    pub view: String,
    pub hdr_view: String,
}

impl ColorManagement {
    /// The built-in ACES 2.0 studio config, pinned by version.
    pub const STUDIO_CONFIG: &'static str = "ocio://studio-config-v4.0.0_aces-v2.0_ocio-v2.5";

    /// ACEScg working space, shown through the ACES 2.0 SDR view on an sRGB display and the 1,000 cd/m² HDR view.
    pub fn aces() -> Self {
        Self {
            config: Self::STUDIO_CONFIG.into(),
            working_space: "ACEScg".into(),
            display: "sRGB - Display".into(),
            view: "ACES 2.0 - SDR 100 nits (Rec.709)".into(),
            hdr_view: "ACES 2.0 - HDR 1000 nits (P3 D65)".into(),
        }
    }

    /// The checks that need no config: names present, the config a versioned `ocio://` URI or an absolute path.
    /// Whether the config loads and holds these names is the engine's to check.
    pub fn check(&self) -> Result<(), String> {
        for (field, value) in [
            ("config", &self.config),
            ("workingSpace", &self.working_space),
            ("display", &self.display),
            ("view", &self.view),
            ("hdrView", &self.hdr_view),
        ] {
            if value.trim().is_empty() {
                return Err(format!("colorManagement.{field} is empty"));
            }
        }
        if let Some(name) = self.config.strip_prefix("ocio://") {
            if name == "default" || name.ends_with("-latest") {
                return Err(format!(
                    "colorManagement.config `{}` is not pinned to a version",
                    self.config
                ));
            }
        } else if !std::path::Path::new(&self.config).is_absolute() {
            return Err(format!(
                "colorManagement.config `{}` is neither an ocio:// URI nor an absolute path",
                self.config
            ));
        }
        Ok(())
    }
}
