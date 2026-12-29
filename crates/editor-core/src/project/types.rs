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
pub use editor_types::scene3d::{
    Camera3D, CameraDepthOfField, CameraNodeMode, CameraViewPreset, CustomCameraOrbit,
    ExtrusionBevelStyle, ExtrusionDirection, ExtrusionMaterial, ExtrusionSettings, Fog3dMode,
    Fog3dSettings, GltfModelRef, LayerMaterial3D, Light3D, Light3DKind, LightFalloff,
    ResolvedLight3D, Scene3dCameraState, Scene3dMotionBlurSettings, Scene3dSettings, Sky3dKind,
    Sky3dSettings,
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

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineMarker {
    pub id: String,
    pub frame: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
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
    /// Virtual 3D cameras active over frame spans in this timeline.
    pub(crate) cameras: Vec<Camera3D>,
    /// 3D light sources (Point, Spot, Directional, Ambient) active over frame spans in this timeline.
    pub(crate) lights: Vec<Light3D>,
    /// Per-layer 3D extrusion geometry & PBR material settings keyed by `Layer::id`.
    pub(crate) extrusions: BTreeMap<String, ExtrusionSettings>,
    /// Composition-wide 3D scene settings (shading space, sky, fog, 3D motion blur).
    pub(crate) scene_3d: Scene3dSettings,
    pub(crate) markers: Vec<TimelineMarker>,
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
    pub pitch_cents: f64,
    pub eq: Option<AudioEqSettings>,
    pub ducking: Option<AudioDuckingSettings>,
    pub metadata: Option<MetadataValue>,
    /// The source channels this item plays (0-based, in decoded order): one for a mono item, two for a
    /// stereo pair. `None` plays the source downmixed to stereo.
    pub channel_map: Option<Vec<u16>>,
    /// `linkedGroupId`: editorial A/V link group shared by paired clips (video/composition and audio).
    pub linked_group_id: Option<String>,
    /// `originId`: original clip lineage id shared by split halves of one take.
    pub origin_id: Option<String>,
    /// When `false`, the clip is silenced in both preview and export.
    pub enabled: bool,
}

impl AudioItem {
    /// Total pitch shift in semitones (`audioPitchSemitones + audioPitchCents / 100.0`).
    pub fn effective_pitch_semitones(&self) -> f64 {
        self.pitch_semitones + self.pitch_cents / 100.0
    }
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
    pub pitch_cents: f64,
    pub source_start_exact: f64,
    pub source_fps: Option<f64>,
    pub eq: Option<AudioEqSettings>,
    pub ducking: Option<AudioDuckingSettings>,
    /// As [`AudioItem::channel_map`].
    pub channel_map: Option<Vec<u16>>,
}

impl EmbeddedAudio {
    /// Total pitch shift in semitones (`audioPitchSemitones + audioPitchCents / 100.0`).
    pub fn effective_pitch_semitones(&self) -> f64 {
        self.pitch_semitones + self.pitch_cents / 100.0
    }
}

/// How a video or image layer fits inside its transform box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MediaFit {
    Contain,
    Cover,
    Stretch,
}

impl MediaFit {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Contain => "contain",
            Self::Cover => "cover",
            Self::Stretch => "stretch",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    Image {
        media_id: String,
        speed: Option<f64>,
        fit: Option<MediaFit>,
    },
    Composition {
        id: String,
        width: f64,
        height: f64,
        source_start: i64,
        remainder: Option<crate::timeline::position::Remainder>,
        speed: f64,
        source_fps: Option<f64>,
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
        fit: Option<MediaFit>,
    },
    Shape(Box<ShapeStyle>),
    Subtitle(Box<SubtitleSegment>),
    GltfModel(Box<GltfModelRef>),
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
    /// When true, stabilize at the source's own (upright) aspect ratio rather than pre-cropping
    /// to the composition canvas, leaving extra picture room when panning Position X/Y.
    pub keep_full_frame: bool,
}

/// A vertically stacked RGB and alpha video, positioned in native source pixels per frame.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct ShadowPatch {
    pub width: u32,
    pub height: u32,
    pub origins: Vec<[u32; 2]>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShadowPiece {
    pub job_id: String,
    pub start_frame: i64,
    pub frames: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch: Option<ShadowPatch>,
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
    pub enabled: bool,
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
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Track {
    pub id: String,
    pub order: f64,
    pub visible: bool,
    pub solo: bool,
    pub muted: bool,
    pub volume: f64,
    pub locked: bool,
    pub sync_locked: bool,
    /// Pan, output, sends and automation; read on root tracks only (a nested composition plays through
    /// the root track that holds it).
    pub routing: Routing,
    /// Per-track parametric EQ settings (serialized as `audioEq`).
    pub audio_eq: Option<AudioEqSettings>,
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
    /// Optional per-layer 3D surface material (`material3d` JSON) for flat 3D layers.
    pub material_3d: Option<LayerMaterial3D>,
    /// When true on a nested composition layer, 3D child layers flatten into the parent's 3D space.
    pub collapse_transformations: bool,
    pub crop: Option<CropSettings>,
    pub blend_mode: u32,
    pub effects: Vec<Effect>,
    pub layer_styles: Vec<LayerStyle>,
    pub is_guide: bool,
    /// When `false`, the clip produces no picture or sound in preview and export.
    pub enabled: bool,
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
    /// `linkedGroupId`: editorial A/V link group shared by paired clips.
    pub linked_group_id: Option<String>,
    /// `originId`: original clip lineage id shared by split halves of one take.
    pub origin_id: Option<String>,
}

impl Layer {
    /// Creates a layer with default neutral properties (enabled, normal blend, no effects/styles/masks).
    pub fn new(
        id: String,
        track_id: String,
        from: i64,
        duration_in_frames: i64,
        content: Content,
    ) -> Self {
        Self {
            id,
            track_id,
            from,
            duration_in_frames,
            content,
            source_size: None,
            transform: None,
            transform_3d: Transform3D::default(),
            material_3d: None,
            collapse_transformations: false,
            crop: None,
            blend_mode: 0,
            effects: Vec::new(),
            layer_styles: Vec::new(),
            is_guide: false,
            enabled: true,
            auto_orient: AutoOrientMode::Off,
            time_remap: None,
            parent: None,
            motion_layers: Vec::new(),
            motion_modifiers: Vec::new(),
            pin: None,
            live: None,
            live_effects: None,
            fade_in_seconds: 0.0,
            fade_out_seconds: 0.0,
            metadata: None,
            track_matte: None,
            control_overrides: std::collections::BTreeMap::new(),
            linked_group_id: None,
            origin_id: None,
        }
    }

    /// Explicit media fit mode (`contain`, `cover`, `stretch`) on video and image layers.
    pub fn media_fit(&self) -> Option<MediaFit> {
        match &self.content {
            Content::Image { fit, .. } | Content::Video { fit, .. } => *fit,
            _ => None,
        }
    }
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
    pub enabled: bool,
}

#[derive(Debug, Clone)]
pub(crate) enum Item {
    Image(Box<Layer>),
    Mask(MaskLayer),
    Controller(Controller),
    Adjustment(AdjustmentLayer),
    Audio(AudioItem),
}

impl Item {
    pub(crate) fn id(&self) -> &str {
        match self {
            Self::Image(l) => &l.id,
            Self::Mask(m) => &m.id,
            Self::Controller(c) => &c.id,
            Self::Adjustment(a) => &a.id,
            Self::Audio(a) => &a.id,
        }
    }

    pub(crate) fn track_id(&self) -> &str {
        match self {
            Self::Image(l) => &l.track_id,
            Self::Mask(m) => &m.track_id,
            Self::Controller(c) => &c.track_id,
            Self::Adjustment(a) => &a.track_id,
            Self::Audio(a) => &a.track_id,
        }
    }

    pub(crate) fn span(&self) -> (i64, i64) {
        match self {
            Self::Image(l) => (l.from, l.from + l.duration_in_frames),
            Self::Mask(m) => (m.from, m.from + m.duration_in_frames),
            Self::Controller(c) => (c.from, c.from + c.duration_in_frames),
            Self::Adjustment(a) => (a.from, a.from + a.duration_in_frames),
            Self::Audio(a) => (a.from, a.from + a.duration_in_frames),
        }
    }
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

    /// The checks that need no config: names present, the config a versioned `ocio://` URI or a
    /// safe, canonical local `.ocio` path. Whether the config loads and holds these names is the
    /// engine's to check.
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
            if name.is_empty() || name == "default" || name.ends_with("-latest") {
                return Err(format!(
                    "colorManagement.config `{}` is not pinned to a version",
                    self.config
                ));
            }
        } else {
            validate_local_ocio_path(&self.config)?;
        }
        Ok(())
    }
}

/// Validates that a project's non-`ocio://` config path is a safe, canonical local `.ocio` path:
/// refuses Windows UNC/network paths (`\\server\share`, `//server/share`), device paths (`\\.\`,
/// `\\?\`), reserved Windows device names, NTFS alternate data streams, non-canonical traversal
/// segments (`.`, `..`, doubled slashes), and non-`.ocio` files across all platforms.
pub fn validate_local_ocio_path(source: &str) -> Result<(), String> {
    if source.contains('\0') || source.contains('\r') || source.contains('\n') {
        return Err(format!(
            "colorManagement.config `{source}` contains forbidden characters"
        ));
    }
    if source.starts_with(r"\\")
        || source.starts_with("//")
        || source.starts_with(r"\/")
        || source.starts_with(r"/\")
    {
        return Err(format!(
            "colorManagement.config `{source}` is a network or device path and is not allowed"
        ));
    }
    let bytes = source.as_bytes();
    let is_win_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    let is_unix_abs = bytes.first() == Some(&b'/');
    if !is_win_drive && !is_unix_abs {
        return Err(format!(
            "colorManagement.config `{source}` is neither an ocio:// URI nor an absolute path"
        ));
    }
    if is_win_drive && source[2..].contains(':') {
        return Err(format!(
            "colorManagement.config `{source}` contains an unsafe device or stream syntax"
        ));
    }
    let rest = if is_win_drive {
        &source[3..]
    } else {
        &source[1..]
    };
    if rest.is_empty() {
        return Err(format!(
            "colorManagement.config `{source}` must name a `.ocio` file"
        ));
    }
    let mut last_segment = "";
    for seg in rest.split(['/', '\\']) {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(format!(
                "colorManagement.config `{source}` must be canonical without `.`, `..`, or empty segments"
            ));
        }
        let stem = seg.split('.').next().unwrap_or("");
        if matches!(
            stem.to_ascii_uppercase().as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        ) {
            return Err(format!(
                "colorManagement.config `{source}` uses a reserved device name"
            ));
        }
        last_segment = seg;
    }
    let ext_ok = last_segment
        .rsplit_once('.')
        .is_some_and(|(stem, ext)| !stem.is_empty() && ext.eq_ignore_ascii_case("ocio"));
    if !ext_ok {
        return Err(format!(
            "colorManagement.config `{source}` must be a `.ocio` file"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod color_management_path_tests {
    use super::*;

    #[test]
    fn color_management_check_refuses_unsafe_network_device_and_traversal_paths() {
        let mut cm = ColorManagement::aces();
        for bad in [
            r"\\server\share\config.ocio",
            "//server/share/config.ocio",
            r"\\.\pipe\config.ocio",
            r"\\?\C:\configs\show.ocio",
            "//?/C:/configs/show.ocio",
            r"\/server\share\show.ocio",
            r"/\server/share/show.ocio",
            "/configs/../etc/show.ocio",
            "/configs/./show.ocio",
            "/configs//show.ocio",
            r"C:\configs\..\show.ocio",
            r"C:\configs\.\show.ocio",
            r"C:\configs\\show.ocio",
            "C:relative.ocio",
            r"C:\configs\show.ocio:stream",
            r"C:\configs\CON.ocio",
            "/configs/NUL.ocio",
            "/etc/passwd",
            r"C:\Windows\win.ini",
            "/.ocio",
            "file:///configs/show.ocio",
            "relative/show.ocio",
        ] {
            cm.config = bad.to_owned();
            assert!(cm.check().is_err(), "unsafe path `{bad}` must be rejected");
        }
        for good in [
            ColorManagement::STUDIO_CONFIG,
            "/configs/show.ocio",
            "/Volumes/SSD/looks/show.ocio",
            r"C:\configs\show.ocio",
            "C:/configs/show.ocio",
        ] {
            cm.config = good.to_owned();
            assert!(cm.check().is_ok(), "safe config `{good}` must be accepted");
        }
    }
}
