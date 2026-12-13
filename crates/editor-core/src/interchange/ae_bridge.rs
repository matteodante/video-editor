//! Pure-Rust After Effects ExtendScript bridge JSON importer (`aeBridgeVersion: "1.0"`).
//!
//! Translates compositions exported by `scripts/ae-export-bridge.jsx` into canonical `2.1`
//! [`Project`] documents — including 2D & 3D layers, Nulls, Adjustment layers, Solids, Shapes,
//! Text + stacked Text Animators, nested precompositions with `collapseTransformations`,
//! closed Bezier masks, keyframes with cubic Bezier ease/hold interpolation, 1-node & 2-node
//! `Camera3D`, `Light3D` (Point, Spot, Directional, Ambient), Expression Controls, and
//! AE expressions — while emitting a structured [`AeImportReport`] listing imported counts and
//! explicit warnings for unsupported third-party AE effects/plugins.

use std::collections::{BTreeMap, HashMap};

use crate::audio::mixer::Routing;
use crate::graph::{Binding, Control, Expression, Reference};
use crate::interchange::{
    DEFAULT_FPS, DEFAULT_HEIGHT, DEFAULT_WIDTH, ImportedProject, InterchangeError,
    InterchangeFormat, InterchangeOptions, InterchangeResult, InterchangeWarning,
    MAX_INTERCHANGE_INPUT_BYTES, TimelineMarker, file_url_to_path, sanitize_fps,
};
use crate::keyframes::{
    Bezier, Easing, EasingConfig, ItemKeyframes, KeyframeLane, TemporalHandle, UnifiedKeyframe,
};
use crate::project::WorkingFormat;
use crate::project::types::{
    AdjustmentLayer, AudioItem, AutoOrientMode, Camera3D, CameraDepthOfField, CameraNodeMode,
    Composition, Content, EmbeddedAudio, Layer, Light3D, Light3DKind, LightFalloff,
    MaskBooleanMode, MaskLayer, MaskShapeKind, MaskVertex, MetadataValue, Project, Timeline, Track,
    TrackMatte, TrackMatteMode, Transform3D,
};
use crate::shape::ShapeStyle;
use crate::text::{HAlign, TextStyle, VAlign};
use crate::text_animator::{
    AnimatorProperties, RangeSelector, RangeShape, RangeUnits, SelectorBasis, SelectorMode,
    TextAnimator, TextSelector,
};
use crate::time::to_rate;
use crate::timeline::position::ClipTiming;
use crate::timeline::video::VideoClip;
use crate::transforms::TransformProperties;
use editor_types::blend::BLEND_MODES;
use editor_types::property::{ExpressionControlKind, PropertyId, PropertyValue};
use editor_types::text::{StrokeCap, StrokeJoin};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Supported After Effects ExtendScript bridge schema version.
pub const AE_BRIDGE_VERSION: &str = "1.0";

const MAX_COMPOSITIONS: usize = 512;
const MAX_LAYERS_PER_COMP: usize = 2_048;
const MAX_KEYFRAMES_PER_PROP: usize = 65_536;

/// One unsupported third-party or unmapped AE effect/plugin recorded during import.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AeUnsupportedEffect {
    pub comp_name: String,
    pub layer_id: String,
    pub layer_name: String,
    pub effect_name: String,
    pub match_name: String,
}

/// Structured summary report returned alongside an imported After Effects bridge project.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AeImportReport {
    pub project_name: String,
    pub ae_bridge_version: String,
    pub after_effects_version: String,
    pub compositions_imported: usize,
    pub layers_imported: usize,
    pub layers_3d: usize,
    pub null_layers: usize,
    pub text_layers: usize,
    pub shape_layers: usize,
    pub adjustment_layers: usize,
    pub masks_imported: usize,
    pub cameras_imported: usize,
    pub lights_imported: usize,
    pub keyframes_imported: usize,
    pub expressions_imported: usize,
    pub expression_controls_imported: usize,
    pub unsupported_effects: Vec<AeUnsupportedEffect>,
    pub warnings: Vec<InterchangeWarning>,
}

/// Complete output of [`import_ae_bridge_json`], pairing the canonical [`ImportedProject`] with
/// its structured [`AeImportReport`].
#[derive(Clone, Debug, PartialEq)]
pub struct AeImportOutput {
    pub imported: ImportedProject,
    pub report: AeImportReport,
}

// ---------------------------------------------------------------------------
// Wire schema emitted by `scripts/ae-export-bridge.jsx`
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AeBridgeDoc {
    ae_bridge_version: String,
    #[serde(default)]
    after_effects_version: String,
    #[serde(default)]
    project_name: String,
    #[serde(default)]
    active_comp_id: Option<String>,
    #[serde(default)]
    compositions: Vec<AeComp>,
    #[serde(default)]
    unsupported_effects: Vec<AeTopLevelUnsupportedEffect>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AeTopLevelUnsupportedEffect {
    #[serde(default)]
    comp_name: String,
    #[serde(default)]
    layer_index: i64,
    #[serde(default)]
    layer_name: String,
    #[serde(default)]
    effect_name: String,
    #[serde(default)]
    match_name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AeComp {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
    #[serde(default)]
    fps: f64,
    #[serde(default)]
    duration: f64,
    #[serde(default)]
    background_color: Option<Vec<f64>>,
    #[serde(default)]
    markers: Vec<AeMarker>,
    #[serde(default)]
    layers: Vec<AeLayer>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AeMarker {
    #[serde(default)]
    time: f64,
    #[serde(default)]
    duration: f64,
    #[serde(default)]
    comment: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AeLayer {
    #[serde(default)]
    id: String,
    #[serde(default)]
    index: i64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    kind: String,
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    three_d_layer: bool,
    #[serde(default)]
    guide_layer: bool,
    #[serde(default)]
    collapse_transformations: bool,
    #[serde(default)]
    blending_mode: String,
    #[serde(default)]
    in_point: f64,
    #[serde(default)]
    out_point: f64,
    #[serde(default)]
    start_time: f64,
    #[serde(default = "default_stretch")]
    stretch: f64,
    #[serde(default)]
    parent_index: Option<i64>,
    #[serde(default)]
    track_matte_type: String,
    #[serde(default)]
    auto_orient: String,
    #[serde(default)]
    source: AeSource,
    #[serde(default)]
    transform: AeTransform,
    #[serde(default)]
    masks: Vec<AeMask>,
    #[serde(default)]
    text: Option<AeTextData>,
    #[serde(default)]
    shape: Option<AeShapeData>,
    #[serde(default)]
    camera: Option<AeCameraData>,
    #[serde(default)]
    light: Option<AeLightData>,
    #[serde(default)]
    effects: Vec<AeEffectRecord>,
    #[serde(default)]
    expression_controls: Vec<AeExpressionControl>,
}

fn default_true() -> bool {
    true
}

fn default_stretch() -> f64 {
    100.0
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AeSource {
    #[serde(default)]
    footage_path: String,
    #[serde(default)]
    is_still: bool,
    #[serde(default)]
    precomp_id: Option<String>,
    #[serde(default)]
    solid_color: Option<Vec<f64>>,
    #[serde(default)]
    width: Option<f64>,
    #[serde(default)]
    height: Option<f64>,
    #[serde(default)]
    has_video: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AeTransform {
    #[serde(default)]
    anchor_point: Option<AeProperty>,
    #[serde(default)]
    position: Option<AeProperty>,
    #[serde(default)]
    scale: Option<AeProperty>,
    #[serde(default)]
    rotation: Option<AeProperty>,
    #[serde(default)]
    x_rotation: Option<AeProperty>,
    #[serde(default)]
    y_rotation: Option<AeProperty>,
    #[serde(default)]
    z_rotation: Option<AeProperty>,
    #[serde(default)]
    orientation: Option<AeProperty>,
    #[serde(default)]
    opacity: Option<AeProperty>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AeProperty {
    #[serde(default)]
    value: Option<Value>,
    #[serde(default)]
    expression: Option<String>,
    #[serde(default)]
    expression_enabled: bool,
    #[serde(default)]
    keyframes: Vec<AeKeyframe>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AeKeyframe {
    #[serde(default)]
    time: f64,
    #[serde(default)]
    value: Value,
    #[serde(default)]
    in_type: String,
    #[serde(default)]
    out_type: String,
    #[serde(default)]
    in_ease: Vec<AeEase>,
    #[serde(default)]
    out_ease: Vec<AeEase>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AeEase {
    #[serde(default)]
    speed: f64,
    #[serde(default)]
    influence: f64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AePath {
    #[serde(default)]
    vertices: Vec<Vec<f64>>,
    #[serde(default)]
    in_tangents: Vec<Vec<f64>>,
    #[serde(default)]
    out_tangents: Vec<Vec<f64>>,
    #[serde(default = "default_true")]
    closed: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AeMask {
    #[serde(default)]
    mode: String,
    #[serde(default)]
    inverted: bool,
    #[serde(default)]
    path: Option<AePath>,
    #[serde(default)]
    opacity: Option<AeProperty>,
    #[serde(default)]
    feather: Option<AeProperty>,
    #[serde(default)]
    expansion: Option<AeProperty>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AeTextData {
    #[serde(default)]
    source_text: AeSourceText,
    #[serde(default)]
    animators: Vec<AeTextAnimator>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AeSourceText {
    #[serde(default)]
    text: String,
    #[serde(default)]
    font: String,
    #[serde(default)]
    font_size: f64,
    #[serde(default)]
    fill_color: Option<Vec<f64>>,
    #[serde(default)]
    stroke_color: Option<Vec<f64>>,
    #[serde(default)]
    stroke_width: f64,
    #[serde(default)]
    justification: String,
    #[serde(default)]
    tracking: f64,
    #[serde(default)]
    leading: Option<f64>,
    #[serde(default)]
    expression: Option<String>,
    #[serde(default)]
    expression_enabled: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AeTextAnimator {
    #[serde(default)]
    name: String,
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    properties: AeTextAnimatorProps,
    #[serde(default)]
    selectors: Vec<AeTextRangeSelector>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AeTextAnimatorProps {
    #[serde(default)]
    position: Option<AeProperty>,
    #[serde(default)]
    scale: Option<AeProperty>,
    #[serde(default)]
    rotation: Option<AeProperty>,
    #[serde(default)]
    tracking: Option<AeProperty>,
    #[serde(default)]
    opacity: Option<AeProperty>,
    #[serde(default)]
    fill_color: Option<AeProperty>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AeTextRangeSelector {
    #[serde(default)]
    start: Option<AeProperty>,
    #[serde(default)]
    end: Option<AeProperty>,
    #[serde(default)]
    offset: Option<AeProperty>,
    #[serde(default)]
    units: String,
    #[serde(default)]
    based_on: String,
    #[serde(default)]
    shape: String,
    #[serde(default)]
    smoothness: Option<f64>,
    #[serde(default)]
    ease_high: Option<f64>,
    #[serde(default)]
    ease_low: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AeShapeData {
    #[serde(default)]
    shape_kind: String,
    #[serde(default)]
    fill_color: Option<Vec<f64>>,
    #[serde(default)]
    stroke_color: Option<Vec<f64>>,
    #[serde(default)]
    stroke_width: f64,
    #[serde(default)]
    corner_radius: f64,
    #[serde(default)]
    size: Option<Vec<f64>>,
    #[serde(default)]
    path: Option<AePath>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AeCameraData {
    #[serde(default)]
    mode: String,
    #[serde(default)]
    point_of_interest: Option<AeProperty>,
    #[serde(default)]
    zoom: Option<AeProperty>,
    #[serde(default)]
    focal_length: Option<f64>,
    #[serde(default)]
    depth_of_field: Option<AeProperty>,
    #[serde(default)]
    focus_distance: Option<AeProperty>,
    #[serde(default)]
    aperture: Option<AeProperty>,
    #[serde(default)]
    blur_level: Option<AeProperty>,
    #[serde(default)]
    film_size_mm: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AeLightData {
    #[serde(default)]
    light_type: String,
    #[serde(default)]
    point_of_interest: Option<AeProperty>,
    #[serde(default)]
    intensity: Option<AeProperty>,
    #[serde(default)]
    color: Option<AeProperty>,
    #[serde(default)]
    cone_angle: Option<AeProperty>,
    #[serde(default)]
    cone_feather: Option<AeProperty>,
    #[serde(default)]
    falloff: Option<AeProperty>,
    #[serde(default)]
    radius: Option<AeProperty>,
    #[serde(default)]
    falloff_distance: Option<AeProperty>,
    #[serde(default)]
    casts_shadows: Option<AeProperty>,
    #[serde(default)]
    shadow_darkness: Option<AeProperty>,
    #[serde(default)]
    shadow_diffusion: Option<AeProperty>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AeEffectRecord {
    #[serde(default)]
    name: String,
    #[serde(default)]
    match_name: String,
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    is_expression_control: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AeExpressionControl {
    #[serde(default)]
    name: String,
    #[serde(default)]
    kind: String,
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    property: Option<AeProperty>,
}

// ---------------------------------------------------------------------------
// Public entry points
// ---------------------------------------------------------------------------

/// Imports an After Effects ExtendScript bridge JSON payload (`aeBridgeVersion: "1.0"`)
/// into a canonical `2.1` [`ImportedProject`] plus a structured [`AeImportReport`].
pub fn import_ae_bridge_json(
    json_text: &str,
    options: &InterchangeOptions,
) -> Result<AeImportOutput, InterchangeError> {
    if json_text.len() > MAX_INTERCHANGE_INPUT_BYTES {
        return Err(InterchangeError::new(
            InterchangeFormat::AeBridge,
            format!(
                "input size {} exceeds maximum allowed {} bytes",
                json_text.len(),
                MAX_INTERCHANGE_INPUT_BYTES
            ),
        ));
    }
    let doc: AeBridgeDoc = serde_json::from_str(json_text).map_err(|e| {
        InterchangeError::new(
            InterchangeFormat::AeBridge,
            format!("parse AE bridge JSON: {e}"),
        )
    })?;

    if doc.ae_bridge_version.trim() != AE_BRIDGE_VERSION {
        return Err(InterchangeError::new(
            InterchangeFormat::AeBridge,
            format!(
                "unsupported aeBridgeVersion {:?} (expected {:?})",
                doc.ae_bridge_version, AE_BRIDGE_VERSION
            ),
        ));
    }
    if doc.compositions.is_empty() {
        return Err(InterchangeError::new(
            InterchangeFormat::AeBridge,
            "AE bridge JSON contains no compositions",
        ));
    }
    if doc.compositions.len() > MAX_COMPOSITIONS {
        return Err(InterchangeError::new(
            InterchangeFormat::AeBridge,
            format!(
                "composition count {} exceeds cap {MAX_COMPOSITIONS}",
                doc.compositions.len()
            ),
        ));
    }

    let active_idx = doc
        .active_comp_id
        .as_deref()
        .and_then(|id| doc.compositions.iter().position(|c| c.id == id))
        .unwrap_or(0);
    let active_comp = &doc.compositions[active_idx];

    let project_name = options
        .name
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            let n = doc.project_name.trim();
            if n.is_empty() {
                None
            } else {
                Some(n.to_owned())
            }
        })
        .unwrap_or_else(|| {
            if active_comp.name.trim().is_empty() {
                "Imported AE Composition".into()
            } else {
                active_comp.name.clone()
            }
        });

    let mut report = AeImportReport {
        project_name: project_name.clone(),
        ae_bridge_version: doc.ae_bridge_version.clone(),
        after_effects_version: doc.after_effects_version.clone(),
        ..AeImportReport::default()
    };

    let mut media: HashMap<String, String> = HashMap::new();
    let mut media_by_path: BTreeMap<String, String> = BTreeMap::new();
    let mut next_media_seq = 1usize;

    let comp_dims: HashMap<&str, (u32, u32, f64)> = doc
        .compositions
        .iter()
        .map(|c| {
            let w = if c.width > 0 {
                c.width.clamp(1, 16384)
            } else {
                options.default_width.unwrap_or(DEFAULT_WIDTH)
            };
            let h = if c.height > 0 {
                c.height.clamp(1, 16384)
            } else {
                options.default_height.unwrap_or(DEFAULT_HEIGHT)
            };
            let fps = if c.fps.is_finite() && c.fps > 0.0 {
                sanitize_fps(c.fps)
            } else {
                sanitize_fps(options.default_fps.unwrap_or(DEFAULT_FPS))
            };
            (c.id.as_str(), (w, h, fps))
        })
        .collect();

    let (root_w, root_h, root_fps) = comp_dims.get(active_comp.id.as_str()).copied().unwrap_or((
        DEFAULT_WIDTH,
        DEFAULT_HEIGHT,
        DEFAULT_FPS,
    ));
    let root_bg = rgb_from_unit_vec(active_comp.background_color.as_deref()).unwrap_or([0, 0, 0]);

    let (root_timeline, root_markers) = convert_composition(
        active_comp,
        root_w,
        root_h,
        root_fps,
        &comp_dims,
        &mut media,
        &mut media_by_path,
        &mut next_media_seq,
        &mut report,
    );
    report.compositions_imported += 1;

    let mut compositions = HashMap::new();
    for (idx, comp) in doc.compositions.iter().enumerate() {
        if idx == active_idx {
            continue;
        }
        let (cw, ch, cfps) = comp_dims
            .get(comp.id.as_str())
            .copied()
            .unwrap_or((root_w, root_h, root_fps));
        let (tl, _markers) = convert_composition(
            comp,
            cw,
            ch,
            cfps,
            &comp_dims,
            &mut media,
            &mut media_by_path,
            &mut next_media_seq,
            &mut report,
        );
        let dur_frames = if comp.duration.is_finite() && comp.duration > 0.0 {
            (comp.duration * cfps).round().max(1.0) as i64
        } else {
            tl.last_end.max(1)
        };
        compositions.insert(
            comp.id.clone(),
            Composition {
                timeline: tl,
                fps: cfps,
                duration_in_frames: dur_frames,
                width: f64::from(cw),
                height: f64::from(ch),
                background: rgb_from_unit_vec(comp.background_color.as_deref()),
                bus_audio_eq: None,
                controls: Vec::new(),
            },
        );
        report.compositions_imported += 1;
    }

    // Include any top-level unsupported effect entries not already reported from layer records.
    for entry in &doc.unsupported_effects {
        let already = report.unsupported_effects.iter().any(|u| {
            u.comp_name == entry.comp_name
                && u.layer_name == entry.layer_name
                && u.effect_name == entry.effect_name
                && u.match_name == entry.match_name
        });
        if !already && (!entry.effect_name.is_empty() || !entry.match_name.is_empty()) {
            let lid = format!("layer-{}", entry.layer_index);
            report.unsupported_effects.push(AeUnsupportedEffect {
                comp_name: entry.comp_name.clone(),
                layer_id: lid.clone(),
                layer_name: entry.layer_name.clone(),
                effect_name: entry.effect_name.clone(),
                match_name: entry.match_name.clone(),
            });
            report.warnings.push(InterchangeWarning::warning(
                "unsupported_ae_effect",
                None,
                Some(lid),
                format!(
                    "Unsupported After Effects plugin `{}` ({}) on layer `{}` in comp `{}` was skipped",
                    entry.effect_name, entry.match_name, entry.layer_name, entry.comp_name
                ),
            ));
        }
    }

    let project = Project {
        width: root_w,
        height: root_h,
        fps: root_fps,
        master_bus_db: 0.0,
        bus_audio_eq: None,
        background: root_bg,
        working_format: WorkingFormat::Float16,
        color_management: None,
        timeline: root_timeline,
        compositions,
        media,
        warnings: Vec::new(),
    };

    Ok(AeImportOutput {
        imported: ImportedProject {
            name: project_name,
            project,
            markers: root_markers,
        },
        report,
    })
}

/// Interchange adapter matching `import_project_bytes` for [`InterchangeFormat::AeBridge`].
pub fn import_ae_bridge(
    json_text: &str,
    options: &InterchangeOptions,
) -> Result<InterchangeResult<ImportedProject>, InterchangeError> {
    let out = import_ae_bridge_json(json_text, options)?;
    Ok(InterchangeResult::new(out.imported, out.report.warnings))
}

// ---------------------------------------------------------------------------
// Composition & Layer translation helpers
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn convert_composition(
    comp: &AeComp,
    width: u32,
    height: u32,
    fps: f64,
    comp_dims: &HashMap<&str, (u32, u32, f64)>,
    media: &mut HashMap<String, String>,
    media_by_path: &mut BTreeMap<String, String>,
    next_media_seq: &mut usize,
    report: &mut AeImportReport,
) -> (Timeline, Vec<TimelineMarker>) {
    let comp_w = f64::from(width);
    let comp_h = f64::from(height);
    let comp_dur_frames = if comp.duration.is_finite() && comp.duration > 0.0 {
        (comp.duration * fps).round().max(1.0) as i64
    } else {
        (5.0 * fps).round() as i64
    };

    let mut tracks: Vec<Track> = Vec::new();
    let mut layers: Vec<Layer> = Vec::new();
    let mut audio: Vec<AudioItem> = Vec::new();
    let mut masks: Vec<MaskLayer> = Vec::new();
    let mut adjustments: Vec<AdjustmentLayer> = Vec::new();
    let mut cameras: Vec<Camera3D> = Vec::new();
    let mut lights: Vec<Light3D> = Vec::new();
    let mut keyframes: HashMap<String, ItemKeyframes> = HashMap::new();

    // Pre-assign stable layer IDs by AE layer index so parenting and track mattes resolve cleanly.
    let layer_count = comp.layers.len().min(MAX_LAYERS_PER_COMP);
    let mut index_to_id: HashMap<i64, String> = HashMap::with_capacity(layer_count);
    for (pos, ae_layer) in comp.layers.iter().take(layer_count).enumerate() {
        let idx = if ae_layer.index > 0 {
            ae_layer.index
        } else {
            (pos + 1) as i64
        };
        let id = if !ae_layer.id.trim().is_empty() {
            ae_layer.id.clone()
        } else {
            format!("{}-layer-{idx}", comp.id)
        };
        index_to_id.insert(idx, id);
    }

    for (pos, ae_layer) in comp.layers.iter().take(layer_count).enumerate() {
        let idx = if ae_layer.index > 0 {
            ae_layer.index
        } else {
            (pos + 1) as i64
        };
        let layer_id = index_to_id
            .get(&idx)
            .cloned()
            .unwrap_or_else(|| format!("{}-layer-{idx}", comp.id));
        let track_id = format!("ae-track-{}-{idx}", comp.id);
        let order = (layer_count.saturating_sub(pos)) as f64;
        tracks.push(Track {
            id: track_id.clone(),
            order,
            visible: ae_layer.enabled,
            solo: false,
            muted: false,
            volume: 0.0,
            locked: false,
            sync_locked: true,
            routing: Routing::default(),
            audio_eq: None,
        });

        let effective_in = if ae_layer.in_point.is_finite() {
            ae_layer.in_point.max(0.0)
        } else {
            0.0
        };
        let layer_start_time = if ae_layer.start_time.is_finite() {
            ae_layer.start_time
        } else {
            0.0
        };
        let from = sec_to_frame(effective_in, fps).max(0);
        let out_frame = if ae_layer.out_point.is_finite() && ae_layer.out_point > ae_layer.in_point
        {
            sec_to_frame(ae_layer.out_point, fps)
        } else {
            comp_dur_frames
        };
        let duration_in_frames = (out_frame - from).max(1);
        let parent_id = ae_layer
            .parent_index
            .and_then(|pi| index_to_id.get(&pi).cloned());

        // Record unsupported third-party effects on every layer type.
        for fx in &ae_layer.effects {
            if fx.is_expression_control {
                continue;
            }
            let status_note = if fx.enabled { "" } else { " [disabled]" };
            report.unsupported_effects.push(AeUnsupportedEffect {
                comp_name: comp.name.clone(),
                layer_id: layer_id.clone(),
                layer_name: ae_layer.name.clone(),
                effect_name: fx.name.clone(),
                match_name: fx.match_name.clone(),
            });
            report.warnings.push(InterchangeWarning::warning(
                "unsupported_ae_effect",
                Some(track_id.clone()),
                Some(layer_id.clone()),
                format!(
                    "Unsupported After Effects effect `{}` ({}){} on layer `{}` in comp `{}` was skipped",
                    fx.name, fx.match_name, status_note, ae_layer.name, comp.name
                ),
            ));
        }

        let kind_lower = ae_layer.kind.trim().to_ascii_lowercase();
        let mut item_kf = ItemKeyframes::default();

        // Import Expression Controls on this layer.
        for (c_idx, ctrl) in ae_layer.expression_controls.iter().enumerate() {
            if !ctrl.enabled {
                continue;
            }
            if let Some(kind) = parse_expression_control_kind(&ctrl.kind) {
                let ctrl_id = format!("ctrl-{idx}-{}", c_idx + 1);
                let val = extract_control_value(kind, ctrl.property.as_ref());
                item_kf.controls.push(Control {
                    id: ctrl_id.clone(),
                    name: if ctrl.name.trim().is_empty() {
                        format!("Control {}", c_idx + 1)
                    } else {
                        ctrl.name.clone()
                    },
                    kind,
                    value: val,
                });
                report.expression_controls_imported += 1;
                if let Some(prop) = &ctrl.property {
                    let pid = PropertyId::ExpressionControl {
                        kind,
                        control_id: ctrl_id,
                    };
                    if let Some(lane) =
                        convert_property_keyframes(pid.clone(), prop, from, fps, None, None)
                    {
                        report.keyframes_imported += lane.keyframes.len();
                        item_kf.lanes.push(lane);
                    }
                    import_property_expression(
                        pid,
                        prop,
                        &layer_id,
                        &track_id,
                        &mut item_kf,
                        report,
                    );
                }
            }
        }

        // Convert Camera3D layers directly into `timeline.cameras`.
        if kind_lower == "camera" {
            let cam = convert_camera_layer(
                ae_layer,
                &layer_id,
                &track_id,
                from,
                duration_in_frames,
                comp_w,
                comp_h,
                fps,
                parent_id,
                &mut item_kf,
                report,
            );
            cameras.push(cam);
            report.cameras_imported += 1;
            report.layers_imported += 1;
            report.layers_3d += 1;
            if !is_item_kf_empty(&item_kf) {
                keyframes.insert(layer_id, item_kf);
            }
            continue;
        }

        // Convert Light3D layers directly into `timeline.lights`.
        if kind_lower == "light" {
            let light = convert_light_layer(
                ae_layer,
                &layer_id,
                &track_id,
                from,
                duration_in_frames,
                comp_w,
                comp_h,
                fps,
                parent_id,
                &mut item_kf,
                report,
            );
            lights.push(light);
            report.lights_imported += 1;
            report.layers_imported += 1;
            report.layers_3d += 1;
            if !is_item_kf_empty(&item_kf) {
                keyframes.insert(layer_id, item_kf);
            }
            continue;
        }

        // Convert Adjustment layers into `timeline.adjustments`.
        if kind_lower == "adjustment" {
            let mut meta = BTreeMap::new();
            meta.insert("name".into(), MetadataValue::String(ae_layer.name.clone()));
            adjustments.push(AdjustmentLayer {
                id: layer_id.clone(),
                track_id: track_id.clone(),
                from,
                duration_in_frames,
                effects: Vec::new(),
                live_effects: None,
                metadata: Some(MetadataValue::Object(meta)),
            });
            report.adjustment_layers += 1;
            report.layers_imported += 1;
            if !is_item_kf_empty(&item_kf) {
                keyframes.insert(layer_id, item_kf);
            }
            continue;
        }

        // Route audio-only footage layers directly into `timeline.audio`.
        let is_footage_kind = !matches!(
            kind_lower.as_str(),
            "camera" | "light" | "adjustment" | "null" | "text" | "shape" | "solid" | "precomp"
        );
        let is_audio_only = kind_lower == "audio"
            || (is_footage_kind
                && !ae_layer.source.is_still
                && !is_still_extension(&ae_layer.source.footage_path)
                && (is_audio_extension(&ae_layer.source.footage_path)
                    || ae_layer.source.has_video == Some(false)
                    || (ae_layer.source.width == Some(0.0)
                        && ae_layer.source.height == Some(0.0)
                        && !ae_layer.source.footage_path.trim().is_empty())));
        if is_audio_only {
            if let Some(tr) = tracks.last_mut() {
                tr.muted = !ae_layer.enabled;
            }
            let media_id = register_media_path(
                &ae_layer.source.footage_path,
                media,
                media_by_path,
                next_media_seq,
            );
            let speed = stretch_to_speed(ae_layer.stretch);
            let src_start = ((effective_in - layer_start_time).max(0.0) * speed * fps).round();
            let mut meta = BTreeMap::new();
            if !ae_layer.name.is_empty() {
                meta.insert("name".into(), MetadataValue::String(ae_layer.name.clone()));
            }
            audio.push(AudioItem {
                id: layer_id.clone(),
                track_id,
                media_id,
                composition_id: None,
                from,
                duration_in_frames,
                source_start: src_start.max(0.0).floor() as i64,
                source_start_exact: src_start.max(0.0),
                source_fps: Some(fps),
                volume: 0.0,
                fade_in: (0.0, 0.0, 0.52),
                fade_out: (0.0, 0.0, 0.52),
                speed,
                is_reversed: ae_layer.stretch < 0.0,
                pitch_semitones: 0.0,
                pitch_cents: 0.0,
                eq: None,
                ducking: None,
                metadata: if meta.is_empty() {
                    None
                } else {
                    Some(MetadataValue::Object(meta))
                },
                channel_map: None,
                linked_group_id: None,
                origin_id: None,
            });
            report.layers_imported += 1;
            if !is_item_kf_empty(&item_kf) {
                keyframes.insert(layer_id, item_kf);
            }
            continue;
        }

        // Convert layer transform (2D + 3D), keyframes, and expressions.
        let src_w = ae_layer
            .source
            .width
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(comp_w);
        let src_h = ae_layer
            .source
            .height
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(comp_h);

        let (transform_2d, transform_3d) = convert_transform(
            ae_layer,
            comp_w,
            comp_h,
            src_w,
            src_h,
            from,
            fps,
            &layer_id,
            &track_id,
            &mut item_kf,
            report,
        );
        if transform_3d.is_3d {
            report.layers_3d += 1;
        }

        let binding = parent_id.map(|pid| {
            let local_ref = Reference {
                x: transform_2d.x.unwrap_or(0.0),
                y: transform_2d.y.unwrap_or(0.0),
                width: transform_2d.width.unwrap_or(src_w),
                height: transform_2d.height.unwrap_or(src_h),
                rotation: transform_2d.rotation.unwrap_or(0.0),
                anchor_x: transform_2d.anchor_x.unwrap_or(src_w * 0.5),
                anchor_y: transform_2d.anchor_y.unwrap_or(src_h * 0.5),
                flip_horizontal: false,
                flip_vertical: false,
            };
            Binding {
                parent: Some(pid),
                parent_reference: None,
                child_local: local_ref,
                child_world: local_ref,
            }
        });

        let track_matte = parse_track_matte(&ae_layer.track_matte_type).and_then(|mode| {
            // In AE, a layer's track matte defaults to the layer directly above it (`idx - 1`).
            index_to_id.get(&(idx - 1)).map(|matte_id| TrackMatte {
                layer_id: matte_id.clone(),
                mode,
            })
        });

        let content = match kind_lower.as_str() {
            "null" => {
                report.null_layers += 1;
                Content::Null
            }
            "text" => {
                report.text_layers += 1;
                let style = convert_text_content(
                    ae_layer.text.as_ref(),
                    from,
                    fps,
                    &layer_id,
                    &track_id,
                    &mut item_kf,
                    report,
                );
                Content::Text(style)
            }
            "shape" => {
                report.shape_layers += 1;
                Content::Shape(Box::new(convert_shape_content(
                    ae_layer.shape.as_ref(),
                    comp_w,
                    comp_h,
                )))
            }
            "solid" => {
                report.shape_layers += 1;
                let color = rgb_from_unit_vec(ae_layer.source.solid_color.as_deref())
                    .unwrap_or([128, 128, 128]);
                Content::Shape(Box::new(ShapeStyle {
                    shape: MaskShapeKind::Rectangle,
                    corner_radius: 0.0,
                    aspect_locked: false,
                    path_closed: true,
                    fill_enabled: true,
                    fill_color: Some(color),
                    fill_gradient: None,
                    stroke_enabled: false,
                    stroke_color: None,
                    stroke_width: 0.0,
                    stroke_cap: StrokeCap::Butt,
                    stroke_join: StrokeJoin::Miter,
                    stroke_miter_limit: 4.0,
                    trim_start: 0.0,
                    trim_end: 100.0,
                    trim_offset: 0.0,
                    taper_start_width: 100.0,
                    taper_end_width: 100.0,
                    taper_start_length: 0.0,
                    taper_end_length: 0.0,
                    live_path_vertices: None,
                }))
            }
            "precomp" => {
                let target_id = ae_layer
                    .source
                    .precomp_id
                    .clone()
                    .unwrap_or_else(|| format!("missing-precomp-{idx}"));
                let (pw, ph, pfps) = comp_dims
                    .get(target_id.as_str())
                    .copied()
                    .unwrap_or((width, height, fps));
                let speed = stretch_to_speed(ae_layer.stretch);
                if ae_layer.stretch < 0.0 {
                    report.warnings.push(InterchangeWarning::warning(
                        "unsupported_ae_reverse_stretch",
                        Some(track_id.clone()),
                        Some(layer_id.clone()),
                        format!(
                            "After Effects precomp layer `{}` has negative stretch ({}%); reversed playback is not supported and was imported forward",
                            ae_layer.name, ae_layer.stretch
                        ),
                    ));
                }
                let src_start =
                    sec_to_frame((effective_in - layer_start_time).max(0.0) * speed, pfps);
                Content::Composition {
                    id: target_id,
                    width: f64::from(pw),
                    height: f64::from(ph),
                    source_start: src_start,
                    speed,
                    source_fps: Some(pfps),
                }
            }
            _ => {
                // AV / footage layer -> Image if still, else Video.
                let media_id = register_media_path(
                    &ae_layer.source.footage_path,
                    media,
                    media_by_path,
                    next_media_seq,
                );
                if ae_layer.source.is_still || is_still_extension(&ae_layer.source.footage_path) {
                    Content::Image {
                        media_id,
                        speed: None,
                    }
                } else {
                    let speed = stretch_to_speed(ae_layer.stretch);
                    if ae_layer.stretch < 0.0 {
                        report.warnings.push(InterchangeWarning::warning(
                            "unsupported_ae_reverse_stretch",
                            Some(track_id.clone()),
                            Some(layer_id.clone()),
                            format!(
                                "After Effects video layer `{}` has negative stretch ({}%); reversed video playback is not supported and was imported forward",
                                ae_layer.name, ae_layer.stretch
                            ),
                        ));
                    }
                    let src_start =
                        ((effective_in - layer_start_time).max(0.0) * speed * fps).round();
                    let clip = VideoClip {
                        timing: ClipTiming {
                            curve_kind: true,
                            source_start: Some(src_start),
                            source_end: None,
                            source_rate: Some(to_rate(fps)),
                            speed: Some(speed),
                            speed_curve: None,
                            remainder: None,
                            reversed: false,
                            duration_in_frames: Some(duration_in_frames as f64),
                        },
                        from,
                        span_from: from,
                        span_source_start: src_start,
                        duration_in_frames: duration_in_frames as f64,
                        source_fps: Some(fps),
                        source_duration: None,
                    };
                    let embedded_audio = EmbeddedAudio {
                        muted: false,
                        has_src: true,
                        volume: 0.0,
                        fade_in: (0.0, 0.0, 0.52),
                        fade_out: (0.0, 0.0, 0.52),
                        speed,
                        is_reversed: false,
                        pitch_semitones: 0.0,
                        pitch_cents: 0.0,
                        source_start_exact: src_start,
                        source_fps: Some(fps),
                        eq: None,
                        ducking: None,
                        channel_map: None,
                    };
                    Content::Video {
                        media_id,
                        clip,
                        speaks: true,
                        embedded_audio: Box::new(embedded_audio),
                        input_color: None,
                        look: None,
                        stabilization: None,
                        motion_blur: None,
                        shadow_pieces: Vec::new(),
                        shadow_ranges: Vec::new(),
                    }
                }
            }
        };

        // Import layer masks as canonical MaskLayers.
        for (m_idx, ae_mask) in ae_layer.masks.iter().enumerate() {
            if ae_mask.mode.eq_ignore_ascii_case("none") {
                continue;
            }
            let mask_id = format!("{layer_id}-mask-{}", m_idx + 1);
            let vertices = ae_mask
                .path
                .as_ref()
                .map(|p| ae_path_to_normalized_vertices(p, src_w, src_h))
                .unwrap_or_default();
            let shape = if vertices.len() >= 3 {
                MaskShapeKind::Path(vertices)
            } else {
                if ae_mask.path.is_some() {
                    report.warnings.push(InterchangeWarning::warning(
                        "mask_path_fallback",
                        Some(track_id.clone()),
                        Some(mask_id.clone()),
                        format!(
                            "AE mask `{mask_id}` has fewer than 3 valid vertices; falling back to rectangle mask"
                        ),
                    ));
                }
                MaskShapeKind::Rectangle
            };
            let opacity = ae_mask
                .opacity
                .as_ref()
                .and_then(|p| value_as_f64(p.value.as_ref()))
                .filter(|v| v.is_finite())
                .map(|v| (v / 100.0).clamp(0.0, 1.0))
                .unwrap_or(1.0);
            let feather = ae_mask
                .feather
                .as_ref()
                .and_then(|p| value_as_first_f64(p.value.as_ref()))
                .filter(|v| v.is_finite())
                .map(|v| v.max(0.0))
                .unwrap_or(0.0);
            let expansion = ae_mask
                .expansion
                .as_ref()
                .and_then(|p| value_as_f64(p.value.as_ref()))
                .filter(|v| v.is_finite())
                .unwrap_or(0.0);

            let mut mask_kf = ItemKeyframes::default();
            if let Some(op) = &ae_mask.opacity
                && let Some(lane) = convert_property_keyframes(
                    PropertyId::MaskOpacity,
                    op,
                    from,
                    fps,
                    Some(0.01),
                    None,
                )
            {
                report.keyframes_imported += lane.keyframes.len();
                mask_kf.lanes.push(lane);
            }
            if let Some(ft) = &ae_mask.feather
                && let Some(lane) =
                    convert_property_keyframes(PropertyId::MaskFeather, ft, from, fps, None, None)
            {
                report.keyframes_imported += lane.keyframes.len();
                mask_kf.lanes.push(lane);
            }
            if let Some(ex) = &ae_mask.expansion
                && let Some(lane) =
                    convert_property_keyframes(PropertyId::MaskExpansion, ex, from, fps, None, None)
            {
                report.keyframes_imported += lane.keyframes.len();
                mask_kf.lanes.push(lane);
            }
            if !is_item_kf_empty(&mask_kf) {
                keyframes.insert(mask_id.clone(), mask_kf);
            }

            masks.push(MaskLayer {
                id: mask_id,
                track_id: track_id.clone(),
                from,
                duration_in_frames,
                shape,
                transform: Some(transform_2d),
                clip: false,
                boolean_mode: parse_mask_mode(&ae_mask.mode),
                expansion,
                invert: ae_mask.inverted,
                opacity,
                feather,
                corner_radius: 0.0,
                aspect_locked: false,
                parent: Some(Binding {
                    parent: Some(layer_id.clone()),
                    parent_reference: None,
                    child_local: zero_ref(src_w, src_h),
                    child_world: zero_ref(src_w, src_h),
                }),
                motion_layers: Vec::new(),
                motion_modifiers: Vec::new(),
                live: None,
                live_path_vertices: None,
            });
            report.masks_imported += 1;
        }

        let mut meta = BTreeMap::new();
        if !ae_layer.name.is_empty() {
            meta.insert("name".into(), MetadataValue::String(ae_layer.name.clone()));
        }

        layers.push(Layer {
            id: layer_id.clone(),
            track_id,
            from,
            duration_in_frames,
            content,
            source_size: Some((src_w, src_h)),
            transform: Some(transform_2d),
            transform_3d,
            collapse_transformations: ae_layer.collapse_transformations,
            crop: None,
            blend_mode: parse_blend_mode(&ae_layer.blending_mode),
            effects: Vec::new(),
            layer_styles: Vec::new(),
            is_guide: ae_layer.guide_layer,
            auto_orient: parse_auto_orient(&ae_layer.auto_orient),
            time_remap: None,
            parent: binding,
            motion_layers: Vec::new(),
            motion_modifiers: Vec::new(),
            pin: None,
            live: None,
            live_effects: None,
            fade_in_seconds: 0.0,
            fade_out_seconds: 0.0,
            metadata: if meta.is_empty() {
                None
            } else {
                Some(MetadataValue::Object(meta))
            },
            track_matte,
            control_overrides: BTreeMap::new(),
            linked_group_id: None,
            origin_id: None,
        });
        report.layers_imported += 1;

        if !is_item_kf_empty(&item_kf) {
            keyframes.insert(layer_id, item_kf);
        }
    }

    if tracks.is_empty() {
        tracks.push(Track {
            id: format!("ae-track-{}-1", comp.id),
            order: 0.0,
            visible: true,
            solo: false,
            muted: false,
            volume: 0.0,
            locked: false,
            sync_locked: true,
            routing: Routing::default(),
            audio_eq: None,
        });
    }

    let mut last_end = comp_dur_frames;
    for l in &layers {
        last_end = last_end.max(l.from.saturating_add(l.duration_in_frames));
    }
    for a in &audio {
        last_end = last_end.max(a.from.saturating_add(a.duration_in_frames));
    }
    for c in &cameras {
        last_end = last_end.max(c.from.saturating_add(c.duration_in_frames));
    }
    for lt in &lights {
        last_end = last_end.max(lt.from.saturating_add(lt.duration_in_frames));
    }

    let markers: Vec<TimelineMarker> = comp
        .markers
        .iter()
        .enumerate()
        .map(|(i, m)| TimelineMarker {
            id: format!("ae-marker-{}", i + 1),
            frame: sec_to_frame(m.time, fps).max(0),
            duration: sec_to_frame(m.duration, fps).max(0),
            label: m.comment.clone(),
            color: "#3b82f6".into(),
            comment: m.comment.clone(),
        })
        .collect();

    let timeline = Timeline {
        tracks,
        layers,
        masks,
        controllers: Vec::new(),
        keyframes,
        transitions: Vec::new(),
        windows: Vec::new(),
        adjustments,
        audio,
        last_end,
        audio_buses: Vec::new(),
        cameras,
        lights,
        extrusions: BTreeMap::new(),
    };

    (timeline, markers)
}

#[allow(clippy::too_many_arguments)]
fn convert_transform(
    ae_layer: &AeLayer,
    comp_w: f64,
    comp_h: f64,
    src_w: f64,
    src_h: f64,
    from: i64,
    fps: f64,
    layer_id: &str,
    track_id: &str,
    item_kf: &mut ItemKeyframes,
    report: &mut AeImportReport,
) -> (TransformProperties, Transform3D) {
    let pos = ae_layer
        .transform
        .position
        .as_ref()
        .and_then(|p| value_as_vec3(p.value.as_ref()))
        .unwrap_or([comp_w * 0.5, comp_h * 0.5, 0.0]);
    let anchor = ae_layer
        .transform
        .anchor_point
        .as_ref()
        .and_then(|p| value_as_vec3(p.value.as_ref()))
        .unwrap_or([src_w * 0.5, src_h * 0.5, 0.0]);
    let scale = ae_layer
        .transform
        .scale
        .as_ref()
        .and_then(|p| value_as_vec3(p.value.as_ref()))
        .unwrap_or([100.0, 100.0, 100.0]);
    let rot_z = ae_layer
        .transform
        .z_rotation
        .as_ref()
        .or(ae_layer.transform.rotation.as_ref())
        .and_then(|p| value_as_f64(p.value.as_ref()))
        .unwrap_or(0.0);
    let rot_x = ae_layer
        .transform
        .x_rotation
        .as_ref()
        .and_then(|p| value_as_f64(p.value.as_ref()))
        .unwrap_or(0.0);
    let rot_y = ae_layer
        .transform
        .y_rotation
        .as_ref()
        .and_then(|p| value_as_f64(p.value.as_ref()))
        .unwrap_or(0.0);
    let orient = ae_layer
        .transform
        .orientation
        .as_ref()
        .and_then(|p| value_as_vec3(p.value.as_ref()))
        .unwrap_or([0.0, 0.0, 0.0]);
    let opacity = ae_layer
        .transform
        .opacity
        .as_ref()
        .and_then(|p| value_as_f64(p.value.as_ref()))
        .map(|v| (v / 100.0).clamp(0.0, 1.0))
        .unwrap_or(1.0);

    // AE position is top-left `[0..comp_w, 0..comp_h]`; video-editor is comp-centered.
    let centered_x = pos[0] - comp_w * 0.5;
    let centered_y = pos[1] - comp_h * 0.5;
    let scaled_w = (src_w * (scale[0] / 100.0).abs()).max(1.0);
    let scaled_h = (src_h * (scale[1] / 100.0).abs()).max(1.0);

    let transform_2d = TransformProperties {
        x: Some(centered_x),
        y: Some(centered_y),
        width: Some(scaled_w),
        height: Some(scaled_h),
        anchor_x: Some(anchor[0]),
        anchor_y: Some(anchor[1]),
        rotation: Some(rot_z),
        flip_horizontal: scale[0] < 0.0,
        flip_vertical: scale[1] < 0.0,
        opacity: Some(opacity),
        corner_radius: None,
        aspect_ratio_locked: None,
    };

    // `Transform3D.anchor` is center-relative (`[0, 0, 0]` = layer center), whereas AE anchorPoint
    // is layer top-left (`[src_w * 0.5, src_h * 0.5, 0]` = layer center).
    let anchor_3d = [anchor[0] - src_w * 0.5, anchor[1] - src_h * 0.5, anchor[2]];
    let transform_3d = if ae_layer.three_d_layer {
        Transform3D {
            position: [centered_x, centered_y, pos[2]],
            scale,
            anchor: anchor_3d,
            rotation: [rot_x, rot_y, rot_z],
            orientation: orient,
            is_3d: true,
        }
    } else {
        Transform3D::default()
    };

    // Position keyframes -> X, Y (and Z for 3D layers)
    if let Some(prop) = &ae_layer.transform.position {
        if let Some(lane_x) = convert_vector_component_keyframes(
            PropertyId::X,
            prop,
            0,
            from,
            fps,
            -comp_w * 0.5,
            1.0,
        ) {
            report.keyframes_imported += lane_x.keyframes.len();
            item_kf.lanes.push(lane_x);
        }
        if let Some(lane_y) = convert_vector_component_keyframes(
            PropertyId::Y,
            prop,
            1,
            from,
            fps,
            -comp_h * 0.5,
            1.0,
        ) {
            report.keyframes_imported += lane_y.keyframes.len();
            item_kf.lanes.push(lane_y);
        }
        if ae_layer.three_d_layer
            && let Some(lane_z) =
                convert_vector_component_keyframes(PropertyId::Z, prop, 2, from, fps, 0.0, 1.0)
        {
            report.keyframes_imported += lane_z.keyframes.len();
            item_kf.lanes.push(lane_z);
        }
        import_property_expression(
            PropertyId::Position,
            prop,
            layer_id,
            track_id,
            item_kf,
            report,
        );
    }

    // Scale keyframes -> ScaleX, ScaleY (and ScaleZ for 3D layers)
    if let Some(prop) = &ae_layer.transform.scale {
        if let Some(lx) =
            convert_vector_component_keyframes(PropertyId::ScaleX, prop, 0, from, fps, 0.0, 1.0)
        {
            report.keyframes_imported += lx.keyframes.len();
            item_kf.lanes.push(lx);
        }
        if let Some(ly) =
            convert_vector_component_keyframes(PropertyId::ScaleY, prop, 1, from, fps, 0.0, 1.0)
        {
            report.keyframes_imported += ly.keyframes.len();
            item_kf.lanes.push(ly);
        }
        if ae_layer.three_d_layer
            && let Some(lz) =
                convert_vector_component_keyframes(PropertyId::ScaleZ, prop, 2, from, fps, 0.0, 1.0)
        {
            report.keyframes_imported += lz.keyframes.len();
            item_kf.lanes.push(lz);
        }
        import_property_expression(PropertyId::Scale, prop, layer_id, track_id, item_kf, report);
    }

    // Rotation & Orientation keyframes & expressions
    if let Some(prop) = ae_layer
        .transform
        .z_rotation
        .as_ref()
        .or(ae_layer.transform.rotation.as_ref())
    {
        let pid = if ae_layer.three_d_layer {
            PropertyId::RotationZ
        } else {
            PropertyId::Rotation
        };
        if let Some(lane) = convert_property_keyframes(pid.clone(), prop, from, fps, None, None) {
            report.keyframes_imported += lane.keyframes.len();
            item_kf.lanes.push(lane);
        }
        import_property_expression(pid, prop, layer_id, track_id, item_kf, report);
    }
    if ae_layer.three_d_layer {
        if let Some(prop) = &ae_layer.transform.x_rotation {
            if let Some(lane) =
                convert_property_keyframes(PropertyId::RotationX, prop, from, fps, None, None)
            {
                report.keyframes_imported += lane.keyframes.len();
                item_kf.lanes.push(lane);
            }
            import_property_expression(
                PropertyId::RotationX,
                prop,
                layer_id,
                track_id,
                item_kf,
                report,
            );
        }
        if let Some(prop) = &ae_layer.transform.y_rotation {
            if let Some(lane) =
                convert_property_keyframes(PropertyId::RotationY, prop, from, fps, None, None)
            {
                report.keyframes_imported += lane.keyframes.len();
                item_kf.lanes.push(lane);
            }
            import_property_expression(
                PropertyId::RotationY,
                prop,
                layer_id,
                track_id,
                item_kf,
                report,
            );
        }
    }

    // Opacity keyframes & expressions (AE 0..100 -> canonical 0..1)
    if let Some(prop) = &ae_layer.transform.opacity {
        if let Some(lane) =
            convert_property_keyframes(PropertyId::Opacity, prop, from, fps, Some(0.01), None)
        {
            report.keyframes_imported += lane.keyframes.len();
            item_kf.lanes.push(lane);
        }
        import_property_expression(
            PropertyId::Opacity,
            prop,
            layer_id,
            track_id,
            item_kf,
            report,
        );
    }

    (transform_2d, transform_3d)
}

#[allow(clippy::too_many_arguments)]
fn convert_camera_layer(
    ae_layer: &AeLayer,
    layer_id: &str,
    track_id: &str,
    from: i64,
    duration_in_frames: i64,
    comp_w: f64,
    comp_h: f64,
    fps: f64,
    parent_id: Option<String>,
    item_kf: &mut ItemKeyframes,
    report: &mut AeImportReport,
) -> Camera3D {
    let mut cam = Camera3D::with_defaults(layer_id, track_id, from, duration_in_frames, comp_w);
    if !ae_layer.name.trim().is_empty() {
        cam.name = ae_layer.name.clone();
    }
    cam.enabled = ae_layer.enabled;
    cam.parent_id = parent_id;

    if let Some(pos) = ae_layer
        .transform
        .position
        .as_ref()
        .and_then(|p| value_as_vec3(p.value.as_ref()))
    {
        cam.position = [pos[0] - comp_w * 0.5, pos[1] - comp_h * 0.5, pos[2]];
    }
    if let Some(orient) = ae_layer
        .transform
        .orientation
        .as_ref()
        .and_then(|p| value_as_vec3(p.value.as_ref()))
    {
        cam.orientation = orient;
    }
    cam.rotation = [
        ae_layer
            .transform
            .x_rotation
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
            .unwrap_or(0.0),
        ae_layer
            .transform
            .y_rotation
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
            .unwrap_or(0.0),
        ae_layer
            .transform
            .z_rotation
            .as_ref()
            .or(ae_layer.transform.rotation.as_ref())
            .and_then(|p| value_as_f64(p.value.as_ref()))
            .unwrap_or(0.0),
    ];

    if let Some(c) = &ae_layer.camera {
        cam.mode = CameraNodeMode::from_str_id(&c.mode).unwrap_or(CameraNodeMode::TwoNode);
        if let Some(film) = c.film_size_mm.filter(|v| v.is_finite() && *v > 0.0) {
            cam.film_size_mm = film;
        }
        if let Some(poi) = c
            .point_of_interest
            .as_ref()
            .and_then(|p| value_as_vec3(p.value.as_ref()))
        {
            cam.point_of_interest = [poi[0] - comp_w * 0.5, poi[1] - comp_h * 0.5, poi[2]];
        }
        if let Some(zoom) = c
            .zoom
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
            .filter(|v| v.is_finite() && *v > 0.0)
        {
            cam.zoom_px = Some(zoom);
            cam.focal_length_mm = (zoom * cam.film_size_mm) / comp_w.max(1.0);
        } else if let Some(fl) = c.focal_length.filter(|v| v.is_finite() && *v > 0.0) {
            cam.focal_length_mm = fl;
        }
        let dof_enabled = c
            .depth_of_field
            .as_ref()
            .and_then(|p| value_as_bool(p.value.as_ref()))
            .unwrap_or(false);
        let focus_distance = c
            .focus_distance
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(cam.dof.focus_distance);
        let aperture = c
            .aperture
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(cam.dof.aperture);
        let blur_level = c
            .blur_level
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
            .map(|v| (v / 100.0).max(0.0))
            .unwrap_or(1.0);
        cam.dof = CameraDepthOfField {
            enabled: dof_enabled,
            focus_distance,
            aperture,
            blur_level,
            f_stop: cam.dof.f_stop,
        };

        if let Some(zoom_prop) = &c.zoom {
            if let Some(lane) =
                convert_property_keyframes(PropertyId::CameraZoom, zoom_prop, from, fps, None, None)
            {
                report.keyframes_imported += lane.keyframes.len();
                item_kf.lanes.push(lane);
            }
            import_property_expression(
                PropertyId::CameraZoom,
                zoom_prop,
                layer_id,
                track_id,
                item_kf,
                report,
            );
        }
        if let Some(fd_prop) = &c.focus_distance
            && let Some(lane) = convert_property_keyframes(
                PropertyId::CameraFocusDistance,
                fd_prop,
                from,
                fps,
                None,
                None,
            )
        {
            report.keyframes_imported += lane.keyframes.len();
            item_kf.lanes.push(lane);
        }
        if let Some(ap_prop) = &c.aperture
            && let Some(lane) = convert_property_keyframes(
                PropertyId::CameraAperture,
                ap_prop,
                from,
                fps,
                None,
                None,
            )
        {
            report.keyframes_imported += lane.keyframes.len();
            item_kf.lanes.push(lane);
        }
    }

    if let Some(pos_prop) = &ae_layer.transform.position {
        for (axis, pid, offset) in [
            (0usize, PropertyId::X, -comp_w * 0.5),
            (1usize, PropertyId::Y, -comp_h * 0.5),
            (2usize, PropertyId::Z, 0.0),
        ] {
            if let Some(lane) =
                convert_vector_component_keyframes(pid, pos_prop, axis, from, fps, offset, 1.0)
            {
                report.keyframes_imported += lane.keyframes.len();
                item_kf.lanes.push(lane);
            }
        }
    }

    cam
}

#[allow(clippy::too_many_arguments)]
fn convert_light_layer(
    ae_layer: &AeLayer,
    layer_id: &str,
    track_id: &str,
    from: i64,
    duration_in_frames: i64,
    comp_w: f64,
    comp_h: f64,
    fps: f64,
    parent_id: Option<String>,
    item_kf: &mut ItemKeyframes,
    report: &mut AeImportReport,
) -> Light3D {
    let kind = ae_layer
        .light
        .as_ref()
        .and_then(|l| Light3DKind::from_str_id(&l.light_type))
        .unwrap_or(Light3DKind::Spot);
    let mut light = Light3D::with_defaults(layer_id, track_id, from, duration_in_frames, kind);
    if !ae_layer.name.trim().is_empty() {
        light.name = ae_layer.name.clone();
    }
    light.enabled = ae_layer.enabled;
    light.parent_id = parent_id;

    if let Some(pos) = ae_layer
        .transform
        .position
        .as_ref()
        .and_then(|p| value_as_vec3(p.value.as_ref()))
    {
        light.position = [pos[0] - comp_w * 0.5, pos[1] - comp_h * 0.5, pos[2]];
    }

    if let Some(l) = &ae_layer.light {
        if let Some(poi) = l
            .point_of_interest
            .as_ref()
            .and_then(|p| value_as_vec3(p.value.as_ref()))
        {
            light.target = [poi[0] - comp_w * 0.5, poi[1] - comp_h * 0.5, poi[2]];
            let dx = light.target[0] - light.position[0];
            let dy = light.target[1] - light.position[1];
            let dz = light.target[2] - light.position[2];
            let len = (dx * dx + dy * dy + dz * dz).sqrt();
            if len > 1e-6 {
                light.direction = [dx / len, dy / len, dz / len];
            }
        }
        if let Some(col) = l
            .color
            .as_ref()
            .and_then(|p| value_as_vec3(p.value.as_ref()))
        {
            light.color = [
                col[0].clamp(0.0, 1.0),
                col[1].clamp(0.0, 1.0),
                col[2].clamp(0.0, 1.0),
            ];
        }
        if let Some(intensity_pct) = l
            .intensity
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
        {
            light.intensity = (intensity_pct / 100.0).max(0.0);
        }
        if let Some(ca) = l
            .cone_angle
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
        {
            light.cone_angle_deg = ca.clamp(1.0, 179.0);
        }
        if let Some(cf) = l
            .cone_feather
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
        {
            light.cone_feather = (cf / 100.0).clamp(0.0, 1.0);
        }
        if let Some(rad) = l
            .radius
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
        {
            light.radius = rad.max(0.0);
        }
        if let Some(fd) = l
            .falloff_distance
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
        {
            light.falloff_distance = fd.max(1.0);
        }
        if let Some(fo_val) = l.falloff.as_ref().and_then(|p| p.value.as_ref()) {
            light.falloff = match fo_val.as_i64() {
                Some(1) => LightFalloff::None,
                Some(2) => LightFalloff::Smooth,
                Some(3) => LightFalloff::InverseSquareClamped,
                _ => fo_val
                    .as_str()
                    .and_then(LightFalloff::from_str_id)
                    .unwrap_or(LightFalloff::Smooth),
            };
        }
        if let Some(cs) = l
            .casts_shadows
            .as_ref()
            .and_then(|p| value_as_bool(p.value.as_ref()))
        {
            light.casts_shadows = cs && kind.supports_shadows();
        }
        if let Some(sd) = l
            .shadow_darkness
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
        {
            light.shadow_darkness = (sd / 100.0).clamp(0.0, 1.0);
        }
        if let Some(sdiff) = l
            .shadow_diffusion
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
        {
            light.shadow_diffusion = sdiff.max(0.0);
        }

        if let Some(int_prop) = &l.intensity {
            if let Some(lane) = convert_property_keyframes(
                PropertyId::LightIntensity,
                int_prop,
                from,
                fps,
                Some(0.01),
                None,
            ) {
                report.keyframes_imported += lane.keyframes.len();
                item_kf.lanes.push(lane);
            }
            import_property_expression(
                PropertyId::LightIntensity,
                int_prop,
                layer_id,
                track_id,
                item_kf,
                report,
            );
        }
        if let Some(ca_prop) = &l.cone_angle
            && let Some(lane) = convert_property_keyframes(
                PropertyId::LightConeAngle,
                ca_prop,
                from,
                fps,
                None,
                None,
            )
        {
            report.keyframes_imported += lane.keyframes.len();
            item_kf.lanes.push(lane);
        }
    }

    light
}

fn convert_text_content(
    data: Option<&AeTextData>,
    from: i64,
    fps: f64,
    layer_id: &str,
    track_id: &str,
    item_kf: &mut ItemKeyframes,
    report: &mut AeImportReport,
) -> TextStyle {
    let Some(td) = data else {
        return default_text_style("");
    };
    let st = &td.source_text;
    let font_size = if st.font_size.is_finite() && st.font_size > 1.0 {
        st.font_size
    } else {
        64.0
    };
    let line_height = st
        .leading
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|l| (l / font_size).clamp(0.6, 4.0))
        .unwrap_or(1.2);
    let align = match st.justification.to_ascii_lowercase().as_str() {
        "left" => HAlign::Left,
        "right" => HAlign::Right,
        _ => HAlign::Center,
    };
    let color = rgb_from_unit_vec(st.fill_color.as_deref()).unwrap_or([255, 255, 255]);
    let stroke = st
        .stroke_color
        .as_deref()
        .and_then(|c| rgb_from_unit_vec(Some(c)))
        .filter(|_| st.stroke_width > 0.0)
        .map(|rgb| (st.stroke_width, rgb));

    if let Some(expr) = st.expression.as_deref().filter(|s| !s.trim().is_empty()) {
        let prop = AeProperty {
            value: None,
            expression: Some(expr.to_owned()),
            expression_enabled: st.expression_enabled,
            keyframes: Vec::new(),
        };
        import_property_expression(
            PropertyId::SourceText,
            &prop,
            layer_id,
            track_id,
            item_kf,
            report,
        );
    }

    let mut animators = Vec::new();
    for (a_idx, ae_anim) in td.animators.iter().enumerate() {
        let anim_id = format!("anim-{}", a_idx + 1);
        let mut props = AnimatorProperties::default();
        if let Some(p) = &ae_anim.properties.position
            && let Some(v) = value_as_vec2(p.value.as_ref())
        {
            props.position = Some(v);
        }
        if let Some(p) = &ae_anim.properties.scale
            && let Some(v) = value_as_vec2(p.value.as_ref())
        {
            props.scale = Some(v);
        }
        if let Some(p) = &ae_anim.properties.rotation
            && let Some(v) = value_as_f64(p.value.as_ref())
        {
            props.rotation = Some(v);
        }
        if let Some(p) = &ae_anim.properties.tracking
            && let Some(v) = value_as_f64(p.value.as_ref())
        {
            props.tracking = Some(v);
        }
        if let Some(p) = &ae_anim.properties.opacity
            && let Some(v) = value_as_f64(p.value.as_ref())
        {
            props.opacity = Some(v.clamp(0.0, 100.0));
        }
        if let Some(p) = &ae_anim.properties.fill_color
            && let Some(rgb) = value_as_rgb_u8(p.value.as_ref())
        {
            props.fill_color = Some(rgb);
        }

        let mut selectors = Vec::new();
        for (s_idx, ae_sel) in ae_anim.selectors.iter().enumerate() {
            let sel_id = format!("range-{}", s_idx + 1);
            let mut rs = RangeSelector {
                id: sel_id.clone(),
                mode: SelectorMode::Add,
                based_on: SelectorBasis::parse(&ae_sel.based_on)
                    .unwrap_or(SelectorBasis::Characters),
                units: RangeUnits::parse(&ae_sel.units).unwrap_or(RangeUnits::Percent),
                shape: RangeShape::parse(&ae_sel.shape).unwrap_or(RangeShape::Square),
                ..RangeSelector::default()
            };
            if let Some(v) = ae_sel
                .start
                .as_ref()
                .and_then(|p| value_as_f64(p.value.as_ref()))
            {
                rs.start = v;
            }
            if let Some(v) = ae_sel
                .end
                .as_ref()
                .and_then(|p| value_as_f64(p.value.as_ref()))
            {
                rs.end = v;
            }
            if let Some(v) = ae_sel
                .offset
                .as_ref()
                .and_then(|p| value_as_f64(p.value.as_ref()))
            {
                rs.offset = v;
            }
            if let Some(v) = ae_sel.smoothness.filter(|v| v.is_finite()) {
                rs.smoothness = v.clamp(0.0, 100.0);
            }
            if let Some(v) = ae_sel.ease_high.filter(|v| v.is_finite()) {
                rs.ease_high = v.clamp(-100.0, 100.0);
            }
            if let Some(v) = ae_sel.ease_low.filter(|v| v.is_finite()) {
                rs.ease_low = v.clamp(-100.0, 100.0);
            }
            for (param_name, prop_opt) in [
                ("start", &ae_sel.start),
                ("end", &ae_sel.end),
                ("offset", &ae_sel.offset),
            ] {
                if let Some(prop) = prop_opt
                    && let Some(lane) = convert_property_keyframes(
                        PropertyId::TextSelector {
                            animator_id: anim_id.clone(),
                            selector_id: sel_id.clone(),
                            param: param_name.to_owned(),
                        },
                        prop,
                        from,
                        fps,
                        None,
                        None,
                    )
                {
                    report.keyframes_imported += lane.keyframes.len();
                    item_kf.lanes.push(lane);
                }
            }
            selectors.push(TextSelector::Range(rs));
        }

        animators.push(TextAnimator {
            id: anim_id,
            name: if ae_anim.name.trim().is_empty() {
                format!("Animator {}", a_idx + 1)
            } else {
                ae_anim.name.clone()
            },
            enabled: ae_anim.enabled,
            properties: props,
            selectors,
        });
    }

    TextStyle {
        text: st.text.clone(),
        font_size,
        font_family: if st.font.trim().is_empty() {
            "Inter".into()
        } else {
            st.font.clone()
        },
        font_weight: 400,
        color,
        letter_spacing: if st.tracking.is_finite() {
            st.tracking * font_size / 1000.0
        } else {
            0.0
        },
        line_height,
        align,
        vertical: VAlign::Middle,
        padding: 0.0,
        background: None,
        background_radius: 0.0,
        underline: false,
        stroke,
        shadow: None,
        spans: Vec::new(),
        inline: false,
        preset: false,
        preset_id: None,
        motion: None,
        animators,
        path: None,
        text_role: None,
        caption_source: None,
    }
}

fn default_text_style(text: &str) -> TextStyle {
    TextStyle {
        text: text.to_owned(),
        font_size: 64.0,
        font_family: "Inter".into(),
        font_weight: 400,
        color: [255, 255, 255],
        letter_spacing: 0.0,
        line_height: 1.2,
        align: HAlign::Center,
        vertical: VAlign::Middle,
        padding: 0.0,
        background: None,
        background_radius: 0.0,
        underline: false,
        stroke: None,
        shadow: None,
        spans: Vec::new(),
        inline: false,
        preset: false,
        preset_id: None,
        motion: None,
        animators: Vec::new(),
        path: None,
        text_role: None,
        caption_source: None,
    }
}

fn convert_shape_content(data: Option<&AeShapeData>, comp_w: f64, comp_h: f64) -> ShapeStyle {
    let Some(sh) = data else {
        return ShapeStyle {
            shape: MaskShapeKind::Rectangle,
            corner_radius: 0.0,
            aspect_locked: false,
            path_closed: true,
            fill_enabled: true,
            fill_color: Some([255, 255, 255]),
            fill_gradient: None,
            stroke_enabled: false,
            stroke_color: None,
            stroke_width: 0.0,
            stroke_cap: StrokeCap::Butt,
            stroke_join: StrokeJoin::Miter,
            stroke_miter_limit: 4.0,
            trim_start: 0.0,
            trim_end: 100.0,
            trim_offset: 0.0,
            taper_start_width: 100.0,
            taper_end_width: 100.0,
            taper_start_length: 0.0,
            taper_end_length: 0.0,
            live_path_vertices: None,
        };
    };

    let (w, h) = match sh.size.as_deref() {
        Some([sw, sh_h, ..]) if sw.is_finite() && *sw > 0.0 && sh_h.is_finite() && *sh_h > 0.0 => {
            (*sw, *sh_h)
        }
        _ => (comp_w, comp_h),
    };

    let (shape, path_closed) = match sh.shape_kind.to_ascii_lowercase().as_str() {
        "ellipse" => (MaskShapeKind::Ellipse, true),
        "path" => {
            if let Some(p) = &sh.path {
                let verts = ae_path_to_normalized_vertices(p, w, h);
                if verts.len() >= 2 {
                    (MaskShapeKind::Path(verts), p.closed)
                } else {
                    (MaskShapeKind::Rectangle, true)
                }
            } else {
                (MaskShapeKind::Rectangle, true)
            }
        }
        _ => (MaskShapeKind::Rectangle, true),
    };

    let fill_color = rgb_from_unit_vec(sh.fill_color.as_deref());
    let stroke_color = rgb_from_unit_vec(sh.stroke_color.as_deref());
    let stroke_enabled = stroke_color.is_some() && sh.stroke_width > 0.0;

    ShapeStyle {
        shape,
        corner_radius: sh.corner_radius.max(0.0),
        aspect_locked: false,
        path_closed,
        fill_enabled: fill_color.is_some() || !stroke_enabled,
        fill_color: fill_color.or(Some([255, 255, 255])),
        fill_gradient: None,
        stroke_enabled,
        stroke_color,
        stroke_width: sh.stroke_width.max(0.0),
        stroke_cap: StrokeCap::Round,
        stroke_join: StrokeJoin::Round,
        stroke_miter_limit: 4.0,
        trim_start: 0.0,
        trim_end: 100.0,
        trim_offset: 0.0,
        taper_start_width: 100.0,
        taper_end_width: 100.0,
        taper_start_length: 0.0,
        taper_end_length: 0.0,
        live_path_vertices: None,
    }
}

// ---------------------------------------------------------------------------
// Keyframe, Expression & Utility Helpers
// ---------------------------------------------------------------------------

fn convert_property_keyframes(
    property: PropertyId,
    prop: &AeProperty,
    layer_from_frame: i64,
    fps: f64,
    scale_factor: Option<f64>,
    offset: Option<f64>,
) -> Option<KeyframeLane> {
    if prop.keyframes.is_empty() {
        return None;
    }
    let scale = scale_factor.unwrap_or(1.0);
    let add = offset.unwrap_or(0.0);
    let mut valid: Vec<(f64, f64, &AeKeyframe)> = prop
        .keyframes
        .iter()
        .take(MAX_KEYFRAMES_PER_PROP)
        .filter_map(|kf| {
            let frame = (kf.time * fps) - (layer_from_frame as f64);
            if !frame.is_finite() {
                return None;
            }
            let raw_val = value_as_first_f64(Some(&kf.value))?;
            Some((frame, raw_val * scale + add, kf))
        })
        .collect();
    if valid.is_empty() {
        return None;
    }
    valid.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut keys = Vec::with_capacity(valid.len());
    for (idx, (frame, val, kf)) in valid.iter().enumerate() {
        let next_kf = valid.get(idx + 1).map(|entry| entry.2);
        let (easing, config, ease_in, ease_out) = convert_keyframe_easing(kf, next_kf);
        keys.push(UnifiedKeyframe {
            id: None,
            frame: *frame,
            value: PropertyValue::Scalar(*val),
            easing,
            config,
            ease_in,
            ease_out,
            spatial: None,
            source: None,
        });
    }
    Some(KeyframeLane {
        property,
        keyframes: keys,
    })
}

fn convert_vector_component_keyframes(
    property: PropertyId,
    prop: &AeProperty,
    component: usize,
    layer_from_frame: i64,
    fps: f64,
    offset: f64,
    scale: f64,
) -> Option<KeyframeLane> {
    if prop.keyframes.is_empty() {
        return None;
    }
    let mut valid: Vec<(f64, f64, &AeKeyframe)> = prop
        .keyframes
        .iter()
        .take(MAX_KEYFRAMES_PER_PROP)
        .filter_map(|kf| {
            let frame = (kf.time * fps) - (layer_from_frame as f64);
            if !frame.is_finite() {
                return None;
            }
            let val = match &kf.value {
                Value::Array(arr) => arr.get(component).and_then(Value::as_f64),
                Value::Number(n) if component == 0 => n.as_f64(),
                _ => None,
            }
            .filter(|x| x.is_finite())?;
            Some((frame, val * scale + offset, kf))
        })
        .collect();
    if valid.is_empty() {
        return None;
    }
    valid.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut keys = Vec::with_capacity(valid.len());
    for (idx, (frame, val, kf)) in valid.iter().enumerate() {
        let next_kf = valid.get(idx + 1).map(|entry| entry.2);
        let (easing, config, ease_in, ease_out) = convert_keyframe_easing(kf, next_kf);
        keys.push(UnifiedKeyframe {
            id: None,
            frame: *frame,
            value: PropertyValue::Scalar(*val),
            easing,
            config,
            ease_in,
            ease_out,
            spatial: None,
            source: None,
        });
    }
    Some(KeyframeLane {
        property,
        keyframes: keys,
    })
}

fn convert_keyframe_easing(
    kf: &AeKeyframe,
    next_kf: Option<&AeKeyframe>,
) -> (
    Easing,
    Option<EasingConfig>,
    Option<TemporalHandle>,
    Option<TemporalHandle>,
) {
    let ease_in = kf.in_ease.first().map(|e| TemporalHandle {
        speed: e.speed.is_finite().then_some(e.speed),
        influence: e
            .influence
            .is_finite()
            .then_some(e.influence.clamp(0.1, 100.0)),
    });
    let ease_out = kf.out_ease.first().map(|e| TemporalHandle {
        speed: e.speed.is_finite().then_some(e.speed),
        influence: e
            .influence
            .is_finite()
            .then_some(e.influence.clamp(0.1, 100.0)),
    });

    if kf.out_type.eq_ignore_ascii_case("hold") {
        return (Easing::Hold, None, ease_in, ease_out);
    }
    let segment_is_bezier = match next_kf {
        Some(next) => {
            kf.out_type.eq_ignore_ascii_case("bezier")
                || next.in_type.eq_ignore_ascii_case("bezier")
        }
        None => {
            kf.out_type.eq_ignore_ascii_case("bezier") || kf.in_type.eq_ignore_ascii_case("bezier")
        }
    };
    if segment_is_bezier {
        let out_inf = kf
            .out_ease
            .first()
            .filter(|e| e.influence.is_finite())
            .map(|e| (e.influence / 100.0).clamp(0.01, 0.99))
            .unwrap_or(0.33);
        let in_source = next_kf.unwrap_or(kf);
        let in_inf = in_source
            .in_ease
            .first()
            .filter(|e| e.influence.is_finite())
            .map(|e| (e.influence / 100.0).clamp(0.01, 0.99))
            .unwrap_or(0.33);
        let bezier = Bezier {
            x1: out_inf,
            y1: 0.0,
            x2: (1.0 - in_inf).clamp(0.01, 0.99),
            y2: 1.0,
        };
        return (
            Easing::CubicBezier,
            Some(EasingConfig {
                kind: Easing::CubicBezier,
                bezier: Some(bezier),
                spring: None,
            }),
            ease_in,
            ease_out,
        );
    }
    (Easing::Linear, None, ease_in, ease_out)
}

fn import_property_expression(
    target: PropertyId,
    prop: &AeProperty,
    layer_id: &str,
    track_id: &str,
    item_kf: &mut ItemKeyframes,
    report: &mut AeImportReport,
) {
    let Some(src) = prop
        .expression
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return;
    };
    let expr = Expression::new(target.clone(), src, prop.expression_enabled);
    if let Some(Err(diag)) = expr.program() {
        report.warnings.push(InterchangeWarning::warning(
            "unsupported_ae_expression",
            Some(track_id.to_owned()),
            Some(layer_id.to_owned()),
            format!(
                "AE expression on `{layer_id}` ({target:?}) could not be compiled ({}); kept disabled",
                diag.message
            ),
        ));
        let disabled = Expression::new(target, src, false);
        item_kf.expressions.push(disabled);
    } else {
        report.expressions_imported += 1;
        item_kf.expressions.push(expr);
    }
}

fn parse_expression_control_kind(raw: &str) -> Option<ExpressionControlKind> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "slider" => Some(ExpressionControlKind::Slider),
        "point" => Some(ExpressionControlKind::Point),
        "point3d" | "3dpoint" => Some(ExpressionControlKind::Point3D),
        "angle" => Some(ExpressionControlKind::Angle),
        "checkbox" => Some(ExpressionControlKind::Checkbox),
        "color" => Some(ExpressionControlKind::Color),
        "layer" => Some(ExpressionControlKind::Layer),
        _ => None,
    }
}

fn extract_control_value(kind: ExpressionControlKind, prop: Option<&AeProperty>) -> PropertyValue {
    let v = prop.and_then(|p| p.value.as_ref());
    match kind {
        ExpressionControlKind::Slider | ExpressionControlKind::Angle => {
            PropertyValue::Scalar(value_as_f64(v).unwrap_or(0.0))
        }
        ExpressionControlKind::Point => PropertyValue::Vec2(value_as_vec2(v).unwrap_or([0.0, 0.0])),
        ExpressionControlKind::Point3D => {
            PropertyValue::Vec3(value_as_vec3(v).unwrap_or([0.0, 0.0, 0.0]))
        }
        ExpressionControlKind::Checkbox => PropertyValue::Bool(value_as_bool(v).unwrap_or(false)),
        ExpressionControlKind::Color => {
            let c = value_as_vec4(v).unwrap_or([1.0, 1.0, 1.0, 1.0]);
            PropertyValue::ColorRgba([
                c[0].clamp(0.0, 1.0) as f32,
                c[1].clamp(0.0, 1.0) as f32,
                c[2].clamp(0.0, 1.0) as f32,
                c[3].clamp(0.0, 1.0) as f32,
            ])
        }
        ExpressionControlKind::Layer => {
            let s = v
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_default();
            PropertyValue::Enum(s)
        }
    }
}

fn ae_path_to_normalized_vertices(path: &AePath, w: f64, h: f64) -> Vec<MaskVertex> {
    let inv_w = if w.is_finite() && w > 0.0 {
        1.0 / w
    } else {
        1.0
    };
    let inv_h = if h.is_finite() && h > 0.0 {
        1.0 / h
    } else {
        1.0
    };
    let mut out = Vec::with_capacity(path.vertices.len());
    for (idx, pt) in path.vertices.iter().enumerate() {
        if pt.len() < 2 || !pt[0].is_finite() || !pt[1].is_finite() {
            continue;
        }
        let in_t = path
            .in_tangents
            .get(idx)
            .filter(|t| t.len() >= 2 && t[0].is_finite() && t[1].is_finite())
            .map(|t| [t[0] * inv_w, t[1] * inv_h])
            .unwrap_or([0.0, 0.0]);
        let out_t = path
            .out_tangents
            .get(idx)
            .filter(|t| t.len() >= 2 && t[0].is_finite() && t[1].is_finite())
            .map(|t| [t[0] * inv_w, t[1] * inv_h])
            .unwrap_or([0.0, 0.0]);
        out.push(MaskVertex {
            position: [pt[0] * inv_w, pt[1] * inv_h],
            in_handle: in_t,
            out_handle: out_t,
        });
    }
    out
}

fn register_media_path(
    raw_path: &str,
    media: &mut HashMap<String, String>,
    media_by_path: &mut BTreeMap<String, String>,
    next_media_seq: &mut usize,
) -> String {
    let normalized = file_url_to_path(raw_path);
    if normalized.is_empty() {
        let id = format!("ae-media-{}", *next_media_seq);
        *next_media_seq += 1;
        return id;
    }
    if let Some(existing) = media_by_path.get(&normalized) {
        return existing.clone();
    }
    let id = format!("ae-media-{}", *next_media_seq);
    *next_media_seq += 1;
    media.insert(id.clone(), normalized.clone());
    media_by_path.insert(normalized, id.clone());
    id
}

fn is_still_extension(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [
        ".png", ".jpg", ".jpeg", ".webp", ".tif", ".tiff", ".psd", ".exr",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

fn is_audio_extension(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [
        ".wav", ".mp3", ".aac", ".m4a", ".flac", ".ogg", ".opus", ".aif", ".aiff", ".wma", ".mka",
        ".caf",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

fn stretch_to_speed(stretch: f64) -> f64 {
    if !stretch.is_finite() || stretch.abs() < 1e-3 {
        return 1.0;
    }
    (100.0 / stretch.abs()).clamp(0.1, 16.0)
}

fn sec_to_frame(sec: f64, fps: f64) -> i64 {
    if !sec.is_finite() || !fps.is_finite() || fps <= 0.0 {
        return 0;
    }
    (sec * fps).round() as i64
}

fn rgb_from_unit_vec(v: Option<&[f64]>) -> Option<[u8; 3]> {
    let arr = v?;
    if arr.len() < 3 {
        return None;
    }
    let to_u8 = |c: f64| {
        if !c.is_finite() {
            0
        } else if c <= 1.0 {
            (c.clamp(0.0, 1.0) * 255.0).round() as u8
        } else {
            c.clamp(0.0, 255.0).round() as u8
        }
    };
    Some([to_u8(arr[0]), to_u8(arr[1]), to_u8(arr[2])])
}

fn value_as_f64(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64).filter(|x| x.is_finite())
}

fn value_as_first_f64(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64().filter(|x| x.is_finite()),
        Value::Array(arr) => arr
            .first()
            .and_then(Value::as_f64)
            .filter(|x| x.is_finite()),
        _ => None,
    }
}

fn value_as_bool(v: Option<&Value>) -> Option<bool> {
    match v? {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => n.as_f64().map(|x| x != 0.0),
        _ => None,
    }
}

fn value_as_vec2(v: Option<&Value>) -> Option<[f64; 2]> {
    let arr = v?.as_array()?;
    let x = arr.first()?.as_f64().filter(|x| x.is_finite())?;
    let y = arr.get(1)?.as_f64().filter(|x| x.is_finite())?;
    Some([x, y])
}

fn value_as_vec3(v: Option<&Value>) -> Option<[f64; 3]> {
    let arr = v?.as_array()?;
    let x = arr.first()?.as_f64().filter(|x| x.is_finite())?;
    let y = arr.get(1)?.as_f64().filter(|x| x.is_finite())?;
    let z = arr
        .get(2)
        .and_then(Value::as_f64)
        .filter(|x| x.is_finite())
        .unwrap_or(0.0);
    Some([x, y, z])
}

fn value_as_vec4(v: Option<&Value>) -> Option<[f64; 4]> {
    let arr = v?.as_array()?;
    let r = arr.first()?.as_f64().filter(|x| x.is_finite())?;
    let g = arr.get(1)?.as_f64().filter(|x| x.is_finite())?;
    let b = arr.get(2)?.as_f64().filter(|x| x.is_finite())?;
    let a = arr
        .get(3)
        .and_then(Value::as_f64)
        .filter(|x| x.is_finite())
        .unwrap_or(1.0);
    Some([r, g, b, a])
}

fn value_as_rgb_u8(v: Option<&Value>) -> Option<[u8; 3]> {
    let vec = value_as_vec3(v)?;
    rgb_from_unit_vec(Some(&vec))
}

fn parse_blend_mode(raw: &str) -> u32 {
    let lower = raw.trim().to_ascii_lowercase();
    BLEND_MODES
        .iter()
        .position(|m| *m == lower)
        .map(|i| i as u32)
        .unwrap_or(0)
}

fn parse_mask_mode(raw: &str) -> MaskBooleanMode {
    match raw.trim().to_ascii_lowercase().as_str() {
        "subtract" => MaskBooleanMode::Subtract,
        "intersect" => MaskBooleanMode::Intersect,
        "difference" => MaskBooleanMode::Difference,
        _ => MaskBooleanMode::Add,
    }
}

fn parse_track_matte(raw: &str) -> Option<TrackMatteMode> {
    TrackMatteMode::from_str_id(raw.trim())
}

fn parse_auto_orient(raw: &str) -> AutoOrientMode {
    match raw.trim() {
        "alongPath" => AutoOrientMode::AlongPath,
        "towardsCamera" => AutoOrientMode::TowardsCamera,
        "towardsPointOfInterest" => AutoOrientMode::TowardsPointOfInterest,
        _ => AutoOrientMode::Off,
    }
}

fn zero_ref(w: f64, h: f64) -> Reference {
    Reference {
        x: 0.0,
        y: 0.0,
        width: w,
        height: h,
        rotation: 0.0,
        anchor_x: w * 0.5,
        anchor_y: h * 0.5,
        flip_horizontal: false,
        flip_vertical: false,
    }
}

fn is_item_kf_empty(kf: &ItemKeyframes) -> bool {
    kf.lanes.is_empty()
        && kf.links.is_empty()
        && kf.expressions.is_empty()
        && kf.controls.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interchange::imported_project_to_json;
    use crate::session::Session;

    const FULL_AE_BRIDGE_FIXTURE: &str = r##"{
        "aeBridgeVersion": "1.0",
        "afterEffectsVersion": "25.2.0",
        "projectName": "Hero_Title_3D.aep",
        "activeCompId": "comp-1",
        "compositions": [
            {
                "id": "comp-2",
                "name": "Nested Badge",
                "width": 640,
                "height": 360,
                "fps": 30,
                "duration": 4.0,
                "backgroundColor": [0.05, 0.05, 0.08],
                "markers": [],
                "layers": [
                    {
                        "id": "comp-2-layer-1",
                        "index": 1,
                        "name": "Badge Shape",
                        "kind": "shape",
                        "enabled": true,
                        "threeDLayer": true,
                        "inPoint": 0.0,
                        "outPoint": 4.0,
                        "startTime": 0.0,
                        "stretch": 100.0,
                        "shape": {
                            "shapeKind": "rectangle",
                            "size": [400, 120],
                            "cornerRadius": 16,
                            "fillColor": [0.15, 0.55, 0.95],
                            "strokeColor": [1.0, 1.0, 1.0],
                            "strokeWidth": 4
                        },
                        "transform": {
                            "position": { "value": [320, 180, 0] },
                            "scale": { "value": [100, 100, 100] },
                            "opacity": { "value": 100 }
                        }
                    }
                ]
            },
            {
                "id": "comp-1",
                "name": "Main 3D Comp",
                "width": 1920,
                "height": 1080,
                "fps": 30,
                "duration": 5.0,
                "backgroundColor": [0.02, 0.03, 0.05],
                "markers": [
                    { "time": 1.0, "duration": 0.5, "comment": "Beat Drop" }
                ],
                "layers": [
                    {
                        "id": "cam-1",
                        "index": 1,
                        "name": "Main 2-Node Camera",
                        "kind": "camera",
                        "enabled": true,
                        "threeDLayer": true,
                        "inPoint": 0.0,
                        "outPoint": 5.0,
                        "transform": {
                            "position": {
                                "value": [960, 540, -1800],
                                "keyframes": [
                                    { "time": 0.0, "value": [960, 540, -2200], "inType": "bezier", "outType": "bezier", "outEase": [{ "speed": 0, "influence": 40 }], "inEase": [{ "speed": 0, "influence": 40 }] },
                                    { "time": 2.0, "value": [960, 540, -1400], "inType": "bezier", "outType": "linear", "inEase": [{ "speed": 0, "influence": 60 }] }
                                ]
                            },
                            "orientation": { "value": [0, 0, 0] }
                        },
                        "camera": {
                            "mode": "twoNode",
                            "pointOfInterest": { "value": [960, 540, 0] },
                            "zoom": { "value": 2666.6667 },
                            "depthOfField": { "value": true },
                            "focusDistance": { "value": 1800 },
                            "aperture": { "value": 45 },
                            "blurLevel": { "value": 100 },
                            "filmSizeMm": 36.0
                        }
                    },
                    {
                        "id": "light-1",
                        "index": 2,
                        "name": "Key Spotlight",
                        "kind": "light",
                        "enabled": true,
                        "threeDLayer": true,
                        "inPoint": 0.0,
                        "outPoint": 5.0,
                        "transform": {
                            "position": { "value": [1260, 140, -900] }
                        },
                        "light": {
                            "lightType": "spot",
                            "pointOfInterest": { "value": [960, 540, 0] },
                            "intensity": { "value": 140 },
                            "color": { "value": [1.0, 0.92, 0.84] },
                            "coneAngle": { "value": 48 },
                            "coneFeather": { "value": 35 },
                            "falloff": { "value": 2 },
                            "radius": { "value": 400 },
                            "falloffDistance": { "value": 2800 },
                            "castsShadows": { "value": true },
                            "shadowDarkness": { "value": 85 },
                            "shadowDiffusion": { "value": 2.0 }
                        }
                    },
                    {
                        "id": "null-rig",
                        "index": 3,
                        "name": "Master 3D Null",
                        "kind": "null",
                        "enabled": true,
                        "threeDLayer": true,
                        "inPoint": 0.0,
                        "outPoint": 5.0,
                        "transform": {
                            "position": { "value": [960, 540, 0] },
                            "scale": { "value": [100, 100, 100] },
                            "yRotation": { "value": 12 }
                        },
                        "expressionControls": [
                            {
                                "name": "Pulse Amount",
                                "kind": "slider",
                                "enabled": true,
                                "property": { "value": 25.0 }
                            }
                        ]
                    },
                    {
                        "id": "title-text",
                        "index": 4,
                        "name": "Hero Title",
                        "kind": "text",
                        "enabled": true,
                        "threeDLayer": true,
                        "parentIndex": 3,
                        "inPoint": 0.0,
                        "outPoint": 5.0,
                        "transform": {
                            "position": {
                                "value": [960, 480, -120],
                                "expression": "wiggle(2, 15)",
                                "expressionEnabled": true
                            },
                            "opacity": {
                                "value": 100,
                                "keyframes": [
                                    { "time": 0.0, "value": 0, "inType": "linear", "outType": "bezier", "outEase": [{ "speed": 0, "influence": 50 }] },
                                    { "time": 0.5, "value": 100, "inType": "bezier", "outType": "hold", "inEase": [{ "speed": 0, "influence": 50 }] }
                                ]
                            }
                        },
                        "text": {
                            "sourceText": {
                                "text": "CINEMATIC BRIDGE",
                                "font": "Inter",
                                "fontSize": 96,
                                "fillColor": [1.0, 1.0, 1.0],
                                "strokeColor": [0.1, 0.1, 0.2],
                                "strokeWidth": 3,
                                "justification": "center",
                                "tracking": 40
                            },
                            "animators": [
                                {
                                    "name": "Fade Up",
                                    "enabled": true,
                                    "properties": {
                                        "position": { "value": [0, 30] },
                                        "opacity": { "value": 0 }
                                    },
                                    "selectors": [
                                        {
                                            "start": { "value": 0 },
                                            "end": { "value": 100 },
                                            "offset": { "value": 0 },
                                            "units": "percent",
                                            "basedOn": "characters",
                                            "shape": "rampUp",
                                            "smoothness": 100
                                        }
                                    ]
                                }
                            ]
                        },
                        "effects": [
                            {
                                "name": "Trapcode Particular",
                                "matchName": "tc Particular",
                                "enabled": true,
                                "isExpressionControl": false
                            },
                            {
                                "name": "Optical Flares",
                                "matchName": "VIDEOCOPILOT OpticalFlares",
                                "enabled": true,
                                "isExpressionControl": false
                            }
                        ]
                    },
                    {
                        "id": "precomp-badge",
                        "index": 5,
                        "name": "Badge Precomp",
                        "kind": "precomp",
                        "enabled": true,
                        "threeDLayer": true,
                        "collapseTransformations": true,
                        "inPoint": 0.5,
                        "outPoint": 4.5,
                        "startTime": 0.5,
                        "stretch": 100.0,
                        "source": { "precompId": "comp-2", "width": 640, "height": 360 },
                        "transform": {
                            "position": { "value": [960, 720, 50] },
                            "scale": { "value": [100, 100, 100] },
                            "opacity": { "value": 100 }
                        }
                    },
                    {
                        "id": "plate-video",
                        "index": 6,
                        "name": "Background Plate",
                        "kind": "av",
                        "enabled": true,
                        "threeDLayer": false,
                        "inPoint": 0.0,
                        "outPoint": 5.0,
                        "startTime": 0.0,
                        "stretch": 100.0,
                        "source": {
                            "footagePath": "/Volumes/SSD/clip0.mp4",
                            "isStill": false,
                            "width": 1920,
                            "height": 1080
                        },
                        "transform": {
                            "position": { "value": [960, 540] },
                            "scale": { "value": [100, 100] },
                            "opacity": { "value": 100 }
                        },
                        "masks": [
                            {
                                "name": "Vignette Mask",
                                "mode": "subtract",
                                "inverted": false,
                                "path": {
                                    "vertices": [[192, 108], [1728, 108], [1728, 972], [192, 972]],
                                    "inTangents": [[0, 0], [0, 0], [0, 0], [0, 0]],
                                    "outTangents": [[0, 0], [0, 0], [0, 0], [0, 0]],
                                    "closed": true
                                },
                                "opacity": { "value": 90 },
                                "feather": { "value": 24 },
                                "expansion": { "value": -12 }
                            }
                        ]
                    },
                    {
                        "id": "grade-adj",
                        "index": 7,
                        "name": "Master Grade",
                        "kind": "adjustment",
                        "enabled": true,
                        "inPoint": 0.0,
                        "outPoint": 5.0,
                        "effects": [
                            {
                                "name": "Magic Bullet Looks",
                                "matchName": "MBLooks3",
                                "enabled": true,
                                "isExpressionControl": false
                            }
                        ]
                    }
                ]
            }
        ],
        "unsupportedEffects": []
    }"##;

    #[test]
    fn ae_bridge_imports_full_3d_comp_and_roundtrips_through_session() {
        let out = import_ae_bridge_json(FULL_AE_BRIDGE_FIXTURE, &InterchangeOptions::default())
            .expect("import AE bridge fixture");

        let r = &out.report;
        assert_eq!(r.compositions_imported, 2);
        assert_eq!(r.cameras_imported, 1);
        assert_eq!(r.lights_imported, 1);
        assert_eq!(r.null_layers, 1);
        assert_eq!(r.text_layers, 1);
        assert_eq!(r.shape_layers, 1); // inside nested precomp comp-2
        assert_eq!(r.adjustment_layers, 1);
        assert_eq!(r.masks_imported, 1);
        assert_eq!(r.expression_controls_imported, 1);
        assert_eq!(r.expressions_imported, 1);
        assert!(r.keyframes_imported >= 8);
        assert_eq!(r.unsupported_effects.len(), 3);
        assert!(
            r.unsupported_effects
                .iter()
                .any(|e| e.match_name == "tc Particular")
        );
        assert!(
            r.unsupported_effects
                .iter()
                .any(|e| e.match_name == "VIDEOCOPILOT OpticalFlares")
        );
        assert!(
            r.unsupported_effects
                .iter()
                .any(|e| e.match_name == "MBLooks3")
        );

        let proj = &out.imported.project;
        assert_eq!(proj.width, 1920);
        assert_eq!(proj.height, 1080);
        assert_eq!(proj.fps, 30.0);
        assert_eq!(proj.timeline.cameras.len(), 1);
        assert_eq!(proj.timeline.cameras[0].mode, CameraNodeMode::TwoNode);
        assert!(proj.timeline.cameras[0].dof.enabled);
        assert_eq!(proj.timeline.lights.len(), 1);
        assert_eq!(proj.timeline.lights[0].kind, Light3DKind::Spot);
        assert!(proj.timeline.lights[0].casts_shadows);
        assert_eq!(proj.timeline.masks.len(), 1);
        assert_eq!(
            proj.timeline.masks[0].boolean_mode,
            MaskBooleanMode::Subtract
        );
        assert!((proj.timeline.masks[0].expansion - (-12.0)).abs() < 1e-6);
        assert!(proj.compositions.contains_key("comp-2"));
        assert!(
            proj.timeline
                .layers
                .iter()
                .any(|l| l.id == "precomp-badge" && l.collapse_transformations)
        );
        assert!(proj.timeline.layers.iter().any(|l| l.id == "title-text"
            && l.parent.as_ref().and_then(|b| b.parent.as_deref()) == Some("null-rig")));
        assert_eq!(out.imported.markers.len(), 1);
        assert_eq!(out.imported.markers[0].frame, 30);

        // Canonical schema 2.1 round-trip through Project::parse AND Session::open!
        let json_21 = imported_project_to_json(&out.imported, InterchangeFormat::AeBridge)
            .expect("serialize schema 2.1 JSON");
        let reparsed = Project::parse(&json_21).expect("Project::parse canonical 2.1");
        assert_eq!(reparsed.timeline.cameras.len(), 1);
        assert_eq!(reparsed.timeline.lights.len(), 1);
        assert_eq!(reparsed.timeline.masks.len(), 1);
        assert!(reparsed.compositions.contains_key("comp-2"));

        let session = Session::from_json(&json_21, 0).expect("Session::from_json canonical 2.1");
        assert_eq!(session.project().width, 1920);
        assert_eq!(session.project().timeline.cameras.len(), 1);
        assert_eq!(session.project().timeline.lights.len(), 1);
    }

    #[test]
    fn ae_bridge_malformed_and_adversarial_inputs_never_panic() {
        let opts = InterchangeOptions::default();
        let samples = [
            "",
            "{}",
            "null",
            "[]",
            r#"{"aeBridgeVersion":"9.9","compositions":[]}"#,
            r#"{"aeBridgeVersion":"1.0","compositions":[]}"#,
            r#"{"aeBridgeVersion":"1.0","compositions":[{"id":"c1","width":0,"height":0,"fps":-5,"duration":-1,"layers":[{"kind":"camera","camera":{"mode":"unknown","zoom":{"value":"nan"}}},{"kind":"light","light":{"lightType":"laser","intensity":{"value":1e308}}},{"kind":"text","text":{"sourceText":{"text":"hi","expression":"((( broken syntax","expressionEnabled":true}}},{"kind":"av","masks":[{"mode":"add","path":{"vertices":[[1],[1,2,3]]}}]}]}]}"#,
        ];
        for sample in samples {
            let _ = import_ae_bridge_json(sample, &opts);
        }
        // Truncated prefixes of the valid fixture must never panic.
        for cut in (0..FULL_AE_BRIDGE_FIXTURE.len()).step_by(37) {
            if FULL_AE_BRIDGE_FIXTURE.is_char_boundary(cut) {
                let _ = import_ae_bridge_json(&FULL_AE_BRIDGE_FIXTURE[..cut], &opts);
            }
        }
    }

    #[test]
    fn data35_ae_bridge_reverse_3d_anchor_negative_inpoint_audio_and_from_path() {
        use crate::interchange::imported_project_to_json;
        use std::path::Path;

        // 1. Compound extension `.aebridge.json` resolves cleanly via InterchangeFormat::from_path.
        assert_eq!(
            InterchangeFormat::from_path(Path::new("/tmp/my_comp.aebridge.json")),
            Some(InterchangeFormat::AeBridge)
        );
        assert_eq!(
            InterchangeFormat::from_path(Path::new("C:\\exports\\Scene.AEBRIDGE.JSON")),
            Some(InterchangeFormat::AeBridge)
        );
        assert_eq!(InterchangeFormat::from_path(Path::new("plain.json")), None);

        let doc = r#"{
            "aeBridgeVersion": "1.0",
            "afterEffectsVersion": "25.0",
            "projectName": "DATA35.aep",
            "activeCompId": "c1",
            "compositions": [{
                "id": "c1",
                "name": "Main",
                "width": 1920,
                "height": 1080,
                "fps": 30,
                "duration": 5.0,
                "layers": [
                    {
                        "id": "vid-rev",
                        "index": 1,
                        "name": "Reversed Clip",
                        "kind": "av",
                        "enabled": true,
                        "threeDLayer": true,
                        "inPoint": -1.0,
                        "outPoint": 2.0,
                        "startTime": -2.0,
                        "stretch": -50.0,
                        "source": {
                            "footagePath": "/Volumes/SSD/action.mp4",
                            "isStill": false,
                            "width": 800,
                            "height": 600
                        },
                        "transform": {
                            "anchorPoint": { "value": [400, 300, 12] },
                            "position": { "value": [960, 540, 0] },
                            "scale": { "value": [100, 100, 100] }
                        }
                    },
                    {
                        "id": "vid-3d-offset",
                        "index": 2,
                        "name": "OffCenter3D",
                        "kind": "av",
                        "enabled": true,
                        "threeDLayer": true,
                        "inPoint": 0.0,
                        "outPoint": 2.0,
                        "startTime": 0.0,
                        "stretch": 100.0,
                        "source": {
                            "footagePath": "/Volumes/SSD/still.png",
                            "isStill": true,
                            "width": 400,
                            "height": 200
                        },
                        "transform": {
                            "anchorPoint": { "value": [100, 50, -5] }
                        }
                    },
                    {
                        "id": "aud-1",
                        "index": 3,
                        "name": "Music Bed",
                        "kind": "av",
                        "enabled": true,
                        "inPoint": 1.0,
                        "outPoint": 4.0,
                        "startTime": 0.0,
                        "stretch": 50.0,
                        "source": {
                            "footagePath": "/Volumes/SSD/music.wav",
                            "isStill": false,
                            "width": 0,
                            "height": 0
                        }
                    }
                ]
            }]
        }"#;

        let out = import_ae_bridge_json(doc, &InterchangeOptions::default())
            .expect("import data35 fixture");

        // Warning emitted for reversed video stretch & Project::parse succeeds on canonical JSON!
        assert!(
            out.report
                .warnings
                .iter()
                .any(|w| w.code == "unsupported_ae_reverse_stretch"),
            "expected reverse stretch warning, got: {:?}",
            out.report.warnings
        );
        let json_21 = imported_project_to_json(&out.imported, InterchangeFormat::AeBridge)
            .expect("serialize 2.1");
        let parsed = Project::parse(&json_21).expect("Project::parse must accept imported project");

        // Video layer: reversed cleared, negative inPoint + 2x stretch source_start = (0 - (-2)) * 2 * 30 = 120.
        let v_rev = parsed
            .timeline
            .layers
            .iter()
            .find(|l| l.id == "vid-rev")
            .expect("vid-rev layer");
        assert_eq!(v_rev.from, 0);
        assert_eq!(v_rev.duration_in_frames, 60);
        assert_eq!(v_rev.transform_3d.anchor, [0.0, 0.0, 12.0]);
        let Content::Video {
            clip,
            embedded_audio,
            ..
        } = &v_rev.content
        else {
            panic!("expected video content");
        };
        assert!(!clip.timing.reversed);
        assert!(!embedded_audio.is_reversed);
        assert!((clip.span_source_start - 120.0).abs() < 1e-3);

        // 3D anchor off-center: [100 - 200, 50 - 100, -5] = [-100, -50, -5]
        let v_off = parsed
            .timeline
            .layers
            .iter()
            .find(|l| l.id == "vid-3d-offset")
            .expect("vid-3d-offset layer");
        assert_eq!(v_off.transform_3d.anchor, [-100.0, -50.0, -5.0]);

        // Audio-only footage routed to timeline.audio (NOT timeline.layers)
        assert!(
            !parsed.timeline.layers.iter().any(|l| l.id == "aud-1"),
            "audio-only footage must not be placed in video layers"
        );
        let aud = parsed
            .timeline
            .audio
            .iter()
            .find(|a| a.id == "aud-1")
            .expect("aud-1 routed to timeline.audio");
        assert_eq!(aud.from, 30);
        assert_eq!(aud.duration_in_frames, 90);
        // (1.0 - 0.0) * 2.0 * 30 = 60.0
        assert!((aud.source_start_exact - 60.0).abs() < 1e-3);
    }
}
