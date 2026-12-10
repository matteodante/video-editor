use super::{
    ProjectError, SCHEMA_VERSION, refuse,
    timeline::validate_timeline,
    types::{
        AdjustmentLayer, AudioItem, AutoOrientMode, ClipLook, ColorManagement, Composition,
        Content, Controller, EmbeddedAudio, Item, Layer, LayerStyle, LivePreview, MaskBooleanMode,
        MaskLayer, MaskShapeKind, MaskVertex, MetadataValue, MotionBlurSpec, Project, ShadowPiece,
        ShadowRange, StabilizationSettings, Timeline, Track, TrackMatte, TrackMatteMode,
        Transform3D, TriangleDirection, WorkingFormat,
    },
};
use crate::audio::mixer::{AudioBus, AudioSend, Automation, Routing};
use crate::audio_dsp::{AudioDuckingSettings, AudioEqSettings, EqBandType};
use crate::effects::{EFFECTS, Effect, Param};
use crate::graph::{Binding, Expression, Link, Reference};
use crate::keyframes::{
    Bezier, Easing, EasingConfig, ItemKeyframes, KeyframeLane, Spatial, Spring, TemporalHandle,
    UnifiedKeyframe, sanitize_spring_params,
};
use crate::lottie::{LoopMode, LottieTiming};
use crate::motion::{
    MotionAnimationLayer, MotionLayerBlendMode, MotionLayerTrack, MotionModifier,
    MotionModifierChannelGains, MotionModifierKind,
};
use crate::pin::CornerPin;
use crate::property_registry::PropertyRegistry;
use crate::shape::{ShapeLinearGradient, ShapeStyle};
use crate::subtitle::{SubtitleCue, SubtitleSegment};
use crate::text::{Font, HAlign, Span, TextShadow, TextStyle, VAlign};
use crate::text_motion::{
    TextMotionEasing, TextMotionEffect, TextMotionOrder, TextMotionPresetId, TextMotionSpec,
    TextMotionUnit,
};
use crate::time::to_rate;
use crate::timeline::motion_blur::SmoothSlowMotion;
use crate::timeline::position::ClipTiming;
use crate::timeline::speed::{Ease, EaseSlice, SpeedCurve, SpeedKey};
use crate::timeline::video::VideoClip;
use crate::transforms::{CropSettings, TransformOverride, TransformProperties};
use crate::transitions::{
    Property as TransitionProperty, Timing, Transition, is_supported_transition, resolve_windows,
};
use editor_types::layer::{LayerStyleKind, StrokePosition};
use editor_types::property::{PropertyId, PropertyKind, PropertyValue};
use editor_types::text::{StrokeCap, StrokeJoin};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};

#[derive(Default)]
pub struct ReadMemo {
    pub(super) items: HashMap<String, (Value, Item, Vec<String>)>,
    pub(super) keyframes: HashMap<String, (Value, ItemKeyframes, Vec<String>)>,
}

const METADATA_KEYS: &[&str] = &[
    "width",
    "height",
    "fps",
    "backgroundColor",
    "workingFormat",
    "colorManagement",
];

/// Metadata keys only the engine changes (through `setProjectMetadata`) and writes only when they are not the
/// default: a document patch keeps the engine's copy, and a key's absence is a value.
const ENGINE_METADATA_KEYS: &[&str] = &["workingFormat", "colorManagement"];

const TIMELINE_KEYS: &[&str] = &[
    "tracks",
    "items",
    "transitions",
    "keyframes",
    "compositions",
    "topLevelSequenceIds",
    "markers",
    "inPoint",
    "outPoint",
    "masterBusDb",
    "busAudioEq",
    "audioBuses",
    "currentFrame",
    "zoomLevel",
    "scrollPosition",
];

const TRACK_KEYS: &[&str] = &[
    "id",
    "name",
    "kind",
    "height",
    "locked",
    "syncLock",
    "visible",
    "muted",
    "solo",
    "order",
    "items",
    "volume",
    "pan",
    "outputBusId",
    "sends",
    "automation",
];

const AUDIO_BUS_KEYS: &[&str] = &[
    "id",
    "name",
    "volume",
    "pan",
    "muted",
    "outputBusId",
    "sends",
    "automation",
];

/// Mixer fields the engine owns on tracks and items; a prior document's copy never overrides the engine's
/// (an absent key means "default", so merging an old value back would undo a reset).
const ENGINE_TRACK_MIX_KEYS: &[&str] = &["pan", "outputBusId", "sends", "automation"];
const ENGINE_ITEM_MIX_KEYS: &[&str] = &["audioChannelMap"];

const COMPOSITION_KEYS: &[&str] = &[
    "id",
    "name",
    "editorKind",
    "items",
    "tracks",
    "transitions",
    "keyframes",
    "fps",
    "width",
    "height",
    "durationInFrames",
    "backgroundColor",
    "compositionControls",
    "markers",
    "inPoint",
    "outPoint",
    "busAudioEq",
];

const TRANSFORM_KEYS: &[&str] = &[
    "x",
    "y",
    "width",
    "height",
    "anchorX",
    "anchorY",
    "rotation",
    "flipHorizontal",
    "flipVertical",
    "opacity",
    "cornerRadius",
    "aspectRatioLocked",
];

const CROP_KEYS: &[&str] = &["left", "right", "top", "bottom", "softness", "refit"];

const TRANSITION_KEYS: &[&str] = &[
    "id",
    "type",
    "presentation",
    "timing",
    "bezierPoints",
    "leftClipId",
    "rightClipId",
    "trackId",
    "durationInFrames",
    "direction",
    "alignment",
    "properties",
    "presetId",
    "createdAt",
    "lastModifiedAt",
];

const AUDIO_ITEM_KEYS: &[&str] = &[
    "id",
    "type",
    "trackId",
    "label",
    "from",
    "durationInFrames",
    "mediaId",
    "src",
    "waveformData",
    "offset",
    "trimStart",
    "trimEnd",
    "sourceStart",
    "sourceEnd",
    "sourceDuration",
    "sourceFps",
    "speed",
    "isReversed",
    "volume",
    "audioFadeIn",
    "audioFadeOut",
    "audioFadeInCurve",
    "audioFadeOutCurve",
    "audioFadeInCurveX",
    "audioFadeOutCurveX",
    "audioPitchSemitones",
    "audioPitchCents",
    "audioDucking",
    "originId",
    "linkedGroupId",
    "compositionId",
    "metadata",
    "audioChannelMap",
];

const ITEM_KEYS: &[&str] = &[
    "id",
    "trackId",
    "from",
    "durationInFrames",
    "label",
    "type",
    "originId",
    "linkedGroupId",
    "mediaId",
    "src",
    "sourceWidth",
    "sourceHeight",
    "transform",
    "transform3d",
    "crop",
    "blendMode",
    "effects",
    "layerStyles",
    "isGuide",
    "autoOrient",
    "timeRemap",
    "transformParent",
    "motionLayers",
    "motionModifiers",
    "cornerPin",
    "livePreview",
    "metadata",
    "trackMatte",
];

const COMPOSITION_ITEM_KEYS: &[&str] = &[
    "compositionId",
    "compositionWidth",
    "compositionHeight",
    "compositionControlOverrides",
    "sourceStart",
    "sourceEnd",
    "sourceDuration",
    "sourceFps",
    "trimStart",
    "trimEnd",
    "offset",
    "speed",
    "fadeIn",
    "fadeOut",
];

const VIDEO_ITEM_KEYS: &[&str] = &[
    "src",
    "audioSrc",
    "thumbnailUrl",
    "offset",
    "embeddedAudioMuted",
    "trimStart",
    "trimEnd",
    "sourceStart",
    "sourceEnd",
    "sourceDuration",
    "sourceFps",
    "speed",
    "speedCurve",
    "sourceFrameOffset",
    "isReversed",
    "fadeIn",
    "fadeOut",
    "volume",
    "audioFadeIn",
    "audioFadeOut",
    "audioFadeInCurve",
    "audioFadeOutCurve",
    "audioFadeInCurveX",
    "audioFadeOutCurveX",
    "audioPitchSemitones",
    "audioPitchCents",
    "audioDucking",
    "originId",
    "linkedGroupId",
    "stabilization",
    "inputColor",
    "look",
    "motionBlur",
    "shadowRemoval",
    "audioChannelMap",
];

const LOTTIE_ITEM_KEYS: &[&str] = &[
    "src",
    "thumbnailUrl",
    "frameRate",
    "totalFrames",
    "loop",
    "reversed",
    "loopMode",
    "segmentStart",
    "segmentEnd",
    "speed",
    "animationId",
    "themeId",
    "textOverrides",
    "colorOverrides",
    "slotOverrides",
];

const MASK_KEYS: &[&str] = &[
    "id",
    "trackId",
    "from",
    "durationInFrames",
    "label",
    "type",
    "originId",
    "linkedGroupId",
    "shapeType",
    "fillColor",
    "fillEnabled",
    "strokeColor",
    "strokeWidth",
    "strokeEnabled",
    "strokeLineCap",
    "strokeLineJoin",
    "strokeMiterLimit",
    "taperStartWidth",
    "taperEndWidth",
    "taperStartLength",
    "taperEndLength",
    "blendMode",
    "isMask",
    "maskType",
    "maskMode",
    "maskExpansion",
    "maskInvert",
    "maskOpacity",
    "maskFeather",
    "cornerRadius",
    "direction",
    "points",
    "innerRadius",
    "pathVertices",
    "pathClosed",
    "transform",
    "transformParent",
    "motionLayers",
    "motionModifiers",
    "livePreview",
    "metadata",
];

const CONTROLLER_KEYS: &[&str] = &[
    "id",
    "trackId",
    "from",
    "durationInFrames",
    "label",
    "type",
    "originId",
    "linkedGroupId",
    "controllerKind",
    "transform",
    "transformParent",
    "motionLayers",
    "motionModifiers",
    "livePreview",
    "metadata",
];

const SHAPE_ITEM_KEYS: &[&str] = &[
    "shapeType",
    "isMask",
    "maskType",
    "maskMode",
    "maskExpansion",
    "maskInvert",
    "maskOpacity",
    "maskFeather",
    "fillColor",
    "fillEnabled",
    "fillType",
    "gradientStartColor",
    "gradientEndColor",
    "gradientAngle",
    "strokeColor",
    "strokeWidth",
    "strokeEnabled",
    "strokeLineCap",
    "strokeLineJoin",
    "strokeMiterLimit",
    "cornerRadius",
    "direction",
    "points",
    "innerRadius",
    "pathVertices",
    "pathClosed",
    "trimPathStart",
    "trimPathEnd",
    "trimPathOffset",
    "taperStartWidth",
    "taperEndWidth",
    "taperStartLength",
    "taperEndLength",
];

const TEXT_ITEM_KEYS: &[&str] = &[
    "text",
    "textSpans",
    "spanLayout",
    "textLayoutDrafts",
    "textStylePresetId",
    "textStyleScale",
    "textMotion",
    "textRole",
    "captionSource",
    "color",
    "fontSize",
    "fontFamily",
    "fontWeight",
    "fontStyle",
    "underline",
    "letterSpacing",
    "backgroundColor",
    "backgroundRadius",
    "textAlign",
    "verticalAlign",
    "lineHeight",
    "textPadding",
    "textShadow",
    "stroke",
];

const SUBTITLE_ITEM_KEYS: &[&str] = &[
    "cues",
    "source",
    "sourceLabel",
    "language",
    "format",
    "sourceSubtitleId",
    "color",
    "fontSize",
    "fontFamily",
    "fontWeight",
    "fontStyle",
    "underline",
    "letterSpacing",
    "backgroundColor",
    "backgroundRadius",
    "textAlign",
    "verticalAlign",
    "lineHeight",
    "textPadding",
    "textShadow",
    "stroke",
];

pub fn parse_project(json: &str) -> Result<Project, ProjectError> {
    let root: Value = serde_json::from_str(json).map_err(|e| refuse(format!("not JSON: {e}")))?;
    from_value(&root)
}

pub fn from_value(root: &Value) -> Result<Project, ProjectError> {
    read_project(root, None)
}

pub fn from_value_memo(root: &Value, memo: &mut ReadMemo) -> Result<Project, ProjectError> {
    read_project(root, Some(memo))
}

pub fn serialize_project(project: &Project) -> Result<String, ProjectError> {
    let val = project_to_value(project);
    serde_json::to_string(&val).map_err(|e| refuse(format!("serialize project: {e}")))
}

pub fn apply_compat_json_patch(
    project: &Project,
    base_json: Option<&str>,
    patch_json: &str,
) -> Result<(Project, String), ProjectError> {
    let mut root: Value = match base_json {
        Some(raw) => serde_json::from_str(raw).map_err(|e| refuse(format!("not JSON: {e}")))?,
        None => project_to_value(project),
    };
    let patch: Value = serde_json::from_str(patch_json)
        .map_err(|e| refuse(format!("a patch that is not JSON: {e}")))?;
    let ops = patch["ops"]
        .as_array()
        .ok_or_else(|| refuse("a patch without `ops`"))?;
    for op in ops {
        apply_json_op(&mut root, op)?;
    }
    let mut next = read_document(&root, None)?;
    keep_engine_owned(project, &mut next);
    next.warn_routing();
    let next_json =
        serde_json::to_string(&root).map_err(|e| refuse(format!("serialize patch result: {e}")))?;
    Ok((next, next_json))
}

/// The parts of the project a JSON patch writes, read before it is applied so the session can keep them for undo.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct PatchTargets {
    pub(crate) metadata: bool,
    pub(crate) master_bus_db: bool,
    pub(crate) bus_audio_eq: bool,
    pub(crate) root_timeline: bool,
    pub(crate) compositions: std::collections::BTreeSet<String>,
}

/// Which parts of the project `patch_json` writes. Only its JSON syntax is checked here: [`apply_compat_json_patch`]
/// refuses the ops it cannot apply.
pub(crate) fn patch_targets(patch_json: &str) -> Result<PatchTargets, String> {
    let parsed: Value =
        serde_json::from_str(patch_json).map_err(|e| format!("invalid patch JSON: {e}"))?;
    let mut targets = PatchTargets::default();
    if let Some(ops) = parsed.get("ops").and_then(Value::as_array) {
        for op in ops {
            let kind = op.get("op").and_then(Value::as_str);
            if kind == Some("set") {
                match op.get("key").and_then(Value::as_str) {
                    Some("metadata") => targets.metadata = true,
                    Some("masterBusDb") => targets.master_bus_db = true,
                    Some("busAudioEq") => targets.bus_audio_eq = true,
                    _ => targets.root_timeline = true,
                }
            } else if let Some(cid) = op.get("composition").and_then(Value::as_str) {
                targets.compositions.insert(cid.to_owned());
            } else if op.get("in").and_then(Value::as_str) == Some("compositions") {
                if let Some(cid) = op
                    .get("id")
                    .or_else(|| op.get("value").and_then(|v| v.get("id")))
                    .and_then(Value::as_str)
                {
                    targets.compositions.insert(cid.to_owned());
                }
            } else {
                targets.root_timeline = true;
            }
        }
    }
    Ok(targets)
}

pub fn parse_item_keyframes_json(json: &str) -> Result<(String, ItemKeyframes), String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("not JSON: {e}"))?;
    parse_item_keyframes_with_warnings(&v, &mut Vec::new())
}

pub fn parse_binding_json(json: &str, what: &str) -> Result<Binding, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("not JSON: {e}"))?;
    parse_binding_with_warnings(&v, what, &mut Vec::new())
}

pub fn parse_motion_layers_json(
    json: &str,
    what: &str,
) -> Result<Vec<MotionAnimationLayer>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("not JSON: {e}"))?;
    let map = v
        .as_object()
        .ok_or_else(|| format!("{what} is not an object"))?;
    parse_motion_layers_with_warnings(map, what, &mut Vec::new())
}

pub fn parse_motion_modifiers_json(json: &str, what: &str) -> Result<Vec<MotionModifier>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("not JSON: {e}"))?;
    let map = v
        .as_object()
        .ok_or_else(|| format!("{what} is not an object"))?;
    parse_motion_modifiers_with_warnings(map, what, &mut Vec::new())
}

pub fn parse_text_motion_json(json: &str, what: &str) -> Result<Option<TextMotionSpec>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("not JSON: {e}"))?;
    let map = v
        .as_object()
        .ok_or_else(|| format!("{what} is not an object"))?;
    parse_text_motion_with_warnings(map, what, &mut Vec::new())
}

fn read_project(root: &Value, memo: Option<&mut ReadMemo>) -> Result<Project, ProjectError> {
    let mut project = read_document(root, memo)?;
    project.warn_routing();
    Ok(project)
}

impl Project {
    /// Warns about routing that cannot be honoured (an unknown bus, a loop of buses).
    fn warn_routing(&mut self) {
        let mut routing_warnings = Vec::new();
        self.mixer_strips(&mut routing_warnings);
        self.warnings.extend(routing_warnings);
    }
}

/// The project a document describes, before its routing is checked.
fn read_document(root: &Value, memo: Option<&mut ReadMemo>) -> Result<Project, ProjectError> {
    let mut warnings = Vec::new();
    let root = object(root, "the project")?;
    let schema_val = root
        .get("schemaVersion")
        .ok_or_else(|| refuse("the project has no schemaVersion"))?;
    match schema_val {
        Value::String(s) if s == SCHEMA_VERSION => {}
        Value::String(s) => {
            return Err(refuse(format!(
                "the project is at schema \"{s}\"; v2.1 reads \"{SCHEMA_VERSION}\" (older files must be migrated first)"
            )));
        }
        Value::Number(n) => {
            return Err(refuse(format!(
                "the project is at schema {n}; v2.1 reads \"{SCHEMA_VERSION}\" (older files must be migrated first)"
            )));
        }
        other => {
            return Err(refuse(format!(
                "the project has invalid schemaVersion {other}; v2.1 reads \"{SCHEMA_VERSION}\""
            )));
        }
    }

    let metadata = object(
        root.get("metadata")
            .ok_or_else(|| refuse("the project has no metadata"))?,
        "the metadata",
    )?;
    warn_unknown_keys(metadata, METADATA_KEYS, "the metadata", &mut warnings);
    let size = |key: &str| -> Result<u32, ProjectError> {
        let v = required_number(metadata, key, "the metadata")?;
        if v.fract() != 0.0 || v < 1.0 || v > 16384.0 {
            return Err(refuse(format!(
                "the metadata's `{key}` is not a canvas size"
            )));
        }
        Ok(v as u32)
    };
    let background = match metadata.get("backgroundColor") {
        None | Some(Value::Null) => [0, 0, 0],
        Some(v) => v.as_str().and_then(hex_colour).ok_or_else(|| {
            refuse(format!(
                "the background colour {v} is not #rrggbb, which v2 does not read yet"
            ))
        })?,
    };
    let working_format = match metadata.get("workingFormat") {
        None | Some(Value::Null) => WorkingFormat::Float16,
        Some(v) => v.as_str().and_then(WorkingFormat::parse).ok_or_else(|| {
            refuse(format!(
                "the metadata's `workingFormat` {v} is neither \"float16\" nor \"float32\""
            ))
        })?,
    };
    let color_management = match metadata.get("colorManagement") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let color = <ColorManagement as serde::Deserialize>::deserialize(v).map_err(|e| {
                refuse(format!(
                    "the metadata's `colorManagement` {v} is not read: {e}"
                ))
            })?;
            color.check().map_err(refuse)?;
            Some(color)
        }
    };
    let timeline = object(
        root.get("timeline")
            .ok_or_else(|| refuse("the project has no timeline"))?,
        "the timeline",
    )?;
    let bus_audio_eq = timeline
        .get("busAudioEq")
        .filter(|v| !v.is_null())
        .and_then(audio_eq_from_value);
    warn_unknown_keys(timeline, TIMELINE_KEYS, "the timeline", &mut warnings);
    let body = timeline_body(timeline, "the timeline", false, memo, &mut warnings)?;
    let mut compositions = HashMap::new();
    if let Some(list) = timeline.get("compositions").filter(|v| !v.is_null()) {
        for value in list
            .as_array()
            .ok_or_else(|| refuse("the timeline's `compositions` is not a list"))?
        {
            let (id, c) = composition(value, &mut warnings)?;
            compositions.insert(id, c);
        }
    }
    let media = parse_native_media_map(root);
    let project = Project {
        width: size("width")?,
        height: size("height")?,
        fps: required_number(metadata, "fps", "the metadata")?,
        master_bus_db: number(timeline, "masterBusDb", "the timeline")?.unwrap_or(0.0),
        bus_audio_eq,
        background,
        working_format,
        color_management,
        timeline: body,
        compositions,
        media,
        warnings,
    };
    project.refuse_cycles()?;
    Ok(project)
}

fn parse_native_media_map(root: &Map<String, Value>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(Value::Object(map)) = root.get("media") else {
        return out;
    };
    for (id, entry) in map {
        let candidate = match entry {
            Value::String(s) => Some(s.as_str()),
            Value::Object(obj) => obj
                .get("path")
                .or_else(|| obj.get("filePath"))
                .and_then(Value::as_str),
            _ => None,
        };
        if let Some(p) = candidate {
            let trimmed = p.trim();
            if !trimmed.is_empty()
                && !trimmed.starts_with("blob:")
                && !trimmed.starts_with("http://")
                && !trimmed.starts_with("https://")
                && !trimmed.starts_with("data:")
            {
                out.insert(id.clone(), trimmed.to_owned());
            }
        }
    }
    out
}

fn to_metadata(v: &Value) -> MetadataValue {
    match v {
        Value::Null => MetadataValue::Null,
        Value::Bool(b) => MetadataValue::Bool(*b),
        Value::Number(n) => MetadataValue::Number(n.as_f64().unwrap_or(0.0)),
        Value::String(s) => MetadataValue::String(s.clone()),
        Value::Array(arr) => MetadataValue::Array(arr.iter().map(to_metadata).collect()),
        Value::Object(obj) => MetadataValue::Object(
            obj.iter()
                .map(|(k, v)| (k.clone(), to_metadata(v)))
                .collect(),
        ),
    }
}

fn opt_metadata(map: &Map<String, Value>) -> Option<MetadataValue> {
    map.get("metadata")
        .filter(|v| !v.is_null())
        .map(to_metadata)
}

fn object<'a>(value: &'a Value, what: &str) -> Result<&'a Map<String, Value>, ProjectError> {
    value
        .as_object()
        .ok_or_else(|| refuse(format!("{what} is not an object")))
}

fn warn_unknown_keys(
    map: &Map<String, Value>,
    keys: &[&str],
    what: &str,
    warnings: &mut Vec<String>,
) {
    for key in map.keys() {
        if !keys.contains(&key.as_str()) {
            let msg = format!("{what} has unknown field `{key}` (ignored)");
            #[cfg(all(debug_assertions, not(test)))]
            eprintln!("[project] warning: {msg}");
            warnings.push(msg);
        }
    }
}

fn number(map: &Map<String, Value>, key: &str, what: &str) -> Result<Option<f64>, ProjectError> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .map(Some)
            .ok_or_else(|| refuse(format!("{what}: `{key}` is not a number"))),
    }
}

fn required_number(map: &Map<String, Value>, key: &str, what: &str) -> Result<f64, ProjectError> {
    number(map, key, what)?.ok_or_else(|| refuse(format!("{what} has no `{key}`")))
}

fn string<'a>(map: &'a Map<String, Value>, key: &str, what: &str) -> Result<&'a str, ProjectError> {
    map.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| refuse(format!("{what} has no `{key}` string")))
}

fn flag(map: &Map<String, Value>, key: &str, what: &str) -> Result<Option<bool>, ProjectError> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_bool()
            .map(Some)
            .ok_or_else(|| refuse(format!("{what}: `{key}` is not true or false"))),
    }
}

fn whole_frames(map: &Map<String, Value>, key: &str, what: &str) -> Result<i64, ProjectError> {
    let v = required_number(map, key, what)?;
    if v.fract() != 0.0 {
        return Err(refuse(format!("{what}: `{key}` is not a whole frame")));
    }
    Ok(v as i64)
}

fn hex_colour_alpha(text: &str) -> Option<[u8; 4]> {
    let digits = text.strip_prefix('#')?;
    match digits.len() {
        6 => hex_colour(text).map(|[r, g, b]| [r, g, b, 255]),
        8 if digits.bytes().all(|b| b.is_ascii_hexdigit()) => {
            let value = u32::from_str_radix(digits, 16).ok()?;
            Some([
                (value >> 24) as u8,
                (value >> 16) as u8,
                (value >> 8) as u8,
                value as u8,
            ])
        }
        _ => None,
    }
}

/// `#rrggbb`, `#rrggbbaa`, or the CSS `rgb(r, g, b)` / `rgba(r, g, b, a)` the editor's caption styles write
/// (channels 0 to 255, alpha 0 to 1).
fn css_colour_alpha(text: &str) -> Option<[u8; 4]> {
    let text = text.trim();
    if text.starts_with('#') {
        return hex_colour_alpha(text);
    }
    let args = text
        .strip_prefix("rgba(")
        .or_else(|| text.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts: Vec<&str> = args.split(',').map(str::trim).collect();
    let channel = |p: &str| -> Option<u8> {
        let v: f64 = p.parse().ok()?;
        (0.0..=255.0).contains(&v).then(|| v.round() as u8)
    };
    let alpha = match parts.get(3) {
        None => 255,
        Some(p) => {
            let v: f64 = p.parse().ok()?;
            if !(0.0..=1.0).contains(&v) {
                return None;
            }
            (v * 255.0).round() as u8
        }
    };
    if parts.len() > 4 {
        return None;
    }
    Some([
        channel(parts.first()?)?,
        channel(parts.get(1)?)?,
        channel(parts.get(2)?)?,
        alpha,
    ])
}

fn hex_colour(text: &str) -> Option<[u8; 3]> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    Some([(value >> 16) as u8, (value >> 8) as u8, value as u8])
}

fn parse_vertex_list(
    list: &[Value],
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Vec<MaskVertex>, ProjectError> {
    let pair = |v: &Map<String, Value>, key: &str| -> Result<[f64; 2], ProjectError> {
        match v.get(key).and_then(Value::as_array).map(Vec::as_slice) {
            Some([x, y]) => match (x.as_f64(), y.as_f64()) {
                (Some(x), Some(y)) => Ok([x, y]),
                _ => Err(refuse(format!(
                    "{what}: a vertex's `{key}` is not two numbers"
                ))),
            },
            _ => Err(refuse(format!(
                "{what}: a vertex's `{key}` is not two numbers"
            ))),
        }
    };
    list.iter()
        .map(|v| {
            let v = object(v, &format!("{what}'s vertex"))?;
            warn_unknown_keys(
                v,
                &["position", "inHandle", "outHandle", "tangentMode"],
                what,
                warnings,
            );
            Ok(MaskVertex {
                position: pair(v, "position")?,
                in_handle: pair(v, "inHandle")?,
                out_handle: pair(v, "outHandle")?,
            })
        })
        .collect()
}

fn parse_mask_vertices(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Vec<MaskVertex>, ProjectError> {
    let list = match map.get("pathVertices") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(list)) => list,
        Some(_) => return Err(refuse(format!("{what}: `pathVertices` is not a list"))),
    };
    parse_vertex_list(list, what, warnings)
}

fn parse_corner_pin(
    v: &Value,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<CornerPin, String> {
    let map = v
        .as_object()
        .ok_or_else(|| format!("{what}: `cornerPin` is not an object"))?;
    for k in map.keys() {
        if !matches!(
            k.as_str(),
            "topLeft"
                | "topRight"
                | "bottomRight"
                | "bottomLeft"
                | "referenceWidth"
                | "referenceHeight"
        ) {
            warnings.push(format!(
                "{what}: `cornerPin` has unknown field `{k}` (ignored)"
            ));
        }
    }
    let corner = |key: &str| -> Result<[f64; 2], String> {
        let pair = map
            .get(key)
            .and_then(Value::as_array)
            .filter(|a| a.len() == 2)
            .ok_or_else(|| format!("{what}: `cornerPin.{key}` is not a pair"))?;
        let n = |v: &Value| {
            v.as_f64()
                .ok_or_else(|| format!("{what}: `cornerPin.{key}` is not a pair of numbers"))
        };
        Ok([n(&pair[0])?, n(&pair[1])?])
    };
    let reference = |key: &str| map.get(key).and_then(Value::as_f64).filter(|v| *v > 1e-6);
    Ok(CornerPin {
        top_left: corner("topLeft")?,
        top_right: corner("topRight")?,
        bottom_right: corner("bottomRight")?,
        bottom_left: corner("bottomLeft")?,
        reference: [reference("referenceWidth"), reference("referenceHeight")],
    })
}

fn parse_reference(v: &Value, what: &str) -> Result<Reference, String> {
    let n = |key: &str| {
        v.get(key)
            .and_then(Value::as_f64)
            .ok_or_else(|| format!("{what}: a reference has no `{key}`"))
    };
    let (width, height) = (n("width")?, n("height")?);
    if !(width > 0.0 && height > 0.0) {
        return Err(format!("{what}: a reference of no size"));
    }
    let anchor_x = v
        .get("anchorX")
        .and_then(Value::as_f64)
        .unwrap_or(width / 2.0);
    let anchor_y = v
        .get("anchorY")
        .and_then(Value::as_f64)
        .unwrap_or(height / 2.0);
    let flip_horizontal = v
        .get("flipHorizontal")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let flip_vertical = v
        .get("flipVertical")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Ok(Reference {
        x: n("x")?,
        y: n("y")?,
        width,
        height,
        rotation: n("rotation")?,
        anchor_x,
        anchor_y,
        flip_horizontal,
        flip_vertical,
    })
}

fn parse_binding_with_warnings(
    v: &Value,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Binding, String> {
    let map = v
        .as_object()
        .ok_or_else(|| format!("{what}: `transformParent` is not an object"))?;
    for k in map.keys() {
        if !matches!(
            k.as_str(),
            "parentItemId" | "parentReference" | "childLocalReference" | "childWorldReference"
        ) {
            warnings.push(format!(
                "{what}: `transformParent` has unknown field `{k}` (ignored)"
            ));
        }
    }
    let parent = match map.get("parentItemId") {
        None => None,
        Some(id) => Some(
            id.as_str()
                .filter(|id| !id.is_empty())
                .ok_or_else(|| format!("{what}: a parent's id is not a name"))?
                .to_owned(),
        ),
    };
    Ok(Binding {
        parent,
        parent_reference: map
            .get("parentReference")
            .map(|r| parse_reference(r, what))
            .transpose()?,
        child_local: parse_reference(map.get("childLocalReference").unwrap_or(&Value::Null), what)?,
        child_world: parse_reference(map.get("childWorldReference").unwrap_or(&Value::Null), what)?,
    })
}

fn binding(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<Binding>, ProjectError> {
    match map.get("transformParent") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => parse_binding_with_warnings(v, what, warnings)
            .map(Some)
            .map_err(refuse),
    }
}

fn transform(
    value: &Value,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<TransformProperties, ProjectError> {
    let what = format!("{what}'s transform");
    let map = object(value, &what)?;
    warn_unknown_keys(map, TRANSFORM_KEYS, &what, warnings);
    Ok(TransformProperties {
        x: number(map, "x", &what)?,
        y: number(map, "y", &what)?,
        width: number(map, "width", &what)?,
        height: number(map, "height", &what)?,
        anchor_x: number(map, "anchorX", &what)?,
        anchor_y: number(map, "anchorY", &what)?,
        rotation: number(map, "rotation", &what)?,
        flip_horizontal: flag(map, "flipHorizontal", &what)?.unwrap_or(false),
        flip_vertical: flag(map, "flipVertical", &what)?.unwrap_or(false),
        opacity: number(map, "opacity", &what)?,
        corner_radius: number(map, "cornerRadius", &what)?,
        aspect_ratio_locked: flag(map, "aspectRatioLocked", &what)?,
    })
}

fn vec3_or_default(
    map: &Map<String, Value>,
    key: &str,
    default: [f64; 3],
    what: &str,
) -> Result<[f64; 3], ProjectError> {
    match map.get(key).filter(|v| !v.is_null()) {
        None => Ok(default),
        Some(Value::Array(arr)) if arr.len() == 3 => Ok([
            arr[0]
                .as_f64()
                .ok_or_else(|| refuse(format!("{what}.{key}[0] is not a number")))?,
            arr[1]
                .as_f64()
                .ok_or_else(|| refuse(format!("{what}.{key}[1] is not a number")))?,
            arr[2]
                .as_f64()
                .ok_or_else(|| refuse(format!("{what}.{key}[2] is not a number")))?,
        ]),
        Some(v) => Err(refuse(format!("{what}.{key} is not [x, y, z]: {v}"))),
    }
}

fn parse_transform_3d(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Transform3D, ProjectError> {
    let Some(v) = map.get("transform3d").filter(|v| !v.is_null()) else {
        return Ok(Transform3D::default());
    };
    let twhat = format!("{what}'s transform3d");
    let obj = object(v, &twhat)?;
    warn_unknown_keys(
        obj,
        &[
            "position",
            "scale",
            "anchor",
            "rotation",
            "orientation",
            "is3d",
        ],
        &twhat,
        warnings,
    );
    Ok(Transform3D {
        position: vec3_or_default(obj, "position", [0.0, 0.0, 0.0], &twhat)?,
        scale: vec3_or_default(obj, "scale", [100.0, 100.0, 100.0], &twhat)?,
        anchor: vec3_or_default(obj, "anchor", [0.0, 0.0, 0.0], &twhat)?,
        rotation: vec3_or_default(obj, "rotation", [0.0, 0.0, 0.0], &twhat)?,
        orientation: vec3_or_default(obj, "orientation", [0.0, 0.0, 0.0], &twhat)?,
        is_3d: flag(obj, "is3d", &twhat)?.unwrap_or(true),
    })
}

fn parse_layer_styles(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Vec<LayerStyle>, ProjectError> {
    let Some(v) = map.get("layerStyles").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let arr = v
        .as_array()
        .ok_or_else(|| refuse(format!("{what}'s `layerStyles` is not a list")))?;
    let mut out = Vec::with_capacity(arr.len());
    for (idx, entry) in arr.iter().enumerate() {
        let swhat = format!("{what}'s layerStyles[{idx}]");
        let obj = object(entry, &swhat)?;
        warn_unknown_keys(
            obj,
            &[
                "id",
                "kind",
                "enabled",
                "color",
                "secondaryColor",
                "highlightColor",
                "shadowColor",
                "opacity",
                "angle",
                "distance",
                "spread",
                "choke",
                "size",
                "soften",
                "depth",
                "altitude",
                "position",
            ],
            &swhat,
            warnings,
        );
        let kind_str = string(obj, "kind", &swhat)?;
        let kind = LayerStyleKind::from_str_id(kind_str)
            .ok_or_else(|| refuse(format!("{swhat} has unknown kind `{kind_str}`")))?;
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map_or_else(|| format!("style-{idx}"), str::to_owned);
        let mut style = LayerStyle::with_defaults(id, kind);
        style.enabled = flag(obj, "enabled", &swhat)?.unwrap_or(true);
        if let Some(c) = obj
            .get("color")
            .and_then(Value::as_str)
            .and_then(hex_colour_alpha)
        {
            style.color = c;
        } else if let Some(c) = obj
            .get("highlightColor")
            .and_then(Value::as_str)
            .and_then(hex_colour_alpha)
        {
            style.color = c;
        }
        if let Some(c) = obj
            .get("secondaryColor")
            .or_else(|| obj.get("shadowColor"))
            .and_then(Value::as_str)
            .and_then(hex_colour_alpha)
        {
            style.secondary_color = c;
        }
        if let Some(v) = number(obj, "opacity", &swhat)? {
            style.opacity = v.clamp(0.0, 1.0);
        }
        if let Some(v) = number(obj, "angle", &swhat)? {
            style.angle_deg = v;
        }
        if let Some(v) = number(obj, "distance", &swhat)? {
            style.distance = v.max(0.0);
        }
        if let Some(v) = number(obj, "spread", &swhat)?.or(number(obj, "choke", &swhat)?) {
            style.spread_or_choke = v.clamp(0.0, 100.0);
        }
        if let Some(v) = number(obj, "size", &swhat)? {
            style.size = v.max(0.0);
        }
        if let Some(v) = number(obj, "soften", &swhat)? {
            style.soften = v.max(0.0);
        }
        if let Some(v) = number(obj, "depth", &swhat)? {
            style.depth = v.max(0.0);
        }
        if let Some(v) = number(obj, "altitude", &swhat)? {
            style.altitude_deg = v.clamp(0.0, 90.0);
        }
        if let Some(pos) = obj.get("position").and_then(Value::as_str) {
            style.stroke_position = match pos {
                "outside" => StrokePosition::Outside,
                "inside" => StrokePosition::Inside,
                "center" => StrokePosition::Center,
                other => return Err(refuse(format!("{swhat} has invalid position `{other}`"))),
            };
        }
        out.push(style);
    }
    Ok(out)
}

fn crop(
    value: &Value,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<CropSettings, ProjectError> {
    let what = format!("{what}'s crop");
    let map = object(value, &what)?;
    warn_unknown_keys(map, CROP_KEYS, &what, warnings);
    Ok(CropSettings {
        left: number(map, "left", &what)?,
        right: number(map, "right", &what)?,
        top: number(map, "top", &what)?,
        bottom: number(map, "bottom", &what)?,
        softness: number(map, "softness", &what)?,
        refit: flag(map, "refit", &what)?,
    })
}

fn live_preview(
    map: &Map<String, Value>,
    what: &str,
    allow_vertices: bool,
    allow_effects: bool,
    warnings: &mut Vec<String>,
) -> Result<LivePreview, ProjectError> {
    let Some(live) = map.get("livePreview").filter(|v| !v.is_null()) else {
        return Ok(LivePreview::default());
    };
    let what = format!("{what}'s livePreview");
    let live = object(live, &what)?;
    let allowed: &[&str] = match (allow_vertices, allow_effects) {
        (true, true) => &["transform", "pathVertices", "effects"],
        (true, false) => &["transform", "pathVertices"],
        (false, true) => &["transform", "effects"],
        (false, false) => &["transform"],
    };
    warn_unknown_keys(live, allowed, &what, warnings);
    let transform = match live.get("transform").filter(|v| !v.is_null()) {
        None => None,
        Some(t) => {
            let tw = format!("{what}.transform");
            let t = object(t, &tw)?;
            warn_unknown_keys(
                t,
                &[
                    "x",
                    "y",
                    "width",
                    "height",
                    "anchorX",
                    "anchorY",
                    "rotation",
                    "opacity",
                    "cornerRadius",
                    "aspectRatioLocked",
                ],
                &tw,
                warnings,
            );
            Some(TransformOverride {
                x: number(t, "x", &tw)?,
                y: number(t, "y", &tw)?,
                width: number(t, "width", &tw)?,
                height: number(t, "height", &tw)?,
                anchor_x: number(t, "anchorX", &tw)?,
                anchor_y: number(t, "anchorY", &tw)?,
                rotation: number(t, "rotation", &tw)?,
                opacity: number(t, "opacity", &tw)?,
                corner_radius: number(t, "cornerRadius", &tw)?,
                aspect_ratio_locked: flag(t, "aspectRatioLocked", &tw)?,
            })
        }
    };
    let path_vertices = if allow_vertices && live.get("pathVertices").is_some_and(|v| !v.is_null())
    {
        Some(parse_mask_vertices(live, &what, warnings)?)
    } else {
        None
    };
    let effects = if allow_effects && live.get("effects").is_some_and(|v| !v.is_null()) {
        Some(effects(live, &what, warnings)?)
    } else {
        None
    };
    Ok(LivePreview {
        transform,
        path_vertices,
        effects,
    })
}

fn effects(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Vec<Effect>, ProjectError> {
    let Some(list) = map.get("effects").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for entry in list
        .as_array()
        .ok_or_else(|| refuse(format!("{what}'s `effects` is not a list")))?
    {
        let e = object(entry, what)?;
        warn_unknown_keys(
            e,
            &["id", "enabled", "effect", "audioPulse"],
            what,
            warnings,
        );
        if flag(e, "enabled", what)? != Some(true) {
            continue;
        }
        if e.get("audioPulse").is_some_and(|v| !v.is_null()) {
            return Err(refuse(format!(
                "{what} has an effect driven by audio, which v2 does not draw yet"
            )));
        }
        let effect = object(
            e.get("effect")
                .ok_or_else(|| refuse(format!("{what} has an effect without `effect`")))?,
            what,
        )?;
        warn_unknown_keys(effect, &["type", "gpuEffectType", "params"], what, warnings);
        if string(effect, "type", what)? != "gpu-effect" {
            return Err(refuse(format!(
                "{what} has an effect that is not a GPU effect, which 0.1.11 does not draw"
            )));
        }
        let kind = string(effect, "gpuEffectType", what)?;
        if !EFFECTS.contains(&kind) {
            return Err(refuse(format!(
                "{what} has the effect `{kind}`, which v2 does not draw yet"
            )));
        }
        let mut params = BTreeMap::new();
        if let Some(p) = effect.get("params").filter(|v| !v.is_null()) {
            for (key, v) in object(p, what)? {
                let param = match v {
                    Value::Number(n) => Param::Number(n.as_f64().unwrap_or_default()),
                    Value::Bool(b) => Param::Bool(*b),
                    Value::String(t) => Param::Text(t.clone()),
                    Value::Null => continue,
                    v => {
                        return Err(refuse(format!(
                            "{what}'s effect `{kind}` has the parameter `{key}: {v}`, which v2 does not read"
                        )));
                    }
                };
                let fits = match (&param, key.as_str()) {
                    (Param::Bool(_), "wrap" | "preserveTransparency") => true,
                    (
                        Param::Text(_),
                        "layer" | "horizontalSource" | "verticalSource" | "channel",
                    ) => true,
                    (
                        Param::Number(_),
                        "wrap"
                        | "preserveTransparency"
                        | "layer"
                        | "horizontalSource"
                        | "verticalSource"
                        | "channel",
                    ) => false,
                    (
                        Param::Bool(_),
                        "invert" | "horizontal" | "vertical" | "invertMask" | "showMask"
                        | "animate" | "originalColors" | "inverted" | "matchSourceColor"
                        | "transparentBg" | "edgeDetect",
                    ) => true,
                    (
                        Param::Text(_),
                        "keyColor" | "shape" | "preset" | "customStops" | "lutName" | "lutSize"
                        | "lutData" | "skyColor" | "horizonColor" | "masterPoints" | "redPoints"
                        | "greenPoints" | "bluePoints" | "colorA" | "colorB" | "dotColor"
                        | "bgColor" | "direction" | "method" | "mode" | "palette" | "pattern"
                        | "charset" | "glowColor" | "colorBack" | "colorShadow" | "colorHighlight"
                        | "distortionShape" | "colorFront" | "grid" | "type" | "dotStyle" | "style"
                        | "charSet" | "customChars" | "font" | "textColor" | "inkColor"
                        | "paperColor" | "order" | "orientation",
                    ) => true,
                    (
                        Param::Number(_),
                        "invert" | "horizontal" | "vertical" | "invertMask" | "showMask"
                        | "animate" | "originalColors" | "inverted" | "matchSourceColor"
                        | "transparentBg" | "edgeDetect" | "keyColor" | "shape" | "preset"
                        | "customStops" | "lutName" | "lutSize" | "lutData" | "skyColor"
                        | "horizonColor" | "masterPoints" | "redPoints" | "greenPoints"
                        | "bluePoints" | "colorA" | "colorB" | "dotColor" | "bgColor" | "direction"
                        | "method" | "mode" | "palette" | "pattern" | "charset" | "glowColor"
                        | "colorBack" | "colorShadow" | "colorHighlight" | "distortionShape"
                        | "colorFront" | "grid" | "type" | "dotStyle" | "style" | "charSet"
                        | "customChars" | "font" | "textColor" | "inkColor" | "paperColor"
                        | "order" | "orientation",
                    ) => false,
                    (Param::Number(_), _) => true,
                    _ => false,
                };
                if !fits {
                    return Err(refuse(format!(
                        "{what}'s effect `{kind}` has the parameter `{key}: {v}`, which v2 does not read"
                    )));
                }
                params.insert(key.clone(), param);
            }
        }
        out.push(Effect {
            id: e
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            kind: kind.to_owned(),
            params,
        });
    }
    Ok(out)
}

fn kf_number(map: &Map<String, Value>, key: &str, what: &str) -> Result<Option<f64>, String> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .map(Some)
            .ok_or_else(|| format!("{what}: `{key}` is not a number")),
    }
}

fn kf_required(map: &Map<String, Value>, key: &str, what: &str) -> Result<f64, String> {
    kf_number(map, key, what)?.ok_or_else(|| format!("{what} has no `{key}`"))
}

fn kf_object<'a>(v: &'a Value, what: &str) -> Result<&'a Map<String, Value>, String> {
    v.as_object()
        .ok_or_else(|| format!("{what} is not an object"))
}

fn kf_list<'a>(map: &'a Map<String, Value>, key: &str, what: &str) -> Result<&'a [Value], String> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(l)) => Ok(l),
        Some(_) => Err(format!("{what}: `{key}` is not a list")),
    }
}

fn kf_warn_unknown(
    map: &Map<String, Value>,
    keys: &[&str],
    what: &str,
    warnings: &mut Vec<String>,
) {
    for k in map.keys() {
        if !keys.contains(&k.as_str()) {
            warnings.push(format!("{what} has unknown field `{k}` (ignored)"));
        }
    }
}

fn kf_easing(v: Option<&Value>, what: &str) -> Result<Easing, String> {
    Ok(match v.and_then(Value::as_str) {
        Some("linear") => Easing::Linear,
        Some("ease-in") => Easing::EaseIn,
        Some("ease-out") => Easing::EaseOut,
        Some("ease-in-out") => Easing::EaseInOut,
        Some("hold") => Easing::Hold,
        Some("cubic-bezier") => Easing::CubicBezier,
        Some("spring") => Easing::Spring,
        _ => {
            return Err(format!(
                "{what} has the easing {v:?}, which v2 does not know"
            ));
        }
    })
}

fn kf_easing_config(
    v: Option<&Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<EasingConfig>, String> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let what = format!("{what}'s easing config");
    let map = kf_object(v, &what)?;
    kf_warn_unknown(map, &["type", "bezier", "spring"], &what, warnings);
    let bezier = match map.get("bezier").filter(|v| !v.is_null()) {
        Some(b) => {
            let b = kf_object(b, &what)?;
            Some(Bezier {
                x1: kf_required(b, "x1", &what)?,
                y1: kf_required(b, "y1", &what)?,
                x2: kf_required(b, "x2", &what)?,
                y2: kf_required(b, "y2", &what)?,
            })
        }
        None => None,
    };
    let spring = match map.get("spring").filter(|v| !v.is_null()) {
        Some(s) => {
            let s = kf_object(s, &what)?;
            Some(sanitize_spring_params(Spring {
                tension: kf_required(s, "tension", &what)?,
                friction: kf_required(s, "friction", &what)?,
                mass: kf_required(s, "mass", &what)?,
            }))
        }
        None => None,
    };
    Ok(Some(EasingConfig {
        kind: kf_easing(map.get("type"), &what)?,
        bezier,
        spring,
    }))
}

fn kf_pair(v: Option<&Value>, what: &str) -> Result<Option<[f64; 2]>, String> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    if let Some(arr) = v.as_array().filter(|a| a.len() == 2) {
        let x = arr[0]
            .as_f64()
            .ok_or_else(|| format!("{what}: pair[0] is not a number"))?;
        let y = arr[1]
            .as_f64()
            .ok_or_else(|| format!("{what}: pair[1] is not a number"))?;
        return Ok(Some([x, y]));
    }
    let m = kf_object(v, what)?;
    Ok(Some([
        kf_required(m, "x", what)?,
        kf_required(m, "y", what)?,
    ]))
}

fn kf_temporal(
    v: Option<&Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<TemporalHandle>, String> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let m = kf_object(v, what)?;
    kf_warn_unknown(m, &["speed", "influence"], what, warnings);
    Ok(Some(TemporalHandle {
        speed: kf_number(m, "speed", what)?,
        influence: kf_number(m, "influence", what)?,
    }))
}

fn parse_scalar_kf_with_warnings(
    v: &Value,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<UnifiedKeyframe, String> {
    let k = kf_object(v, what)?;
    kf_warn_unknown(
        k,
        &["id", "frame", "value", "easing", "easingConfig", "source"],
        what,
        warnings,
    );
    Ok(UnifiedKeyframe::scalar(
        kf_required(k, "frame", what)?,
        kf_required(k, "value", what)?,
        kf_easing(k.get("easing"), what)?,
        kf_easing_config(k.get("easingConfig"), what, warnings)?,
    ))
}

fn parse_property_value(
    kind: PropertyKind,
    v: Option<&Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<PropertyValue, String> {
    let val = v
        .filter(|x| !x.is_null())
        .ok_or_else(|| format!("{what}: a keyframe has no value"))?;
    match kind {
        PropertyKind::Text => val
            .as_str()
            .map(|t| PropertyValue::Text(t.to_owned()))
            .ok_or_else(|| format!("{what}: expected a string value, got {val}")),
        PropertyKind::Scalar => val
            .as_f64()
            .map(PropertyValue::Scalar)
            .ok_or_else(|| format!("{what}: expected scalar number value, got {val}")),
        PropertyKind::Vec2 => kf_pair(Some(val), what)?
            .map(PropertyValue::Vec2)
            .ok_or_else(|| format!("{what}: expected vec2 value")),
        PropertyKind::Vec3 => {
            let arr = val
                .as_array()
                .filter(|a| a.len() == 3)
                .ok_or_else(|| format!("{what}: expected [x, y, z] array"))?;
            Ok(PropertyValue::Vec3([
                arr[0].as_f64().ok_or_else(|| format!("{what}: vec3[0]"))?,
                arr[1].as_f64().ok_or_else(|| format!("{what}: vec3[1]"))?,
                arr[2].as_f64().ok_or_else(|| format!("{what}: vec3[2]"))?,
            ]))
        }
        PropertyKind::ColorRgba => {
            if let Some(s) = val.as_str() {
                let c =
                    hex_colour_alpha(s).ok_or_else(|| format!("{what}: invalid hex color {s}"))?;
                Ok(PropertyValue::ColorRgba([
                    f32::from(c[0]) / 255.0,
                    f32::from(c[1]) / 255.0,
                    f32::from(c[2]) / 255.0,
                    f32::from(c[3]) / 255.0,
                ]))
            } else if let Some(arr) = val.as_array().filter(|a| a.len() == 4) {
                Ok(PropertyValue::ColorRgba([
                    arr[0].as_f64().ok_or_else(|| format!("{what}: color[0]"))? as f32,
                    arr[1].as_f64().ok_or_else(|| format!("{what}: color[1]"))? as f32,
                    arr[2].as_f64().ok_or_else(|| format!("{what}: color[2]"))? as f32,
                    arr[3].as_f64().ok_or_else(|| format!("{what}: color[3]"))? as f32,
                ]))
            } else {
                Err(format!("{what}: expected ColorRgba string or [r,g,b,a]"))
            }
        }
        PropertyKind::Path => {
            let arr = val
                .as_array()
                .ok_or_else(|| format!("{what}: expected path vertices list"))?;
            let verts = parse_vertex_list(arr, what, warnings).map_err(|e| e.0)?;
            Ok(PropertyValue::Path(verts))
        }
        PropertyKind::Bool => val
            .as_bool()
            .map(PropertyValue::Bool)
            .ok_or_else(|| format!("{what}: expected bool value")),
        PropertyKind::Enum => val
            .as_str()
            .map(|s| PropertyValue::Enum(s.to_owned()))
            .ok_or_else(|| format!("{what}: expected enum string value")),
    }
}

fn kf_enabled(map: &Map<String, Value>, what: &str) -> Result<bool, String> {
    map.get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("{what}: a link or an expression has no `enabled`"))
}

fn resolve_linkable_id(
    name: &str,
    enabled: bool,
    what: &str,
) -> Result<Option<PropertyId>, String> {
    if let Some(id) = PropertyRegistry::parse_id(name) {
        if PropertyRegistry::is_evaluated_transform_linkable(&id) {
            return Ok(Some(id));
        }
        if PropertyRegistry::is_shape_property(name) && enabled {
            return Err(format!(
                "{what} link or express a shape's `{name}`, which v2 does not evaluate yet"
            ));
        }
        return Ok(None);
    }
    Err(format!(
        "{what} name the property `{name}`, which v2 does not know"
    ))
}

fn parse_link(v: &Value, what: &str, warnings: &mut Vec<String>) -> Result<Option<Link>, String> {
    let map = kf_object(v, what)?;
    kf_warn_unknown(
        map,
        &[
            "type",
            "targetProperty",
            "sourceItemId",
            "sourceProperty",
            "enabled",
            "timeOffsetFrames",
        ],
        what,
        warnings,
    );
    let on = kf_enabled(map, what)?;
    let name = |key: &str| map.get(key).and_then(Value::as_str).unwrap_or_default();
    let target = resolve_linkable_id(name("targetProperty"), on, what)?;
    let source = resolve_linkable_id(name("sourceProperty"), on, what)?;
    let source_item = map
        .get("sourceItemId")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{what}: a link has no `sourceItemId`"))?;
    Ok(target.map(|target| Link {
        target,
        source_item: source_item.to_owned(),
        source,
        enabled: on,
        offset: kf_required(map, "timeOffsetFrames", what).unwrap_or(0.0),
    }))
}

fn parse_expression(
    v: &Value,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<Expression>, String> {
    let map = kf_object(v, what)?;
    kf_warn_unknown(
        map,
        &["type", "targetProperty", "source", "enabled", "language"],
        what,
        warnings,
    );
    if map.get("type").and_then(Value::as_str) != Some("expression") {
        return Err(format!("{what}: an expression of an unknown type"));
    }
    let on = kf_enabled(map, what)?;
    let source = map
        .get("source")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{what}: an expression has no `source`"))?;
    let name = map
        .get("targetProperty")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match map.get("language") {
        None | Some(Value::Null) => return parse_legacy_expression(source, name, on, what),
        Some(Value::String(language)) if language == EXPRESSION_LANGUAGE_AE => {}
        Some(other) => {
            return Err(format!(
                "{what}: an expression in the language {other}, which v2 does not know"
            ));
        }
    }
    let target = PropertyRegistry::parse_id(name)
        .ok_or_else(|| format!("{what} name the property `{name}`, which v2 does not know"))?;
    if !expressible(&target) {
        warnings.push(format!(
            "{what} express `{name}`, a property v2 does not evaluate expressions on yet; the expression is dropped"
        ));
        return Ok(None);
    }
    // A syntax error is kept with the expression: the editor shows it and the property falls
    // back to its value before the expression.
    Ok(Some(Expression::new(target, source, on)))
}

/// The `language` of an After Effects expression; an expression without one is in the 0.1.11
/// language (`expression::legacy`).
pub const EXPRESSION_LANGUAGE_AE: &str = "ae";

/// An expression in the 0.1.11 language, read as v2 read it before After Effects expressions:
/// only evaluated transform targets, and no reads of shape properties.
fn parse_legacy_expression(
    source: &str,
    name: &str,
    on: bool,
    what: &str,
) -> Result<Option<Expression>, String> {
    if on {
        for (_, read) in crate::expression::legacy::referenced_properties(source) {
            if PropertyRegistry::is_shape_property(&read) {
                return Err(format!(
                    "{what} read a shape's `{read}` in an expression, which v2 does not evaluate yet"
                ));
            }
        }
    }
    let target = resolve_linkable_id(name, on, what)?;
    Ok(target.map(|target| Expression::legacy(target, source, on)))
}

/// Properties whose expressions v2 evaluates: transforms, text and shape content, effect
/// parameters and Expression Controls.
pub(crate) fn expressible(target: &PropertyId) -> bool {
    PropertyRegistry::is_evaluated_transform_linkable(target)
        || crate::compose::is_text_property(target)
        || crate::compose::is_shape_property(target)
        || matches!(
            target,
            PropertyId::Effect { .. } | PropertyId::ExpressionControl { .. }
        )
}

fn parse_control(
    v: &Value,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<crate::graph::Control, String> {
    let map = kf_object(v, what)?;
    kf_warn_unknown(map, &["id", "name", "kind", "value"], what, warnings);
    let id = map
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty() && !id.contains(':'))
        .ok_or_else(|| format!("{what}: an Expression Control has no usable `id`"))?;
    let kind_key = map.get("kind").and_then(Value::as_str).unwrap_or_default();
    let kind =
        editor_types::property::ExpressionControlKind::from_key(kind_key).ok_or_else(|| {
            format!("{what}: the Expression Control `{id}` has the unknown kind `{kind_key}`")
        })?;
    let value = parse_property_value(
        kind.value_kind(),
        map.get("value"),
        &format!("{what}: the Expression Control `{id}`"),
        warnings,
    )?;
    Ok(crate::graph::Control {
        id: id.to_owned(),
        name: map
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(id)
            .to_owned(),
        kind,
        value,
    })
}

fn control_to_value(c: &crate::graph::Control) -> Value {
    json!({
        "id": c.id,
        "name": c.name,
        "kind": c.kind.key(),
        "value": control_value_json(&c.value),
    })
}

/// Control values as project JSON writes them: colours as `[r, g, b, a]`, points as lists.
fn control_value_json(v: &PropertyValue) -> Value {
    match v {
        PropertyValue::Vec2([x, y]) => json!([x, y]),
        other => property_value_to_value(other),
    }
}

fn parse_item_keyframes_with_warnings(
    v: &Value,
    warnings: &mut Vec<String>,
) -> Result<(String, ItemKeyframes), String> {
    let map = kf_object(v, "a keyframes entry")?;
    let id = map
        .get("itemId")
        .and_then(Value::as_str)
        .ok_or("a keyframes entry has no `itemId`")?
        .to_owned();
    let what = format!("the keyframes of `{id}`");
    for legacy_key in [
        "properties",
        "vectorProperties",
        "separatedVectorProperties",
        "propertyLinks",
    ] {
        if map.contains_key(legacy_key) {
            return Err(format!(
                "{what} uses legacy v15 `{legacy_key}`; schema 2.1 requires unified `lanes`/`links`"
            ));
        }
    }
    kf_warn_unknown(
        map,
        &[
            "itemId",
            "animationVersion",
            "lanes",
            "links",
            "expressions",
            "controls",
        ],
        &what,
        warnings,
    );
    let mut out = ItemKeyframes::default();
    for entry in kf_list(map, "controls", &what)? {
        let control = parse_control(entry, &what, warnings)?;
        if out.controls.iter().any(|c| c.id == control.id) {
            return Err(format!(
                "{what} has two Expression Controls `{}`",
                control.id
            ));
        }
        out.controls.push(control);
    }
    for entry in kf_list(map, "links", &what)? {
        out.links.extend(parse_link(entry, &what, warnings)?);
    }
    for entry in kf_list(map, "expressions", &what)? {
        match kf_object(entry, &what)?.get("type").and_then(Value::as_str) {
            Some("link") => out.links.extend(parse_link(entry, &what, warnings)?),
            _ => out
                .expressions
                .extend(parse_expression(entry, &what, warnings)?),
        }
    }
    for lane in kf_list(map, "lanes", &what)? {
        let lane = kf_object(lane, &what)?;
        kf_warn_unknown(lane, &["property", "keyframes"], &what, warnings);
        let name = lane
            .get("property")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let prop_id = PropertyRegistry::parse_id(name)
            .ok_or_else(|| format!("{what} animate `{name}`, which v2 does not draw yet"))?;
        let kind = prop_id.kind();
        let mut keyframes = Vec::new();
        for k in kf_list(lane, "keyframes", &what)? {
            keyframes.push(parse_keyframe(k, kind, &what, warnings)?);
        }
        out.lanes.push(KeyframeLane {
            property: prop_id,
            keyframes,
        });
    }
    Ok((id, out))
}

fn parse_keyframe(
    k: &Value,
    kind: PropertyKind,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<UnifiedKeyframe, String> {
    let ko = kf_object(k, what)?;
    kf_warn_unknown(
        ko,
        &[
            "id",
            "frame",
            "value",
            "easing",
            "easingConfig",
            "temporalEase",
            "spatial",
            "source",
        ],
        what,
        warnings,
    );
    let ease = match ko.get("temporalEase").filter(|v| !v.is_null()) {
        Some(t) => {
            let t = kf_object(t, what)?;
            kf_warn_unknown(t, &["in", "out"], what, warnings);
            (
                kf_temporal(t.get("in"), what, warnings)?,
                kf_temporal(t.get("out"), what, warnings)?,
            )
        }
        None => (None, None),
    };
    let spatial = match ko.get("spatial").filter(|v| !v.is_null()) {
        Some(s) => {
            let s = kf_object(s, what)?;
            kf_warn_unknown(
                s,
                &["inTangent", "outTangent", "continuous"],
                what,
                warnings,
            );
            Some(Spatial {
                in_tangent: kf_pair(s.get("inTangent"), what)?,
                out_tangent: kf_pair(s.get("outTangent"), what)?,
            })
        }
        None => None,
    };
    Ok(UnifiedKeyframe {
        frame: kf_required(ko, "frame", what)?,
        value: parse_property_value(kind, ko.get("value"), what, warnings)?,
        easing: kf_easing(ko.get("easing"), what)?,
        config: kf_easing_config(ko.get("easingConfig"), what, warnings)?,
        ease_in: ease.0,
        ease_out: ease.1,
        spatial,
    })
}

/// A strip's `pan`, `outputBusId`, `sends` and `automation` (the mixer fields of tracks and buses).
fn routing(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Routing, ProjectError> {
    let pan = number(map, "pan", what)?.unwrap_or(0.0);
    if !pan.is_finite() {
        return Err(refuse(format!("{what} has pan {pan}")));
    }
    let output = match map.get("outputBusId") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) => Some(id.clone()),
        Some(v) => return Err(refuse(format!("{what} has `outputBusId: {v}`"))),
    };
    let mut sends = Vec::new();
    if let Some(list) = map.get("sends").filter(|v| !v.is_null()) {
        let list = list
            .as_array()
            .ok_or_else(|| refuse(format!("{what}'s `sends` is not a list")))?;
        for entry in list {
            let send = object(entry, what)?;
            warn_unknown_keys(send, &["busId", "levelDb", "preFader"], what, warnings);
            let level_db = number(send, "levelDb", what)?.unwrap_or(0.0);
            if !level_db.is_finite() {
                return Err(refuse(format!("{what} has a send at {level_db} dB")));
            }
            sends.push(AudioSend {
                bus_id: string(send, "busId", what)?.to_string(),
                level_db,
                pre_fader: flag(send, "preFader", what)?.unwrap_or(false),
            });
        }
    }
    let mut automation = Automation::default();
    if let Some(lanes) = map.get("automation").filter(|v| !v.is_null()) {
        let lanes = object(lanes, what)?;
        warn_unknown_keys(lanes, &["volume", "pan"], what, warnings);
        for (key, lane) in [
            ("volume", &mut automation.volume),
            ("pan", &mut automation.pan),
        ] {
            let lane_what = format!("{what}'s {key} automation");
            for k in kf_list(lanes, key, &lane_what).map_err(refuse)? {
                lane.push(
                    parse_keyframe(k, PropertyKind::Scalar, &lane_what, warnings)
                        .map_err(refuse)?,
                );
            }
            lane.sort_by(|a, b| a.frame.total_cmp(&b.frame));
        }
    }
    Ok(Routing {
        pan,
        output,
        sends,
        automation,
    })
}

fn audio_bus(value: &Value, warnings: &mut Vec<String>) -> Result<AudioBus, ProjectError> {
    let map = object(value, "an audio bus")?;
    let id = string(map, "id", "an audio bus")?.to_string();
    let what = format!("the audio bus `{id}`");
    warn_unknown_keys(map, AUDIO_BUS_KEYS, &what, warnings);
    let volume = number(map, "volume", &what)?.unwrap_or(0.0);
    if !volume.is_finite() {
        return Err(refuse(format!("{what} has volume {volume}")));
    }
    Ok(AudioBus {
        name: map
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(&id)
            .to_string(),
        volume,
        muted: flag(map, "muted", &what)?.unwrap_or(false),
        routing: routing(map, &what, warnings)?,
        id,
    })
}

/// `audioChannelMap`: the one (mono) or two (stereo) source channels an item plays, 0-based.
fn channel_map(map: &Map<String, Value>, what: &str) -> Result<Option<Vec<u16>>, ProjectError> {
    let Some(v) = map.get("audioChannelMap").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let list = v
        .as_array()
        .filter(|l| matches!(l.len(), 1 | 2))
        .ok_or_else(|| {
            refuse(format!(
                "{what}'s `audioChannelMap` is not a list of one or two channels"
            ))
        })?;
    list.iter()
        .map(|c| {
            c.as_u64()
                .filter(|&c| c < 64)
                .map(|c| c as u16)
                .ok_or_else(|| refuse(format!("{what} maps the channel {c}, not one of 0 to 63")))
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

fn routing_into(m: &mut Map<String, Value>, r: &Routing) {
    if r.pan != 0.0 {
        m.insert("pan".into(), json!(r.pan));
    }
    if let Some(out) = &r.output {
        m.insert("outputBusId".into(), Value::String(out.clone()));
    }
    if !r.sends.is_empty() {
        let sends: Vec<Value> = r
            .sends
            .iter()
            .map(|s| json!({ "busId": s.bus_id, "levelDb": s.level_db, "preFader": s.pre_fader }))
            .collect();
        m.insert("sends".into(), Value::Array(sends));
    }
    if !r.automation.is_empty() {
        let lane = |l: &[UnifiedKeyframe]| Value::Array(l.iter().map(keyframe_to_value).collect());
        m.insert(
            "automation".into(),
            json!({ "volume": lane(&r.automation.volume), "pan": lane(&r.automation.pan) }),
        );
    }
}

fn audio_bus_to_value(b: &AudioBus) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), Value::String(b.id.clone()));
    m.insert("name".into(), Value::String(b.name.clone()));
    m.insert("volume".into(), json!(b.volume));
    m.insert("muted".into(), Value::Bool(b.muted));
    routing_into(&mut m, &b.routing);
    Value::Object(m)
}

fn motion_transform_property(name: &str) -> Option<PropertyId> {
    let id = PropertyRegistry::parse_id(name)?;
    id.is_transform_scalar().then_some(id)
}

fn parse_motion_layers_with_warnings(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Vec<MotionAnimationLayer>, String> {
    let Some(v) = map.get("motionLayers").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let list = v
        .as_array()
        .ok_or_else(|| format!("{what}'s `motionLayers` is not a list"))?;
    let mut out = Vec::with_capacity(list.len());
    for entry in list {
        let lw = format!("{what}'s motion layer");
        let layer = kf_object(entry, &lw)?;
        kf_warn_unknown(
            layer,
            &[
                "id",
                "name",
                "enabled",
                "source",
                "sourcePresetId",
                "tracks",
            ],
            &lw,
            warnings,
        );
        let enabled = kf_enabled(layer, &lw)?;
        let tracks_val = layer
            .get("tracks")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("{lw} has no `tracks` list"))?;
        let mut tracks = Vec::with_capacity(tracks_val.len());
        for tv in tracks_val {
            let tw = format!("{lw}'s track");
            let t = kf_object(tv, &tw)?;
            kf_warn_unknown(t, &["property", "blend", "keyframes"], &tw, warnings);
            let prop_name = t
                .get("property")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let property = motion_transform_property(prop_name).ok_or_else(|| {
                format!("{tw} animates `{prop_name}`, which v2 does not draw yet")
            })?;
            let blend = match t.get("blend").and_then(Value::as_str) {
                Some("add") => MotionLayerBlendMode::Add,
                Some("multiply") => MotionLayerBlendMode::Multiply,
                other => return Err(format!("{tw} has unknown blend mode {other:?}")),
            };
            let kfs_val = t
                .get("keyframes")
                .and_then(Value::as_array)
                .ok_or_else(|| format!("{tw} has no `keyframes` list"))?;
            let mut keyframes = Vec::with_capacity(kfs_val.len());
            for kv in kfs_val {
                keyframes.push(parse_scalar_kf_with_warnings(kv, &tw, warnings)?);
            }
            tracks.push(MotionLayerTrack {
                property,
                blend,
                keyframes,
            });
        }
        out.push(MotionAnimationLayer { enabled, tracks });
    }
    Ok(out)
}

fn parse_motion_modifiers_with_warnings(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Vec<MotionModifier>, String> {
    let Some(v) = map.get("motionModifiers").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let list = v
        .as_array()
        .ok_or_else(|| format!("{what}'s `motionModifiers` is not a list"))?;
    let mut out = Vec::with_capacity(list.len());
    for entry in list {
        let mw = format!("{what}'s motion modifier");
        let m = kf_object(entry, &mw)?;
        kf_warn_unknown(
            m,
            &[
                "version",
                "id",
                "type",
                "enabled",
                "amplitude",
                "frequency",
                "phaseFrames",
                "seed",
                "channelGains",
            ],
            &mw,
            warnings,
        );
        let kind = match m.get("type").and_then(Value::as_str) {
            Some("float-drift") => MotionModifierKind::FloatDrift,
            Some("breath-pulse") => MotionModifierKind::BreathPulse,
            Some("micro-shake") => MotionModifierKind::MicroShake,
            Some("sway") => MotionModifierKind::Sway,
            Some("spin") => MotionModifierKind::Spin,
            other => {
                return Err(format!(
                    "{mw} has type {other:?}, which v2 does not draw yet"
                ));
            }
        };
        let channel_gains = match m.get("channelGains").filter(|v| !v.is_null()) {
            None => MotionModifierChannelGains::default(),
            Some(cg) => {
                let cgw = format!("{mw}'s channelGains");
                let cgm = kf_object(cg, &cgw)?;
                kf_warn_unknown(
                    cgm,
                    &["x", "y", "width", "height", "rotation", "opacity"],
                    &cgw,
                    warnings,
                );
                MotionModifierChannelGains {
                    x: kf_number(cgm, "x", &cgw)?,
                    y: kf_number(cgm, "y", &cgw)?,
                    width: kf_number(cgm, "width", &cgw)?,
                    height: kf_number(cgm, "height", &cgw)?,
                    rotation: kf_number(cgm, "rotation", &cgw)?,
                    opacity: kf_number(cgm, "opacity", &cgw)?,
                }
            }
        };
        out.push(MotionModifier {
            kind,
            enabled: m
                .get("enabled")
                .and_then(Value::as_bool)
                .ok_or_else(|| format!("{mw} has no `enabled` boolean"))?,
            amplitude: kf_required(m, "amplitude", &mw)?,
            frequency: kf_required(m, "frequency", &mw)?,
            phase_frames: kf_required(m, "phaseFrames", &mw)?,
            seed: kf_required(m, "seed", &mw)?,
            channel_gains,
        });
    }
    Ok(out)
}

fn opt_bool_m(map: &Map<String, Value>, k: &str) -> Option<bool> {
    map.get(k).and_then(Value::as_bool)
}

fn opt_f64_m(map: &Map<String, Value>, k: &str) -> Option<f64> {
    map.get(k).and_then(Value::as_f64).filter(|v| v.is_finite())
}

fn opt_str_m<'a>(map: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    map.get(k).and_then(Value::as_str)
}

fn opt_slope(map: &Map<String, Value>, k: &str, default: u8) -> u8 {
    match opt_f64_m(map, k).map(|v| v.round() as i64) {
        Some(6) => 6,
        Some(12) => 12,
        Some(18) => 18,
        Some(24) => 24,
        _ => default,
    }
}

fn lower_first(suffix: &str) -> String {
    let mut chars = suffix.chars();
    match chars.next() {
        Some(c) => format!("{}{}", c.to_ascii_lowercase(), chars.as_str()),
        None => String::new(),
    }
}

fn audio_eq_from_value(value: &Value) -> Option<AudioEqSettings> {
    let map = value.as_object()?;
    Some(audio_eq_from_prefixed_map(map, ""))
}

fn audio_eq_from_item_map(map: &Map<String, Value>) -> Option<AudioEqSettings> {
    if !map
        .iter()
        .any(|(k, v)| k.starts_with("audioEq") && !v.is_null())
    {
        return None;
    }
    Some(audio_eq_from_prefixed_map(map, "audioEq"))
}

fn audio_eq_from_prefixed_map(map: &Map<String, Value>, prefix: &str) -> AudioEqSettings {
    let mut s = AudioEqSettings::default();
    let key = |name: &str| -> String {
        if prefix.is_empty() {
            lower_first(name)
        } else {
            format!("{prefix}{name}")
        }
    };
    if let Some(v) = opt_bool_m(map, &key("Enabled")) {
        s.enabled = v;
    }
    if let Some(v) = opt_f64_m(map, &key("OutputGainDb")) {
        s.output_gain_db = v;
    }
    if let Some(v) = opt_bool_m(map, &key("Band1Enabled")) {
        s.band1_enabled = v;
    }
    if let Some(v) = opt_str_m(map, &key("Band1Type")) {
        s.band1_type = EqBandType::parse(v, EqBandType::HighPass);
    }
    if let Some(v) = opt_f64_m(map, &key("Band1FrequencyHz")) {
        s.band1_freq_hz = v;
    }
    if let Some(v) = opt_f64_m(map, &key("Band1GainDb")) {
        s.band1_gain_db = v;
    }
    if let Some(v) = opt_f64_m(map, &key("Band1Q")) {
        s.band1_q = v;
    }
    s.band1_slope_db = opt_slope(map, &key("Band1SlopeDbPerOct"), s.band1_slope_db);
    if let Some(v) = opt_bool_m(map, &key("LowCutEnabled")) {
        s.low_cut_enabled = v;
    }
    if let Some(v) = opt_f64_m(map, &key("LowCutFrequencyHz")) {
        s.low_cut_freq_hz = v;
    }
    s.low_cut_slope_db = opt_slope(map, &key("LowCutSlopeDbPerOct"), s.low_cut_slope_db);
    if let Some(v) = opt_bool_m(map, &key("LowEnabled")) {
        s.low_enabled = v;
    }
    if let Some(v) = opt_str_m(map, &key("LowType")) {
        s.low_type = EqBandType::parse(v, EqBandType::LowShelf);
    }
    if let Some(v) = opt_f64_m(map, &key("LowGainDb")) {
        s.low_gain_db = v;
    }
    if let Some(v) = opt_f64_m(map, &key("LowFrequencyHz")) {
        s.low_freq_hz = v;
    }
    if let Some(v) = opt_f64_m(map, &key("LowQ")) {
        s.low_q = v;
    }
    if let Some(v) = opt_bool_m(map, &key("LowMidEnabled")) {
        s.low_mid_enabled = v;
    }
    if let Some(v) = opt_str_m(map, &key("LowMidType")) {
        s.low_mid_type = EqBandType::parse(v, EqBandType::Peaking);
    }
    if let Some(v) = opt_f64_m(map, &key("LowMidGainDb")) {
        s.low_mid_gain_db = v;
    }
    if let Some(v) = opt_f64_m(map, &key("LowMidFrequencyHz")) {
        s.low_mid_freq_hz = v;
    }
    if let Some(v) = opt_f64_m(map, &key("LowMidQ")) {
        s.low_mid_q = v;
    }
    if let Some(v) = opt_f64_m(map, &key("MidGainDb")) {
        s.mid_gain_db = v;
    }
    if let Some(v) = opt_bool_m(map, &key("HighMidEnabled")) {
        s.high_mid_enabled = v;
    }
    if let Some(v) = opt_str_m(map, &key("HighMidType")) {
        s.high_mid_type = EqBandType::parse(v, EqBandType::Peaking);
    }
    if let Some(v) = opt_f64_m(map, &key("HighMidGainDb")) {
        s.high_mid_gain_db = v;
    }
    if let Some(v) = opt_f64_m(map, &key("HighMidFrequencyHz")) {
        s.high_mid_freq_hz = v;
    }
    if let Some(v) = opt_f64_m(map, &key("HighMidQ")) {
        s.high_mid_q = v;
    }
    if let Some(v) = opt_bool_m(map, &key("HighEnabled")) {
        s.high_enabled = v;
    }
    if let Some(v) = opt_str_m(map, &key("HighType")) {
        s.high_type = EqBandType::parse(v, EqBandType::HighShelf);
    }
    if let Some(v) = opt_f64_m(map, &key("HighGainDb")) {
        s.high_gain_db = v;
    }
    if let Some(v) = opt_f64_m(map, &key("HighFrequencyHz")) {
        s.high_freq_hz = v;
    }
    if let Some(v) = opt_f64_m(map, &key("HighQ")) {
        s.high_q = v;
    }
    if let Some(v) = opt_bool_m(map, &key("Band6Enabled")) {
        s.band6_enabled = v;
    }
    if let Some(v) = opt_str_m(map, &key("Band6Type")) {
        s.band6_type = EqBandType::parse(v, EqBandType::LowPass);
    }
    if let Some(v) = opt_f64_m(map, &key("Band6FrequencyHz")) {
        s.band6_freq_hz = v;
    }
    if let Some(v) = opt_f64_m(map, &key("Band6GainDb")) {
        s.band6_gain_db = v;
    }
    if let Some(v) = opt_f64_m(map, &key("Band6Q")) {
        s.band6_q = v;
    }
    s.band6_slope_db = opt_slope(map, &key("Band6SlopeDbPerOct"), s.band6_slope_db);
    if let Some(v) = opt_bool_m(map, &key("HighCutEnabled")) {
        s.high_cut_enabled = v;
    }
    if let Some(v) = opt_f64_m(map, &key("HighCutFrequencyHz")) {
        s.high_cut_freq_hz = v;
    }
    s.high_cut_slope_db = opt_slope(map, &key("HighCutSlopeDbPerOct"), s.high_cut_slope_db);
    if !prefix.is_empty() && opt_bool_m(map, &key("Enabled")).is_none() {
        s.enabled = s.has_non_flat_bands();
    }
    s
}

fn audio_ducking_from_value(value: &Value) -> Option<AudioDuckingSettings> {
    let map = value.as_object()?;
    let mut s = AudioDuckingSettings {
        enabled: opt_bool_m(map, "enabled").unwrap_or(true),
        ..AudioDuckingSettings::default()
    };
    if let Some(v) = opt_f64_m(map, "targetGainDb").or_else(|| opt_f64_m(map, "amountDb")) {
        s.target_gain_db = v.clamp(-60.0, 0.0);
    }
    if let Some(v) = opt_f64_m(map, "thresholdDb") {
        s.threshold_db = v.clamp(-80.0, 0.0);
    }
    if let Some(v) = opt_f64_m(map, "attackMs") {
        s.attack_ms = v.clamp(1.0, 2000.0);
    }
    if let Some(v) = opt_f64_m(map, "releaseMs") {
        s.release_ms = v.clamp(5.0, 5000.0);
    }
    if let Some(arr) = map.get("triggerTrackIds").and_then(Value::as_array) {
        s.trigger_track_ids = arr
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
    }
    Some(s)
}

fn parse_text_motion_effect(
    value: &Value,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<TextMotionEffect, String> {
    let map = value
        .as_object()
        .ok_or_else(|| format!("{what}: textMotion slot is not an object"))?;
    const KEYS: &[&str] = &[
        "presetId",
        "durationFrames",
        "staggerFrames",
        "intensity",
        "order",
        "easing",
        "seed",
        "unit",
        "offsetFrames",
    ];
    for k in map.keys() {
        if !KEYS.contains(&k.as_str()) {
            warnings.push(format!(
                "{what}: textMotion slot has unknown field `{k}` (ignored)"
            ));
        }
    }
    let preset_str = map
        .get("presetId")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{what}: textMotion slot missing `presetId`"))?;
    let preset_id = TextMotionPresetId::parse(preset_str)
        .ok_or_else(|| format!("{what}: unknown textMotion preset `{preset_str}`"))?;
    let num = |k: &str, default: f64| -> Result<f64, String> {
        match map.get(k) {
            None | Some(Value::Null) => Ok(default),
            Some(v) => v
                .as_f64()
                .ok_or_else(|| format!("{what}: textMotion `{k}` is not a number")),
        }
    };
    let order = match map.get("order") {
        None | Some(Value::Null) => TextMotionOrder::Forward,
        Some(v) => match v.as_str() {
            Some("forward") => TextMotionOrder::Forward,
            Some("backward") => TextMotionOrder::Backward,
            Some("center") => TextMotionOrder::Center,
            Some("random") => TextMotionOrder::Random,
            _ => return Err(format!("{what}: textMotion has unknown `order: {v}`")),
        },
    };
    let easing = match map.get("easing") {
        None | Some(Value::Null) => TextMotionEasing::EaseOut,
        Some(v) => match v.as_str() {
            Some("linear") => TextMotionEasing::Linear,
            Some("ease-in") => TextMotionEasing::EaseIn,
            Some("ease-out") => TextMotionEasing::EaseOut,
            Some("ease-in-out") => TextMotionEasing::EaseInOut,
            Some("overshoot") => TextMotionEasing::Overshoot,
            _ => return Err(format!("{what}: textMotion has unknown `easing: {v}`")),
        },
    };
    let unit = match map.get("unit") {
        None | Some(Value::Null) => None,
        Some(v) => Some(match v.as_str() {
            Some("character") => TextMotionUnit::Character,
            Some("word") => TextMotionUnit::Word,
            Some("line") => TextMotionUnit::Line,
            Some("whole-clip") => TextMotionUnit::WholeClip,
            _ => return Err(format!("{what}: textMotion has unknown `unit: {v}`")),
        }),
    };
    Ok(TextMotionEffect {
        preset_id,
        duration_frames: num("durationFrames", 12.0)?,
        stagger_frames: num("staggerFrames", 3.0)?,
        intensity: num("intensity", 1.0)?,
        order,
        easing,
        seed: num("seed", 0.0)?,
        unit,
        offset_frames: num("offsetFrames", 0.0)?,
    })
}

fn parse_text_motion_with_warnings(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<TextMotionSpec>, String> {
    let Some(raw) = map.get("textMotion").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let obj = raw
        .as_object()
        .ok_or_else(|| format!("{what}: `textMotion` is not an object"))?;
    for k in obj.keys() {
        if !matches!(k.as_str(), "in" | "out" | "loop") {
            warnings.push(format!(
                "{what}: `textMotion` has unknown slot `{k}` (ignored)"
            ));
        }
    }
    let mut slot = |k: &str| -> Result<Option<TextMotionEffect>, String> {
        match obj.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => parse_text_motion_effect(v, what, warnings).map(Some),
        }
    };
    let spec = TextMotionSpec {
        r#in: slot("in")?,
        out: slot("out")?,
        r#loop: slot("loop")?,
    };
    if spec.r#in.is_none() && spec.out.is_none() && spec.r#loop.is_none() {
        Ok(None)
    } else {
        Ok(Some(spec))
    }
}

fn shape_style(
    map: &Map<String, Value>,
    what: &str,
    live_path_vertices: Option<Vec<MaskVertex>>,
    warnings: &mut Vec<String>,
) -> Result<ShapeStyle, ProjectError> {
    let shape = match string(map, "shapeType", what)? {
        "rectangle" => MaskShapeKind::Rectangle,
        "ellipse" => MaskShapeKind::Ellipse,
        "circle" => MaskShapeKind::Circle,
        "triangle" => MaskShapeKind::Triangle(match map.get("direction") {
            None | Some(Value::Null) => TriangleDirection::Up,
            Some(v) => match v.as_str() {
                Some("up") => TriangleDirection::Up,
                Some("down") => TriangleDirection::Down,
                Some("left") => TriangleDirection::Left,
                Some("right") => TriangleDirection::Right,
                _ => return Err(refuse(format!("{what} has `direction: {v}`"))),
            },
        }),
        "star" => MaskShapeKind::Star {
            points: number(map, "points", what)?.unwrap_or(5.0),
            inner_radius: number(map, "innerRadius", what)?.unwrap_or(0.5),
        },
        "polygon" => MaskShapeKind::Polygon {
            points: number(map, "points", what)?.unwrap_or(6.0),
        },
        "heart" => MaskShapeKind::Heart,
        "path" => MaskShapeKind::Path(parse_mask_vertices(map, what, warnings)?),
        other => {
            return Err(refuse(format!(
                "{what} is a `{other}` shape, which v2 does not draw yet"
            )));
        }
    };
    let aspect_locked = match map.get("transform").and_then(Value::as_object) {
        Some(t) => flag(t, "aspectRatioLocked", what)?.unwrap_or(true),
        None => true,
    };
    let opt_hex = |key: &str| -> Result<Option<[u8; 3]>, ProjectError> {
        match map.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) if s.is_empty() => Ok(None),
            Some(Value::String(s)) => hex_colour(s)
                .map(Some)
                .ok_or_else(|| refuse(format!("{what}: `{key}` `{s}` is not #rrggbb"))),
            Some(v) => Err(refuse(format!("{what}: `{key}` {v} is not text"))),
        }
    };
    let fill_color = opt_hex("fillColor")?;
    let fill_gradient = match map.get("fillType").and_then(Value::as_str) {
        Some("linear") => Some(ShapeLinearGradient {
            start_color: opt_hex("gradientStartColor")?
                .or(fill_color)
                .unwrap_or([0x3b, 0x82, 0xf6]),
            end_color: opt_hex("gradientEndColor")?.unwrap_or([0x8b, 0x5c, 0xf6]),
            angle_degrees: number(map, "gradientAngle", what)?.unwrap_or(0.0),
        }),
        None | Some("solid") => None,
        Some(other) => {
            return Err(refuse(format!(
                "{what} has `fillType: {other}`, which v2 does not draw yet"
            )));
        }
    };
    let stroke_cap = match map.get("strokeLineCap").and_then(Value::as_str) {
        None | Some("butt") => StrokeCap::Butt,
        Some("round") => StrokeCap::Round,
        Some("square") => StrokeCap::Square,
        Some(other) => return Err(refuse(format!("{what} has `strokeLineCap: {other}`"))),
    };
    let stroke_join = match map.get("strokeLineJoin").and_then(Value::as_str) {
        None | Some("miter") => StrokeJoin::Miter,
        Some("round") => StrokeJoin::Round,
        Some("bevel") => StrokeJoin::Bevel,
        Some(other) => return Err(refuse(format!("{what} has `strokeLineJoin: {other}`"))),
    };
    Ok(ShapeStyle {
        shape,
        corner_radius: number(map, "cornerRadius", what)?.unwrap_or(0.0),
        aspect_locked,
        path_closed: flag(map, "pathClosed", what)?.unwrap_or(true),
        fill_enabled: flag(map, "fillEnabled", what)?.unwrap_or(true),
        fill_color,
        fill_gradient,
        stroke_enabled: flag(map, "strokeEnabled", what)?.unwrap_or(true),
        stroke_color: opt_hex("strokeColor")?,
        stroke_width: number(map, "strokeWidth", what)?.unwrap_or(0.0),
        stroke_cap,
        stroke_join,
        stroke_miter_limit: number(map, "strokeMiterLimit", what)?.unwrap_or(4.0),
        trim_start: number(map, "trimPathStart", what)?.unwrap_or(0.0),
        trim_end: number(map, "trimPathEnd", what)?.unwrap_or(100.0),
        trim_offset: number(map, "trimPathOffset", what)?.unwrap_or(0.0),
        taper_start_width: number(map, "taperStartWidth", what)?.unwrap_or(100.0),
        taper_end_width: number(map, "taperEndWidth", what)?.unwrap_or(100.0),
        taper_start_length: number(map, "taperStartLength", what)?.unwrap_or(0.0),
        taper_end_length: number(map, "taperEndLength", what)?.unwrap_or(0.0),
        live_path_vertices,
    })
}

fn text_style(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<TextStyle, ProjectError> {
    let not_yet =
        |what_it_is: &str| refuse(format!("{what} {what_it_is}, which v2 does not draw yet"));
    let text = |key: &str| -> Result<Option<&str>, ProjectError> {
        match map.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(v)) => Ok(Some(v.as_str())),
            Some(v) => Err(refuse(format!("{what}: `{key}` is {v}, not text"))),
        }
    };
    let colour = |key: &str, default: [u8; 3]| -> Result<Option<[u8; 3]>, ProjectError> {
        match map.get(key) {
            None | Some(Value::Null) => Ok(if key == "color" { Some(default) } else { None }),
            Some(v) => v.as_str().and_then(hex_colour).map(Some).ok_or_else(|| {
                refuse(format!(
                    "{what}: `{key}` {v} is not #rrggbb, which v2 does not read yet"
                ))
            }),
        }
    };
    let motion = parse_text_motion_with_warnings(map, what, warnings).map_err(refuse)?;
    let inline = match text("spanLayout")? {
        None | Some("stack") => false,
        Some("inline") => true,
        Some(other) => {
            return Err(refuse(format!(
                "{what} has `spanLayout: {other}`, which 0.1.11 does not have"
            )));
        }
    };
    let shadow = match map.get("textShadow") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let s = object(v, what)?;
            warn_unknown_keys(s, &["offsetX", "offsetY", "blur", "color"], what, warnings);
            let n = |key: &str| number(s, key, what).map(|v| v.unwrap_or(0.0));
            let (offset_x, offset_y, blur) = (n("offsetX")?, n("offsetY")?, n("blur")?);
            if blur.is_nan() || blur < 0.0 {
                return Err(not_yet(&format!("has a shadow blur of {blur}")));
            }
            let color = s
                .get("color")
                .and_then(Value::as_str)
                .and_then(css_colour_alpha)
                .ok_or_else(|| {
                    refuse(format!(
                        "{what}: the shadow's colour is not #rrggbb, #rrggbbaa, rgb() or rgba(), which v2 does not read yet"
                    ))
                })?;
            Some(TextShadow {
                offset_x,
                offset_y,
                blur,
                color,
            })
        }
    };
    let stroke = match map.get("stroke") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let s = object(v, what)?;
            warn_unknown_keys(s, &["width", "color"], what, warnings);
            let width = number(s, "width", what)?.unwrap_or(0.0);
            if width < 0.0 {
                return Err(refuse(format!(
                    "{what}: the stroke's width {width} is negative, which 0.1.11 does not write"
                )));
            }
            let color = s.get("color").and_then(Value::as_str).and_then(hex_colour);
            match (width > 0.0, color) {
                (false, _) => None,
                (true, Some(c)) => Some((width, c)),
                (true, None) => {
                    return Err(refuse(format!(
                        "{what}: the stroke's colour is not #rrggbb, which v2 does not read yet"
                    )));
                }
            }
        }
    };
    let unknown = |key: &str, value: &str| {
        refuse(format!(
            "{what} has `{key}: {value}`, which 0.1.11 does not have"
        ))
    };
    let weight = |name: &str| -> Result<u16, ProjectError> {
        Ok(match name {
            "normal" => 400,
            "medium" => 500,
            "semibold" => 600,
            "bold" => 700,
            other => return Err(unknown("fontWeight", other)),
        })
    };
    let resolve_family = |raw: &str| -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            "Inter".to_owned()
        } else {
            trimmed.to_owned()
        }
    };
    let family = resolve_family(text("fontFamily")?.unwrap_or("Inter"));
    let style_name = |name: &str| -> Result<bool, ProjectError> {
        match name {
            "normal" => Ok(false),
            "italic" => Ok(true),
            other => Err(unknown("fontStyle", other)),
        }
    };
    let italic = style_name(text("fontStyle")?.unwrap_or("normal"))?;
    let font_size = number(map, "fontSize", what)?.unwrap_or(60.0);
    let font_weight = weight(text("fontWeight")?.unwrap_or("normal"))?;
    let color = colour("color", [255, 255, 255])?.unwrap_or([255, 255, 255]);
    let letter_spacing = number(map, "letterSpacing", what)?.unwrap_or(0.0);
    let underline = flag(map, "underline", what)? == Some(true);
    let item_text = text("text")?.unwrap_or_default().to_owned();
    let resolve =
        |span: Option<&Map<String, Value>>, own_text: String| -> Result<Span, ProjectError> {
            let field = |key: &str| -> Result<Option<&Value>, ProjectError> {
                Ok(span.and_then(|s| s.get(key)).filter(|v| !v.is_null()))
            };
            let span_text = |key: &str| -> Result<Option<&str>, ProjectError> {
                match field(key)? {
                    None => Ok(None),
                    Some(Value::String(v)) => Ok(Some(v.as_str())),
                    Some(v) => Err(refuse(format!("{what}: a span's `{key}` is {v}, not text"))),
                }
            };
            let span_number = |key: &str| -> Result<Option<f64>, ProjectError> {
                match field(key)? {
                    None => Ok(None),
                    Some(v) => v
                        .as_f64()
                        .map(Some)
                        .ok_or_else(|| refuse(format!("{what}: a span's `{key}` is not a number"))),
                }
            };
            let span_family = match span_text("fontFamily")? {
                Some(name) => resolve_family(name),
                None => family.clone(),
            };
            let span_italic = match span_text("fontStyle")? {
                Some(name) => style_name(name)?,
                None => italic,
            };
            let size = span_number("fontSize")?.unwrap_or(font_size);
            if size.is_nan() || size <= 0.0 {
                return Err(not_yet(&format!("is {size} px")));
            }
            let span_weight = match span_text("fontWeight")? {
                Some(name) => weight(name)?,
                None => font_weight,
            };
            let span_color = match field("color")? {
                None => color,
                Some(v) => v.as_str().and_then(hex_colour).ok_or_else(|| {
                    refuse(format!(
                        "{what}: a span's colour {v} is not #rrggbb, which v2 does not read yet"
                    ))
                })?,
            };
            let span_underline = match field("underline")? {
                None => underline,
                Some(v) => v.as_bool().ok_or_else(|| {
                    refuse(format!("{what}: a span's `underline` is not true or false"))
                })?,
            };
            Ok(Span {
                text: own_text,
                font: Font {
                    family: span_family,
                    size,
                    weight: span_weight,
                    italic: span_italic,
                },
                letter_spacing: span_number("letterSpacing")?.unwrap_or(letter_spacing),
                color: span_color,
                underline: span_underline,
                own_size: span_number("fontSize")?.is_some(),
            })
        };
    let mut spans = Vec::new();
    if let Some(list) = map.get("textSpans").filter(|v| !v.is_null()) {
        for entry in list
            .as_array()
            .ok_or_else(|| refuse(format!("{what}'s `textSpans` is not a list")))?
        {
            let s = object(entry, what)?;
            warn_unknown_keys(
                s,
                &[
                    "text",
                    "fontSize",
                    "fontFamily",
                    "fontWeight",
                    "fontStyle",
                    "underline",
                    "color",
                    "letterSpacing",
                ],
                what,
                warnings,
            );
            if let Some(own) = s.get("text").and_then(Value::as_str) {
                spans.push(resolve(Some(s), own.to_owned())?);
            }
        }
    }
    if spans.is_empty() {
        spans.push(resolve(None, item_text.clone())?);
    }
    let align = match text("textAlign")?.unwrap_or("center") {
        "left" => HAlign::Left,
        "right" => HAlign::Right,
        "center" => HAlign::Center,
        other => return Err(unknown("textAlign", other)),
    };
    let vertical = match text("verticalAlign")?.unwrap_or("middle") {
        "top" => VAlign::Top,
        "bottom" => VAlign::Bottom,
        "middle" => VAlign::Middle,
        other => return Err(unknown("verticalAlign", other)),
    };
    let background = match map.get("backgroundColor") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str().and_then(css_colour_alpha).ok_or_else(|| {
            refuse(format!(
                "{what}: `backgroundColor` {v} is not #rrggbb, #rrggbbaa, rgb() or rgba(), which v2 does not read yet"
            ))
        })?),
    };
    let background_radius = number(map, "backgroundRadius", what)?
        .unwrap_or(0.0)
        .max(0.0);
    Ok(TextStyle {
        text: item_text,
        font_size,
        font_family: family,
        font_weight,
        color,
        letter_spacing,
        line_height: number(map, "lineHeight", what)?.unwrap_or(1.2),
        align,
        vertical,
        padding: number(map, "textPadding", what)?.unwrap_or(16.0).max(0.0),
        background,
        background_radius,
        underline,
        stroke,
        shadow,
        spans,
        inline,
        preset: text("textStylePresetId")?.is_some(),
        motion,
        animators: Vec::new(),
        path: None,
    })
}

fn subtitle_segment(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<SubtitleSegment, ProjectError> {
    let base = text_style(map, what, warnings)?;
    let family = if base.font_family.is_empty() {
        "Inter".to_owned()
    } else {
        base.font_family.clone()
    };
    let italic = base.spans.first().is_some_and(|s| s.font.italic);
    let mut cues = Vec::new();
    if let Some(list) = map.get("cues").and_then(Value::as_array) {
        for entry in list {
            let obj = object(entry, &format!("{what}'s cue"))?;
            let start = required_number(obj, "startSeconds", what)?;
            let end = required_number(obj, "endSeconds", what)?;
            let text = obj
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            cues.push(SubtitleCue {
                start_seconds: start,
                end_seconds: end,
                text,
            });
        }
    }
    Ok(SubtitleSegment {
        cues,
        font_family: family,
        font_size: base.font_size,
        font_weight: base.font_weight,
        italic,
        underline: base.underline,
        color: base.color,
        background: base.background,
        background_radius: base.background_radius,
        align: base.align,
        vertical: base.vertical,
        line_height: base.line_height,
        letter_spacing: base.letter_spacing,
        padding: base.padding,
        stroke: base.stroke,
        shadow: base.shadow,
    })
}

fn audio_item(
    map: &Map<String, Value>,
    id: String,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<AudioItem, ProjectError> {
    for key in ["speedCurve", "sourceFrameOffset"] {
        if map.get(key).is_some_and(|v| !v.is_null()) {
            return Err(refuse(format!(
                "{what} has `{key}`, which v2 does not mix yet"
            )));
        }
    }
    let filtered: Map<String, Value> = map
        .iter()
        .filter(|(k, _)| !k.starts_with("audioEq"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    warn_unknown_keys(&filtered, AUDIO_ITEM_KEYS, what, warnings);

    let speed = match number(map, "speed", what)? {
        Some(v) if !(v.is_finite() && v > 0.0) => {
            return Err(refuse(format!("{what} has invalid `speed: {v}`")));
        }
        Some(v) => v.clamp(0.1, 16.0),
        None => 1.0,
    };
    let is_reversed = flag(map, "isReversed", what)?.unwrap_or(false);
    let pitch_semitones = number(map, "audioPitchSemitones", what)?.unwrap_or(0.0)
        + number(map, "audioPitchCents", what)?.unwrap_or(0.0) / 100.0;
    let eq = audio_eq_from_item_map(map);
    let ducking = map
        .get("audioDucking")
        .filter(|v| !v.is_null())
        .and_then(audio_ducking_from_value);
    let start = match number(map, "sourceStart", what)? {
        Some(v) => v,
        None => number(map, "trimStart", what)?.unwrap_or(0.0),
    };
    if !start.is_finite() || start < 0.0 {
        return Err(refuse(format!(
            "{what} starts at negative source frame {start}"
        )));
    }
    let fade = |side: &str| -> Result<(f64, f64, f64), ProjectError> {
        Ok((
            number(map, &format!("audioFade{side}"), what)?.unwrap_or(0.0),
            number(map, &format!("audioFade{side}Curve"), what)?.unwrap_or(0.0),
            number(map, &format!("audioFade{side}CurveX"), what)?.unwrap_or(0.52),
        ))
    };
    let composition_id = map
        .get("compositionId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let media_id = if composition_id.is_some() {
        map.get("mediaId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    } else {
        string(map, "mediaId", what)?.to_string()
    };
    Ok(AudioItem {
        track_id: string(map, "trackId", what)?.to_string(),
        media_id,
        composition_id,
        from: whole_frames(map, "from", what)?,
        duration_in_frames: whole_frames(map, "durationInFrames", what)?,
        source_start: start.floor() as i64,
        source_start_exact: start,
        source_fps: number(map, "sourceFps", what)?,
        volume: number(map, "volume", what)?.unwrap_or(0.0),
        fade_in: fade("In")?,
        fade_out: fade("Out")?,
        speed,
        is_reversed,
        pitch_semitones,
        eq,
        ducking,
        metadata: opt_metadata(map),
        channel_map: channel_map(map, what)?,
        linked_group: linked_group(map),
        id,
    })
}

fn fade_seconds(map: &Map<String, Value>, key: &str, what: &str) -> Result<f64, ProjectError> {
    match number(map, key, what)? {
        None => Ok(0.0),
        Some(v) if v.is_finite() && v >= 0.0 => Ok(v),
        Some(v) => Err(refuse(format!(
            "{what}: `{key}` is {v}, not a non-negative number"
        ))),
    }
}

fn parse_stabilization(
    value: Option<&Value>,
    what: &str,
) -> Result<Option<StabilizationSettings>, ProjectError> {
    let Some(v) = value.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let obj = object(v, &format!("{what}'s `stabilization`"))?;
    let enabled = flag(obj, "enabled", what)?.unwrap_or(false);
    let method = match obj.get("method") {
        None | Some(Value::Null) => "Default".to_string(),
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        Some(other) => {
            return Err(refuse(format!(
                "{what} has invalid `stabilization.method: {other}`, expected non-empty string"
            )));
        }
    };
    let mut params = BTreeMap::new();
    if let Some(p) = obj.get("params").filter(|v| !v.is_null()) {
        let p_obj = object(p, &format!("{what}'s `stabilization.params`"))?;
        for (k, val) in p_obj {
            if let Some(num) = val.as_f64().filter(|n| n.is_finite()) {
                params.insert(k.clone(), num);
            } else if let Some(b) = val.as_bool() {
                params.insert(k.clone(), if b { 1.0 } else { 0.0 });
            } else if !val.is_null() {
                return Err(refuse(format!(
                    "{what} has invalid `stabilization.params.{k}`: {val}"
                )));
            }
        }
    }
    let finite_or = |key: &str, default: f64| -> Result<f64, ProjectError> {
        match number(obj, key, what)? {
            Some(n) if n.is_finite() => Ok(n),
            Some(n) => Err(refuse(format!(
                "{what} has non-finite `stabilization.{key}`: {n}"
            ))),
            None => Ok(default),
        }
    };
    let fov = finite_or("fov", 1.0)?;
    let horizon_lock_percent = finite_or("horizonLockPercent", 0.0)?;
    let horizon_lock_roll = finite_or("horizonLockRoll", 0.0)?;
    let adaptive_zoom_seconds = finite_or("adaptiveZoomSeconds", 4.0)?;
    let framing_x = number(obj, "framingX", what)?;
    let framing_y = number(obj, "framingY", what)?;
    let lens_profile = match obj.get("lensProfile") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(Value::String(_)) => None,
        Some(other) => {
            return Err(refuse(format!(
                "{what} has invalid `stabilization.lensProfile`: {other}"
            )));
        }
    };
    Ok(Some(StabilizationSettings {
        enabled,
        method,
        params,
        fov,
        horizon_lock_percent,
        horizon_lock_roll,
        adaptive_zoom_seconds,
        framing_x,
        framing_y,
        lens_profile,
    }))
}

fn parse_shadow_removal(
    value: Option<&Value>,
    what: &str,
) -> Result<(Vec<ShadowPiece>, Vec<ShadowRange>), ProjectError> {
    let Some(v) = value.filter(|v| !v.is_null()) else {
        return Ok((Vec::new(), Vec::new()));
    };
    let obj = object(v, &format!("{what}'s `shadowRemoval`"))?;
    let mut pieces = Vec::new();
    if let Some(pieces_val) = obj.get("pieces").filter(|v| !v.is_null()) {
        let arr = pieces_val
            .as_array()
            .ok_or_else(|| refuse(format!("{what}'s `shadowRemoval.pieces` must be a list")))?;
        pieces.reserve(arr.len());
        for (i, entry) in arr.iter().enumerate() {
            let p_what = format!("{what}'s `shadowRemoval.pieces[{i}]`");
            let p = object(entry, &p_what)?;
            let start_frame = whole_frames(p, "startFrame", &p_what)?;
            if start_frame < 0 {
                return Err(refuse(format!(
                    "{p_what}: `startFrame` must be non-negative"
                )));
            }
            let frames = whole_frames(p, "frames", &p_what)?;
            if frames < 1 {
                return Err(refuse(format!("{p_what}: `frames` must be positive")));
            }
            let job_id = p
                .get("jobId")
                .or_else(|| p.get("id"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let path = p
                .get("path")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let file_name = p
                .get("fileName")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            pieces.push(ShadowPiece {
                job_id,
                start_frame,
                frames,
                file_name,
                path,
            });
        }
    }
    let mut ranges = Vec::new();
    if let Some(ranges_val) = obj.get("ranges").filter(|v| !v.is_null()) {
        let arr = ranges_val
            .as_array()
            .ok_or_else(|| refuse(format!("{what}'s `shadowRemoval.ranges` must be a list")))?;
        ranges.reserve(arr.len());
        for (i, entry) in arr.iter().enumerate() {
            let r_what = format!("{what}'s `shadowRemoval.ranges[{i}]`");
            let r = object(entry, &r_what)?;
            let start_frame = whole_frames(r, "startFrame", &r_what)?;
            if start_frame < 0 {
                return Err(refuse(format!(
                    "{r_what}: `startFrame` must be non-negative"
                )));
            }
            let end_frame = whole_frames(r, "endFrame", &r_what)?;
            let job_id = r
                .get("jobId")
                .or_else(|| r.get("id"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if end_frame > start_frame && !job_id.is_empty() {
                ranges.push(ShadowRange {
                    job_id,
                    start_frame,
                    end_frame,
                });
            }
        }
    }
    Ok((pieces, ranges))
}

fn parse_speed_curve(
    value: Option<&Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<SpeedCurve>, ProjectError> {
    let Some(v) = value.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let s_what_root = format!("{what}'s `speedCurve`");
    let obj = object(v, &s_what_root)?;
    warn_unknown_keys(obj, &["keys"], &s_what_root, warnings);
    let keys_val = obj
        .get("keys")
        .and_then(Value::as_array)
        .ok_or_else(|| refuse(format!("{what}'s `speedCurve` must have a `keys` list")))?;
    let mut keys = Vec::with_capacity(keys_val.len());
    for (i, entry) in keys_val.iter().enumerate() {
        let k_what = format!("{what}'s `speedCurve.keys[{i}]`");
        let k = object(entry, &k_what)?;
        warn_unknown_keys(
            k,
            &["frame", "speed", "ease", "easeSlice"],
            &k_what,
            warnings,
        );
        let frame = whole_frames(k, "frame", &k_what)?;
        let speed = required_number(k, "speed", &k_what)?;
        let ease = match k.get("ease").filter(|v| !v.is_null()) {
            None => None,
            Some(Value::String(s)) => Some(
                Ease::parse(s)
                    .ok_or_else(|| refuse(format!("{k_what} has unknown `ease: {s}`")))?,
            ),
            Some(other) => {
                return Err(refuse(format!("{k_what} has invalid `ease`: {other}")));
            }
        };
        let ease_slice = match k.get("easeSlice").filter(|v| !v.is_null()) {
            None => None,
            Some(s_val) => {
                let s_what = format!("{k_what}'s `easeSlice`");
                let s_obj = object(s_val, &s_what)?;
                warn_unknown_keys(
                    s_obj,
                    &["offset", "length", "from", "to"],
                    &s_what,
                    warnings,
                );
                Some(EaseSlice {
                    offset: whole_frames(s_obj, "offset", &s_what)?,
                    length: whole_frames(s_obj, "length", &s_what)?,
                    from: required_number(s_obj, "from", &s_what)?,
                    to: required_number(s_obj, "to", &s_what)?,
                })
            }
        };
        keys.push(SpeedKey {
            frame,
            speed,
            ease,
            ease_slice,
        });
    }
    SpeedCurve::new(keys)
        .map(Some)
        .map_err(|e| refuse(format!("{what}'s `speedCurve` is invalid: {}", e.0)))
}

fn parse_motion_blur(
    value: Option<&Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<MotionBlurSpec>, ProjectError> {
    let Some(v) = value.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let mb_what = format!("{what}'s `motionBlur`");
    let obj = object(v, &mb_what)?;
    warn_unknown_keys(
        obj,
        &[
            "shutterDegrees",
            "smoothSlowMotion",
            "blendSlowMotion",
            "flowDetail",
            "flowEdges",
        ],
        &mb_what,
        warnings,
    );
    let shutter_degrees = required_number(obj, "shutterDegrees", &mb_what)?;
    if !shutter_degrees.is_finite() || !(0.0..=360.0).contains(&shutter_degrees) {
        return Err(refuse(format!(
            "{what}'s `motionBlur.shutterDegrees` must be in 0..=360, got {shutter_degrees}"
        )));
    }
    let smooth_slow_motion = match obj.get("smoothSlowMotion").filter(|v| !v.is_null()) {
        None => match flag(obj, "blendSlowMotion", &mb_what)? {
            Some(true) => Some(SmoothSlowMotion::Blend),
            _ => None,
        },
        Some(Value::String(s)) => match s.as_str() {
            "blend" => Some(SmoothSlowMotion::Blend),
            "optical-flow" => Some(SmoothSlowMotion::OpticalFlow),
            _ => {
                return Err(refuse(format!(
                    "{what}'s `motionBlur.smoothSlowMotion` is unknown: {s}"
                )));
            }
        },
        Some(other) => {
            return Err(refuse(format!(
                "{what} has invalid `motionBlur.smoothSlowMotion`: {other}"
            )));
        }
    };
    let high_detail = match obj.get("flowDetail").filter(|v| !v.is_null()) {
        None => false,
        Some(Value::String(s)) => match s.as_str() {
            "normal" => false,
            "high" => true,
            _ => {
                return Err(refuse(format!(
                    "{what}'s `motionBlur.flowDetail` must be normal or high, got {s}"
                )));
            }
        },
        Some(other) => {
            return Err(refuse(format!(
                "{what} has invalid `motionBlur.flowDetail`: {other}"
            )));
        }
    };
    let nearest_edges = match obj.get("flowEdges").filter(|v| !v.is_null()) {
        None => false,
        Some(Value::String(s)) => match s.as_str() {
            "mix" => false,
            "nearest" => true,
            _ => {
                return Err(refuse(format!(
                    "{what}'s `motionBlur.flowEdges` must be mix or nearest, got {s}"
                )));
            }
        },
        Some(other) => {
            return Err(refuse(format!(
                "{what} has invalid `motionBlur.flowEdges`: {other}"
            )));
        }
    };
    Ok(Some(MotionBlurSpec {
        shutter_degrees,
        smooth_slow_motion,
        high_detail,
        nearest_edges,
    }))
}

fn parse_source_frame_offset(
    value: Option<&Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<crate::timeline::position::Remainder>, ProjectError> {
    let Some(v) = value.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let s_what = format!("{what}'s `sourceFrameOffset`");
    let obj = object(v, &s_what)?;
    warn_unknown_keys(obj, &["num", "den"], &s_what, warnings);
    let num = whole_frames(obj, "num", &s_what)?;
    let den = whole_frames(obj, "den", &s_what)?;
    if den < 1 || num < 0 || num >= den {
        return Err(refuse(format!(
            "{s_what} must have 0 <= num < den and den >= 1, got {num}/{den}"
        )));
    }
    Ok((num > 0).then_some(crate::timeline::position::Remainder { num, den }))
}

fn video_content(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Content, ProjectError> {
    let remainder = parse_source_frame_offset(map.get("sourceFrameOffset"), what, warnings)?;
    let speed_curve = parse_speed_curve(map.get("speedCurve"), what, warnings)?;
    let motion_blur = parse_motion_blur(map.get("motionBlur"), what, warnings)?;
    let stabilization = parse_stabilization(map.get("stabilization"), what)?;
    let (shadow_pieces, shadow_ranges) = parse_shadow_removal(map.get("shadowRemoval"), what)?;
    let input_color = match map.get("inputColor") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s == "none" || s.is_empty() => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(v) => {
            return Err(refuse(format!(
                "{what} has invalid `inputColor: {v}`, expected string"
            )));
        }
    };
    let look = match map.get("look") {
        None | Some(Value::Null) => None,
        Some(Value::Object(obj)) => {
            let id = match obj.get("id") {
                Some(Value::String(s)) if !s.is_empty() => s.clone(),
                _ => {
                    return Err(refuse(format!(
                        "{what}'s `look` must have a non-empty string `id`"
                    )));
                }
            };
            let intensity = match obj.get("intensity").or_else(|| obj.get("blend")) {
                None | Some(Value::Null) => 1.0,
                Some(Value::Number(n)) => {
                    let v = n.as_f64().unwrap_or(1.0);
                    if !v.is_finite() {
                        return Err(refuse(format!("{what}'s `look.intensity` is not finite")));
                    }
                    v.clamp(0.0, 1.0)
                }
                Some(v) => {
                    return Err(refuse(format!("{what} has invalid `look.intensity: {v}`")));
                }
            };
            let blue_fastest = obj.get("blueFastest").and_then(Value::as_bool) == Some(true)
                || obj.get("entryOrder").and_then(Value::as_str) == Some("blue-fastest");
            let cube = match obj.get("cube") {
                None | Some(Value::Null) => None,
                Some(Value::String(text)) => {
                    if let Err(err) = crate::cube::parse_cube(text, blue_fastest) {
                        return Err(refuse(format!(
                            "{what} has invalid `.cube` in `look`: {err}"
                        )));
                    }
                    Some(text.clone())
                }
                Some(v) => return Err(refuse(format!("{what} has invalid `look.cube: {v}`"))),
            };
            Some(ClipLook {
                id,
                intensity,
                cube,
                blue_fastest,
            })
        }
        Some(v) => {
            return Err(refuse(format!(
                "{what} has invalid `look: {v}`, expected object"
            )));
        }
    };
    if flag(map, "isReversed", what)? == Some(true) {
        return Err(refuse(format!(
            "{what} is reversed, which v2 does not draw yet"
        )));
    }
    let positive = |key: &str| -> Result<Option<f64>, ProjectError> {
        match number(map, key, what)? {
            Some(v) if !(v.is_finite() && v > 0.0) => Err(refuse(format!(
                "{what}: `{key}` is {v}, not a positive number"
            ))),
            v => Ok(v),
        }
    };
    let from = whole_frames(map, "from", what)?;
    let duration = whole_frames(map, "durationInFrames", what)?;
    let source_start = number(map, "sourceStart", what)?;
    let span_source_start = match source_start {
        Some(v) => v,
        None => match number(map, "trimStart", what)? {
            Some(v) => v,
            None => number(map, "offset", what)?.unwrap_or(0.0),
        },
    };
    let source_fps = positive("sourceFps")?;
    let clip = VideoClip {
        timing: ClipTiming {
            curve_kind: true,
            source_start: Some(span_source_start),
            source_end: number(map, "sourceEnd", what)?,
            source_rate: source_fps.map(to_rate),
            speed: positive("speed")?,
            speed_curve,
            remainder,
            duration_in_frames: Some(duration as f64),
            ..Default::default()
        },
        from,
        span_from: from,
        span_source_start,
        duration_in_frames: duration as f64,
        source_fps,
        source_duration: number(map, "sourceDuration", what)?,
    };
    let embedded_muted = flag(map, "embeddedAudioMuted", what)? == Some(true);
    let has_src = map
        .get("src")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    let volume = number(map, "volume", what)?.unwrap_or(0.0);
    let speaks = !embedded_muted && has_src && volume > -59.9;
    let fade = |side: &str| -> Result<(f64, f64, f64), ProjectError> {
        Ok((
            number(map, &format!("audioFade{side}"), what)?.unwrap_or(0.0),
            number(map, &format!("audioFade{side}Curve"), what)?.unwrap_or(0.0),
            number(map, &format!("audioFade{side}CurveX"), what)?.unwrap_or(0.52),
        ))
    };
    let pitch_semitones = number(map, "audioPitchSemitones", what)?.unwrap_or(0.0)
        + number(map, "audioPitchCents", what)?.unwrap_or(0.0) / 100.0;
    let embedded_audio = EmbeddedAudio {
        muted: embedded_muted,
        has_src,
        volume,
        fade_in: fade("In")?,
        fade_out: fade("Out")?,
        speed: clip.timing.speed.unwrap_or(1.0),
        is_reversed: false,
        pitch_semitones,
        source_start_exact: span_source_start.max(0.0),
        source_fps,
        eq: audio_eq_from_item_map(map),
        ducking: map
            .get("audioDucking")
            .filter(|v| !v.is_null())
            .and_then(audio_ducking_from_value),
        channel_map: channel_map(map, what)?,
    };
    Ok(Content::Video {
        media_id: string(map, "mediaId", what)?.to_string(),
        clip,
        speaks,
        embedded_audio: Box::new(embedded_audio),
        input_color,
        look,
        stabilization: stabilization.map(Box::new),
        motion_blur,
        shadow_pieces,
        shadow_ranges,
    })
}

fn lottie_content(map: &Map<String, Value>, what: &str) -> Result<Content, ProjectError> {
    for key in ["animationId", "themeId"] {
        if map.get(key).is_some_and(|v| !v.is_null()) {
            return Err(refuse(format!(
                "{what} is a Lottie with `{key}`, which v2 does not draw yet"
            )));
        }
    }
    for key in ["textOverrides", "colorOverrides", "slotOverrides"] {
        if map
            .get(key)
            .is_some_and(|v| v.as_object().is_none_or(|o| !o.is_empty()))
        {
            return Err(refuse(format!(
                "{what} is a Lottie with `{key}`, which v2 does not draw yet"
            )));
        }
    }
    let loop_mode = match map.get("loopMode") {
        None | Some(Value::Null) => LoopMode::Loop,
        Some(v) => match v.as_str() {
            Some("loop") => LoopMode::Loop,
            Some("pingpong") => LoopMode::PingPong,
            _ => {
                return Err(refuse(format!(
                    "{what} has `loopMode: {v}`, which 0.1.11 does not have"
                )));
            }
        },
    };
    let required = |key: &str| {
        number(map, key, what)?.ok_or_else(|| refuse(format!("{what} is a Lottie without `{key}`")))
    };
    Ok(Content::Lottie {
        media_id: string(map, "mediaId", what)?.to_string(),
        timing: LottieTiming {
            total_frames: required("totalFrames")?,
            frame_rate: required("frameRate")?,
            speed: number(map, "speed", what)?.unwrap_or(1.0),
            looped: flag(map, "loop", what)?.unwrap_or(true),
            reversed: flag(map, "reversed", what)?.unwrap_or(false),
            loop_mode,
            segment_start: number(map, "segmentStart", what)?,
            segment_end: number(map, "segmentEnd", what)?,
        },
    })
}

fn composition_content(map: &Map<String, Value>, what: &str) -> Result<Content, ProjectError> {
    let size = |key: &str| -> Result<f64, ProjectError> {
        let v = required_number(map, key, what)?;
        if v.fract() != 0.0 || v < 1.0 {
            return Err(refuse(format!(
                "{what}: `{key}` {v} is not a whole size, which v2 does not draw yet"
            )));
        }
        Ok(v)
    };
    let start = ["sourceStart", "trimStart", "offset"]
        .iter()
        .find_map(|k| number(map, k, what).transpose())
        .transpose()?
        .unwrap_or(0.0);
    if start.fract() != 0.0 {
        return Err(refuse(format!(
            "{what} starts its composition at the frame {start}, not a whole frame"
        )));
    }
    Ok(Content::Composition {
        id: string(map, "compositionId", what)?.to_string(),
        width: size("compositionWidth")?,
        height: size("compositionHeight")?,
        source_start: start as i64,
        speed: number(map, "speed", what)?.unwrap_or(1.0),
        source_fps: number(map, "sourceFps", what)?,
        linked_group: linked_group(map),
    })
}

/// The item's `linkedGroupId`, which ties a composition clip to its sound.
fn linked_group(map: &Map<String, Value>) -> Option<String> {
    map.get("linkedGroupId")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn mask(
    map: &Map<String, Value>,
    id: String,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<MaskLayer, ProjectError> {
    warn_unknown_keys(map, MASK_KEYS, what, warnings);
    if flag(map, "isMask", what)? != Some(true) {
        return Err(refuse(format!(
            "{what} is a shape that draws, which v2 does not draw yet"
        )));
    }
    let shape = match string(map, "shapeType", what)? {
        "rectangle" => MaskShapeKind::Rectangle,
        "ellipse" => MaskShapeKind::Ellipse,
        "circle" => MaskShapeKind::Circle,
        "triangle" => MaskShapeKind::Triangle(match map.get("direction") {
            None | Some(Value::Null) => TriangleDirection::Up,
            Some(v) => match v.as_str() {
                Some("up") => TriangleDirection::Up,
                Some("down") => TriangleDirection::Down,
                Some("left") => TriangleDirection::Left,
                Some("right") => TriangleDirection::Right,
                _ => return Err(refuse(format!("{what} has `direction: {v}`"))),
            },
        }),
        "star" => MaskShapeKind::Star {
            points: number(map, "points", what)?.unwrap_or(5.0),
            inner_radius: number(map, "innerRadius", what)?.unwrap_or(0.5),
        },
        "polygon" => MaskShapeKind::Polygon {
            points: number(map, "points", what)?.unwrap_or(6.0),
        },
        "heart" => MaskShapeKind::Heart,
        "path" => MaskShapeKind::Path(parse_mask_vertices(map, what, warnings)?),
        other => {
            return Err(refuse(format!(
                "{what} is a {other} mask, which v2 does not draw yet"
            )));
        }
    };
    let aspect_locked = match map.get("transform").and_then(Value::as_object) {
        Some(t) => flag(t, "aspectRatioLocked", what)?.unwrap_or(true),
        None => true,
    };
    let clip = match map.get("maskType") {
        None | Some(Value::Null) => true,
        Some(v) => match v.as_str() {
            Some("clip") => true,
            Some("alpha") => false,
            _ => return Err(refuse(format!("{what} has `maskType: {v}`"))),
        },
    };
    let boolean_mode = match map.get("maskMode") {
        None | Some(Value::Null) => MaskBooleanMode::Add,
        Some(v) => match v.as_str() {
            Some("add") => MaskBooleanMode::Add,
            Some("subtract") => MaskBooleanMode::Subtract,
            Some("intersect") => MaskBooleanMode::Intersect,
            Some("difference") => MaskBooleanMode::Difference,
            _ => return Err(refuse(format!("{what} has unknown `maskMode: {v}`"))),
        },
    };
    let expansion = number(map, "maskExpansion", what)?.unwrap_or(0.0);
    let feather = if clip {
        0.0
    } else {
        number(map, "maskFeather", what)?.unwrap_or(0.0).max(0.0)
    };
    let transform = map
        .get("transform")
        .map(|v| transform(v, what, warnings))
        .transpose()?;
    if transform.is_none_or(|t| t.width.is_none() || t.height.is_none()) {
        return Err(refuse(format!("{what} is a mask without its size")));
    }
    let live = live_preview(map, what, true, false, warnings)?;
    Ok(MaskLayer {
        track_id: string(map, "trackId", what)?.to_string(),
        from: whole_frames(map, "from", what)?,
        duration_in_frames: whole_frames(map, "durationInFrames", what)?,
        shape,
        transform,
        clip,
        boolean_mode,
        expansion,
        invert: flag(map, "maskInvert", what)?.unwrap_or(false),
        opacity: number(map, "maskOpacity", what)?
            .unwrap_or(100.0)
            .clamp(0.0, 100.0)
            / 100.0,
        feather,
        corner_radius: number(map, "cornerRadius", what)?.unwrap_or(0.0),
        aspect_locked,
        parent: binding(map, what, warnings)?,
        motion_layers: parse_motion_layers_with_warnings(map, what, warnings).map_err(refuse)?,
        motion_modifiers: parse_motion_modifiers_with_warnings(map, what, warnings)
            .map_err(refuse)?,
        live: live.transform,
        live_path_vertices: live.path_vertices,
        id,
    })
}

fn item(value: &Value, _nested: bool, warnings: &mut Vec<String>) -> Result<Item, ProjectError> {
    let map = object(value, "an item")?;
    let id = string(map, "id", "an item")?.to_string();
    let what = format!("the item `{id}`");
    let kind = string(map, "type", &what)?;
    if kind == "shape" && flag(map, "isMask", &what)? == Some(true) {
        return mask(map, id, &what, warnings).map(Item::Mask);
    }
    if kind == "controller" {
        warn_unknown_keys(map, CONTROLLER_KEYS, &what, warnings);
        if map.get("controllerKind").and_then(Value::as_str) != Some("null") {
            return Err(refuse(format!(
                "{what} is a controller of a kind 0.1.11 does not have"
            )));
        }
        let live = live_preview(map, &what, false, false, warnings)?;
        return Ok(Item::Controller(Controller {
            track_id: string(map, "trackId", &what)?.to_string(),
            from: whole_frames(map, "from", &what)?,
            duration_in_frames: whole_frames(map, "durationInFrames", &what)?,
            transform: map
                .get("transform")
                .map(|v| transform(v, &what, warnings))
                .transpose()?,
            parent: binding(map, &what, warnings)?,
            motion_layers: parse_motion_layers_with_warnings(map, &what, warnings)
                .map_err(refuse)?,
            motion_modifiers: parse_motion_modifiers_with_warnings(map, &what, warnings)
                .map_err(refuse)?,
            live: live.transform,
            id,
        }));
    }
    if kind == "audio" {
        return audio_item(map, id, &what, warnings).map(Item::Audio);
    }
    if kind == "adjustment" {
        warn_unknown_keys(
            map,
            &[
                "id",
                "trackId",
                "from",
                "durationInFrames",
                "label",
                "type",
                "originId",
                "linkedGroupId",
                "effects",
                "effectOpacity",
                "transform",
                "blendMode",
                "crop",
                "livePreview",
                "metadata",
            ],
            &what,
            warnings,
        );
        let live = live_preview(map, &what, false, true, warnings)?;
        return Ok(Item::Adjustment(AdjustmentLayer {
            track_id: string(map, "trackId", &what)?.to_string(),
            from: whole_frames(map, "from", &what)?,
            duration_in_frames: whole_frames(map, "durationInFrames", &what)?,
            effects: effects(map, &what, warnings)?,
            live_effects: live.effects,
            metadata: opt_metadata(map),
            id,
        }));
    }
    if !matches!(
        kind,
        "image" | "composition" | "text" | "lottie" | "video" | "shape" | "subtitle" | "null"
    ) {
        return Err(refuse(format!(
            "{what} is a {kind} item, which v2 does not draw yet"
        )));
    }
    let own: &[&str] = match kind {
        "composition" => COMPOSITION_ITEM_KEYS,
        "text" => TEXT_ITEM_KEYS,
        "lottie" => LOTTIE_ITEM_KEYS,
        "video" => VIDEO_ITEM_KEYS,
        "shape" => SHAPE_ITEM_KEYS,
        "subtitle" => SUBTITLE_ITEM_KEYS,
        _ => &[],
    };
    let keys: Vec<&str> = ITEM_KEYS
        .iter()
        .chain(own)
        .copied()
        .filter(|k| {
            matches!(kind, "image" | "lottie" | "video" | "subtitle")
                || !matches!(*k, "mediaId" | "sourceWidth" | "sourceHeight")
        })
        .collect();
    for key in map.keys() {
        if !(kind == "video" && key.starts_with("audioEq")) && !keys.contains(&key.as_str()) {
            let msg = format!("{what} has unknown field `{key}` (ignored)");
            #[cfg(all(debug_assertions, not(test)))]
            eprintln!("[project] warning: {msg}");
            warnings.push(msg);
        }
    }
    let blend_mode = match map.get("blendMode") {
        None | Some(Value::Null) => 0,
        Some(v) => {
            let name = v.as_str().unwrap_or_default();
            editor_types::blend::blend_index(name).ok_or_else(|| {
                refuse(format!(
                    "{what} has `blendMode: {v}`, which 0.1.11 does not have"
                ))
            })?
        }
    };
    let is_guide = flag(map, "isGuide", &what)?.unwrap_or(false);
    let auto_orient = match map.get("autoOrient") {
        None | Some(Value::Null) => AutoOrientMode::Off,
        Some(v) => match v.as_str() {
            Some("off") => AutoOrientMode::Off,
            Some("towardsPointOfInterest") => AutoOrientMode::TowardsPointOfInterest,
            Some("alongPath") => AutoOrientMode::AlongPath,
            Some("towardsCamera") => AutoOrientMode::TowardsCamera,
            _ => return Err(refuse(format!("{what} has invalid `autoOrient: {v}`"))),
        },
    };
    let time_remap = number(map, "timeRemap", &what)?;
    let transform_3d = parse_transform_3d(map, &what, warnings)?;
    let layer_styles = parse_layer_styles(map, &what, warnings)?;
    let live = live_preview(map, &what, kind == "shape", true, warnings)?;
    let content = match kind {
        "composition" => composition_content(map, &what)?,
        "text" => Content::Text(text_style(map, &what, warnings)?),
        "shape" => Content::Shape(Box::new(shape_style(
            map,
            &what,
            live.path_vertices,
            warnings,
        )?)),
        "subtitle" => Content::Subtitle(Box::new(subtitle_segment(map, &what, warnings)?)),
        "lottie" => lottie_content(map, &what)?,
        "video" => video_content(map, &what, warnings)?,
        "null" => Content::Null,
        _ => Content::Image {
            media_id: string(map, "mediaId", &what)?.to_string(),
        },
    };
    let source_size = match (
        number(map, "sourceWidth", &what)?,
        number(map, "sourceHeight", &what)?,
    ) {
        (w, h) if kind == "lottie" => {
            let side = |v: Option<f64>| v.filter(|v| *v > 0.0).unwrap_or(512.0);
            let (w, h) = (side(w), side(h));
            if w.fract() != 0.0 || h.fract() != 0.0 || w > 16384.0 || h > 16384.0 {
                return Err(refuse(format!(
                    "{what} is a Lottie drawn at {w}x{h}, which v2 does not draw yet"
                )));
            }
            Some((w, h))
        }
        (Some(w), Some(h)) if w > 0.0 && h > 0.0 => Some((w, h)),
        _ => None,
    };
    let transform = map
        .get("transform")
        .map(|v| transform(v, &what, warnings))
        .transpose()?;
    let crop = map
        .get("crop")
        .map(|v| crop(v, &what, warnings))
        .transpose()?;
    let crop = if matches!(kind, "text" | "subtitle" | "null") {
        None
    } else {
        crop
    };
    let parent = binding(map, &what, warnings)?;
    let pin = match map.get("cornerPin") {
        None | Some(Value::Null) => None,
        Some(v) => {
            Some(parse_corner_pin(v, &what, warnings).map_err(refuse)?).filter(CornerPin::moves)
        }
    };
    if matches!(kind, "text" | "subtitle") {
        let t = transform.unwrap_or_default();
        if t.corner_radius.is_some_and(|r| r > 0.0) {
            return Err(refuse(format!(
                "{what} is a text with rounded corners, which v2 does not draw yet"
            )));
        }
    }
    let (fade_in_seconds, fade_out_seconds) = if matches!(kind, "video" | "composition") {
        (
            fade_seconds(map, "fadeIn", &what)?,
            fade_seconds(map, "fadeOut", &what)?,
        )
    } else {
        (0.0, 0.0)
    };
    Ok(Item::Image(Box::new(Layer {
        track_id: string(map, "trackId", &what)?.to_string(),
        from: whole_frames(map, "from", &what)?,
        duration_in_frames: whole_frames(map, "durationInFrames", &what)?,
        content,
        source_size,
        transform,
        transform_3d,
        crop,
        blend_mode,
        effects: effects(map, &what, warnings)?,
        layer_styles,
        is_guide,
        auto_orient,
        time_remap,
        parent,
        motion_layers: parse_motion_layers_with_warnings(map, &what, warnings).map_err(refuse)?,
        motion_modifiers: parse_motion_modifiers_with_warnings(map, &what, warnings)
            .map_err(refuse)?,
        pin,
        live: live.transform,
        live_effects: live.effects,
        fade_in_seconds,
        fade_out_seconds,
        metadata: opt_metadata(map),
        track_matte: parse_track_matte(map, &what)?,
        control_overrides: if kind == "composition" {
            control_overrides(map, &what)?
        } else {
            std::collections::BTreeMap::new()
        },
        id,
    })))
}

/// The item's `trackMatte` (absent or `null`: none). Any `layerId` is kept: a name that is no layer of the composition
/// (or the layer itself) shows the layer with no matte.
fn parse_track_matte(
    map: &Map<String, Value>,
    what: &str,
) -> Result<Option<TrackMatte>, ProjectError> {
    let Some(v) = map.get("trackMatte").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let mwhat = format!("{what}'s trackMatte");
    let m = object(v, &mwhat)?;
    let layer_id = string(m, "layerId", &mwhat)?.to_string();
    let mode = match m.get("mode") {
        None | Some(Value::Null) => TrackMatteMode::Alpha,
        Some(v) => v
            .as_str()
            .and_then(TrackMatteMode::from_str_id)
            .ok_or_else(|| refuse(format!("{mwhat} has unknown `mode: {v}`")))?,
    };
    Ok(Some(TrackMatte { layer_id, mode }))
}

fn track(value: &Value, warnings: &mut Vec<String>) -> Result<Track, ProjectError> {
    let map = object(value, "a track")?;
    let id = string(map, "id", "a track")?.to_string();
    let what = format!("the track `{id}`");
    warn_unknown_keys(map, TRACK_KEYS, &what, warnings);
    Ok(Track {
        order: number(map, "order", &what)?.unwrap_or(0.0),
        visible: flag(map, "visible", &what)?.unwrap_or(true),
        solo: flag(map, "solo", &what)?.unwrap_or(false),
        muted: flag(map, "muted", &what)?.unwrap_or(false),
        volume: number(map, "volume", &what)?.unwrap_or(0.0),
        routing: routing(map, &what, warnings)?,
        id,
    })
}

fn transition(value: &Value, warnings: &mut Vec<String>) -> Result<Transition, ProjectError> {
    let map = object(value, "a transition")?;
    let id = string(map, "id", "a transition")?.to_string();
    let what = format!("the transition `{id}`");
    warn_unknown_keys(map, TRANSITION_KEYS, &what, warnings);
    let presentation = string(map, "presentation", &what)?.to_string();
    if !is_supported_transition(&presentation) {
        return Err(refuse(format!(
            "{what} is an unknown transition `{presentation}`"
        )));
    }
    let bezier = match map.get("bezierPoints") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let b = object(v, &what)?;
            let n = |k: &str| required_number(b, k, &what);
            Some(Bezier {
                x1: n("x1")?,
                y1: n("y1")?,
                x2: n("x2")?,
                y2: n("y2")?,
            })
        }
    };
    let timing = match map.get("timing").and_then(Value::as_str) {
        None | Some("linear") | Some("spring") => Timing::Linear,
        Some("ease-in") => Timing::EaseIn,
        Some("ease-out") => Timing::EaseOut,
        Some("ease-in-out") => Timing::EaseInOut,
        Some("cubic-bezier") => Timing::CubicBezier(bezier),
        Some(other) => {
            return Err(refuse(format!(
                "{what} has the timing `{other}`, which 0.1.11 does not have"
            )));
        }
    };
    let direction = match map.get("direction") {
        None | Some(Value::Null) => {
            if presentation == "edgeWipe" {
                2
            } else {
                0
            }
        }
        Some(v) => match v.as_str() {
            Some("from-left") => 0,
            Some("from-right") => 1,
            Some("from-top") => 2,
            Some("from-bottom") => 3,
            _ => {
                return Err(refuse(format!(
                    "{what} has the direction {v}, which 0.1.11 does not have"
                )));
            }
        },
    };
    let mut properties = BTreeMap::new();
    if let Some(p) = map.get("properties").filter(|v| !v.is_null()) {
        for (key, v) in object(p, &what)? {
            let property = match v {
                Value::Null => continue,
                Value::Number(n) => TransitionProperty::Number(n.as_f64().unwrap_or_default()),
                Value::Array(list) if list.iter().all(|e| e.is_number() || e.is_null()) => {
                    TransitionProperty::List(list.iter().map(Value::as_f64).collect())
                }
                v => {
                    return Err(refuse(format!(
                        "{what} has the property `{key}: {v}`, which v2 does not read yet"
                    )));
                }
            };
            properties.insert(key.clone(), property);
        }
    }
    Ok(Transition {
        presentation,
        timing,
        left_clip_id: string(map, "leftClipId", &what)?.to_string(),
        right_clip_id: string(map, "rightClipId", &what)?.to_string(),
        track_id: string(map, "trackId", &what)?.to_string(),
        duration_in_frames: required_number(map, "durationInFrames", &what)?,
        direction,
        alignment: number(map, "alignment", &what)?,
        properties,
        id,
    })
}

fn composition(
    value: &Value,
    warnings: &mut Vec<String>,
) -> Result<(String, Composition), ProjectError> {
    let map = object(value, "a composition")?;
    let id = string(map, "id", "a composition")?.to_string();
    let what = format!("the composition `{id}`");
    warn_unknown_keys(map, COMPOSITION_KEYS, &what, warnings);
    let controls = composition_controls(map.get("compositionControls"), &what)?;
    let background = match map.get("backgroundColor") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str().and_then(hex_colour).ok_or_else(|| {
            refuse(format!(
                "{what} has background colour {v} that is not #rrggbb, which v2 does not read yet"
            ))
        })?),
    };
    let bus_audio_eq = map
        .get("busAudioEq")
        .filter(|v| !v.is_null())
        .and_then(audio_eq_from_value);
    let timeline = timeline_body(map, &what, true, None, warnings)?;
    Ok((
        id,
        Composition {
            timeline,
            fps: required_number(map, "fps", &what)?,
            duration_in_frames: whole_frames(map, "durationInFrames", &what)?,
            width: required_number(map, "width", &what)?,
            height: required_number(map, "height", &what)?,
            background,
            bus_audio_eq,
            controls,
        },
    ))
}

/// `compositionControls`: `{ version: 1, controls: [{ id, name, targetItemId, property, kind,
/// defaultValue }] }`, the controls a Motion Graphics Template promotes.
fn composition_controls(
    v: Option<&Value>,
    what: &str,
) -> Result<Vec<crate::template::PromotedControl>, ProjectError> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let map = v.as_object().ok_or_else(|| {
        refuse(format!(
            "{what} has template controls that are not a `{{ version, controls }}` object"
        ))
    })?;
    match map.get("version").and_then(Value::as_u64) {
        Some(1) => {}
        other => {
            return Err(refuse(format!(
                "{what} has controls of version {other:?}, which v2 does not read"
            )));
        }
    }
    let list = map
        .get("controls")
        .and_then(Value::as_array)
        .ok_or_else(|| refuse(format!("{what} has controls with no `controls` list")))?;
    let mut out: Vec<crate::template::PromotedControl> = Vec::new();
    for entry in list {
        let control = object(entry, what)?;
        let id = string(control, "id", what)?.to_string();
        let key = string(control, "property", what)?;
        let property = crate::template::parse_property(key).ok_or_else(|| {
            refuse(format!(
                "{what} promotes `{key}` in the control `{id}`, which a template cannot promote"
            ))
        })?;
        let kind = control
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if kind != crate::template::kind_key(&property) {
            return Err(refuse(format!(
                "{what}: the control `{id}` is of kind `{kind}`, not the kind of `{key}`"
            )));
        }
        let default_value = control
            .get("defaultValue")
            .and_then(control_value_of)
            .and_then(|v| v.to_property(property.kind()))
            .ok_or_else(|| {
                refuse(format!(
                    "{what}: the control `{id}` has a default that does not fit `{key}`"
                ))
            })?;
        if out.iter().any(|c| c.id == id) {
            return Err(refuse(format!("{what} has two controls `{id}`")));
        }
        out.push(crate::template::PromotedControl {
            id,
            name: control
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            target_item_id: string(control, "targetItemId", what)?.to_string(),
            property,
            default_value,
        });
    }
    Ok(out)
}

fn composition_controls_to_value(controls: &[crate::template::PromotedControl]) -> Value {
    let list: Vec<Value> = controls
        .iter()
        .map(|c| {
            json!({
                "id": c.id,
                "name": c.name,
                "targetItemId": c.target_item_id,
                "property": crate::template::property_key(&c.property).unwrap_or_default(),
                "kind": crate::template::kind_key(&c.property),
                "defaultValue": crate::template::ControlValue::from_property(&c.default_value)
                    .map_or(Value::Null, |v| control_value_to_json(&v)),
            })
        })
        .collect();
    json!({ "version": 1, "controls": list })
}

pub(crate) fn control_value_of(v: &Value) -> Option<crate::template::ControlValue> {
    use crate::template::ControlValue;
    Some(match v {
        Value::String(s) => ControlValue::Text(s.clone()),
        Value::Bool(b) => ControlValue::Bool(*b),
        Value::Number(n) => ControlValue::Number(n.as_f64()?),
        Value::Array(list) => ControlValue::Numbers(
            list.iter()
                .map(Value::as_f64)
                .collect::<Option<Vec<f64>>>()?,
        ),
        _ => return None,
    })
}

pub(crate) fn control_value_to_json(v: &crate::template::ControlValue) -> Value {
    use crate::template::ControlValue;
    match v {
        ControlValue::Text(s) => Value::String(s.clone()),
        ControlValue::Number(n) => json!(n),
        ControlValue::Bool(b) => Value::Bool(*b),
        ControlValue::Numbers(list) => json!(list),
    }
}

fn control_overrides(
    map: &Map<String, Value>,
    what: &str,
) -> Result<std::collections::BTreeMap<String, crate::template::ControlValue>, ProjectError> {
    let mut out = std::collections::BTreeMap::new();
    let Some(v) = map
        .get("compositionControlOverrides")
        .filter(|v| !v.is_null())
    else {
        return Ok(out);
    };
    let entries = v.as_object().ok_or_else(|| {
        refuse(format!(
            "{what} has `compositionControlOverrides` that is not an object"
        ))
    })?;
    for (id, value) in entries {
        let value = control_value_of(value).ok_or_else(|| {
            refuse(format!(
                "{what} overrides the control `{id}` with {value}, which is not a control value"
            ))
        })?;
        out.insert(id.clone(), value);
    }
    Ok(out)
}

fn timeline_body(
    map: &Map<String, Value>,
    what: &str,
    nested: bool,
    mut memo: Option<&mut ReadMemo>,
    warnings: &mut Vec<String>,
) -> Result<Timeline, ProjectError> {
    let list = |key: &str| -> Result<&Vec<Value>, ProjectError> {
        map.get(key)
            .and_then(Value::as_array)
            .ok_or_else(|| refuse(format!("{what} has no `{key}` list")))
    };
    let mut keyframes = HashMap::new();
    if let Some(entries) = map.get("keyframes").filter(|v| !v.is_null()) {
        let mut seen = std::collections::HashSet::new();
        for entry in entries
            .as_array()
            .ok_or_else(|| refuse(format!("{what}'s `keyframes` is not a list")))?
        {
            let kept = entry
                .get("itemId")
                .and_then(Value::as_str)
                .and_then(|id| memo.as_ref()?.keyframes.get(id))
                .filter(|(json, _, _)| json == entry)
                .map(|(_, lanes, w)| (lanes.clone(), w.clone()));
            let (id, lanes) = match kept {
                Some((lanes, cached_warnings)) => {
                    warnings.extend(cached_warnings);
                    (
                        entry["itemId"].as_str().unwrap_or_default().to_owned(),
                        lanes,
                    )
                }
                None => {
                    let mut entry_warnings = Vec::new();
                    let (id, lanes) =
                        parse_item_keyframes_with_warnings(entry, &mut entry_warnings)
                            .map_err(refuse)?;
                    warnings.extend(entry_warnings.iter().cloned());
                    if let Some(m) = memo.as_deref_mut() {
                        m.keyframes
                            .insert(id.clone(), (entry.clone(), lanes.clone(), entry_warnings));
                    }
                    (id, lanes)
                }
            };
            seen.insert(id.clone());
            keyframes.insert(id, lanes);
        }
        if let Some(m) = memo.as_deref_mut() {
            m.keyframes.retain(|id, _| seen.contains(id));
        }
    }
    let tracks = list("tracks")?
        .iter()
        .map(|v| track(v, warnings))
        .collect::<Result<Vec<_>, _>>()?;
    let mut layers = Vec::new();
    let mut masks = Vec::new();
    let mut controllers = Vec::new();
    let mut adjustments = Vec::new();
    let mut audio = Vec::new();
    let mut last_end = 0i64;
    let mut seen_items = std::collections::HashSet::new();
    for entry in list("items")? {
        let parsed = if !nested
            && let Some(id) = entry.get("id").and_then(Value::as_str)
            && let Some((json, cached, w)) = memo.as_ref().and_then(|m| m.items.get(id))
            && json == entry
        {
            warnings.extend(w.iter().cloned());
            seen_items.insert(id.to_owned());
            cached.clone()
        } else {
            let mut item_warnings = Vec::new();
            let parsed = item(entry, nested, &mut item_warnings)?;
            warnings.extend(item_warnings.iter().cloned());
            if !nested
                && let Some(m) = memo.as_deref_mut()
                && let Some(id) = entry.get("id").and_then(Value::as_str)
            {
                seen_items.insert(id.to_owned());
                m.items.insert(
                    id.to_owned(),
                    (entry.clone(), parsed.clone(), item_warnings),
                );
            }
            parsed
        };
        let (from, duration) = match &parsed {
            Item::Image(l) => (l.from, l.duration_in_frames),
            Item::Mask(m) => (m.from, m.duration_in_frames),
            Item::Controller(c) => (c.from, c.duration_in_frames),
            Item::Adjustment(a) => (a.from, a.duration_in_frames),
            Item::Audio(a) => (a.from, a.duration_in_frames),
        };
        last_end = last_end.max(from + duration);
        match parsed {
            Item::Image(l) => layers.push(*l),
            Item::Mask(m) => masks.push(m),
            Item::Controller(c) => controllers.push(c),
            Item::Adjustment(a) => adjustments.push(a),
            Item::Audio(a) => audio.push(a),
        }
    }
    if !nested && let Some(m) = memo {
        m.items.retain(|id, _| seen_items.contains(id));
    }
    let mut transitions = Vec::new();
    if let Some(entries) = map.get("transitions").filter(|v| !v.is_null()) {
        for v in entries
            .as_array()
            .ok_or_else(|| refuse(format!("{what}'s `transitions` is not a list")))?
        {
            transitions.push(transition(v, warnings)?);
        }
    }
    let windows = resolve_windows(&transitions, &|id| {
        layers
            .iter()
            .find(|l| l.id == id)
            .map(|l| (l.from as f64, l.duration_in_frames as f64))
            .or_else(|| {
                audio
                    .iter()
                    .find(|a| a.id == id)
                    .map(|a| (a.from as f64, a.duration_in_frames as f64))
            })
    });
    let mut audio_buses = Vec::new();
    if !nested && let Some(entries) = map.get("audioBuses").filter(|v| !v.is_null()) {
        for v in entries
            .as_array()
            .ok_or_else(|| refuse(format!("{what}'s `audioBuses` is not a list")))?
        {
            audio_buses.push(audio_bus(v, warnings)?);
        }
    }
    let timeline = Timeline {
        tracks,
        layers,
        masks,
        controllers,
        keyframes,
        transitions,
        windows,
        adjustments,
        audio,
        last_end,
        audio_buses,
    };
    validate_timeline(&timeline, what)?;
    Ok(timeline)
}

fn hex_rgb(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn hex_rgba(c: [u8; 4]) -> String {
    if c[3] == 255 {
        format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
    } else {
        format!("#{:02x}{:02x}{:02x}{:02x}", c[0], c[1], c[2], c[3])
    }
}

fn metadata_to_value(m: &MetadataValue) -> Value {
    match m {
        MetadataValue::Null => Value::Null,
        MetadataValue::Bool(b) => Value::Bool(*b),
        MetadataValue::Number(n) => json!(*n),
        MetadataValue::String(s) => Value::String(s.clone()),
        MetadataValue::Array(arr) => Value::Array(arr.iter().map(metadata_to_value).collect()),
        MetadataValue::Object(obj) => {
            let mut map = Map::new();
            for (k, v) in obj {
                map.insert(k.clone(), metadata_to_value(v));
            }
            Value::Object(map)
        }
    }
}

fn transform_props_to_value(t: &TransformProperties) -> Value {
    let mut m = Map::new();
    if let Some(v) = t.x {
        m.insert("x".into(), json!(v));
    }
    if let Some(v) = t.y {
        m.insert("y".into(), json!(v));
    }
    if let Some(v) = t.width {
        m.insert("width".into(), json!(v));
    }
    if let Some(v) = t.height {
        m.insert("height".into(), json!(v));
    }
    if let Some(v) = t.anchor_x {
        m.insert("anchorX".into(), json!(v));
    }
    if let Some(v) = t.anchor_y {
        m.insert("anchorY".into(), json!(v));
    }
    if let Some(v) = t.rotation {
        m.insert("rotation".into(), json!(v));
    }
    if t.flip_horizontal {
        m.insert("flipHorizontal".into(), Value::Bool(true));
    }
    if t.flip_vertical {
        m.insert("flipVertical".into(), Value::Bool(true));
    }
    if let Some(v) = t.opacity {
        m.insert("opacity".into(), json!(v));
    }
    if let Some(v) = t.corner_radius {
        m.insert("cornerRadius".into(), json!(v));
    }
    if let Some(v) = t.aspect_ratio_locked {
        m.insert("aspectRatioLocked".into(), Value::Bool(v));
    }
    Value::Object(m)
}

fn reference_to_value(r: &Reference) -> Value {
    json!({
        "x": r.x,
        "y": r.y,
        "width": r.width,
        "height": r.height,
        "rotation": r.rotation,
        "anchorX": r.anchor_x,
        "anchorY": r.anchor_y,
        "flipHorizontal": r.flip_horizontal,
        "flipVertical": r.flip_vertical,
    })
}

fn binding_to_value(b: &Binding) -> Value {
    let mut m = Map::new();
    if let Some(p) = &b.parent {
        m.insert("parentItemId".into(), Value::String(p.clone()));
    }
    if let Some(pr) = &b.parent_reference {
        m.insert("parentReference".into(), reference_to_value(pr));
    }
    m.insert(
        "childLocalReference".into(),
        reference_to_value(&b.child_local),
    );
    m.insert(
        "childWorldReference".into(),
        reference_to_value(&b.child_world),
    );
    Value::Object(m)
}

fn crop_to_value(c: &CropSettings) -> Value {
    let mut m = Map::new();
    if let Some(v) = c.left {
        m.insert("left".into(), json!(v));
    }
    if let Some(v) = c.right {
        m.insert("right".into(), json!(v));
    }
    if let Some(v) = c.top {
        m.insert("top".into(), json!(v));
    }
    if let Some(v) = c.bottom {
        m.insert("bottom".into(), json!(v));
    }
    if let Some(v) = c.softness {
        m.insert("softness".into(), json!(v));
    }
    if let Some(v) = c.refit {
        m.insert("refit".into(), Value::Bool(v));
    }
    Value::Object(m)
}

fn effects_to_value(effects: &[Effect]) -> Value {
    Value::Array(
        effects
            .iter()
            .map(|e| {
                let mut params = Map::new();
                for (k, v) in &e.params {
                    let pv = match v {
                        Param::Number(n) => json!(*n),
                        Param::Bool(b) => Value::Bool(*b),
                        Param::Text(s) => Value::String(s.clone()),
                    };
                    params.insert(k.clone(), pv);
                }
                json!({
                    "id": e.id,
                    "enabled": true,
                    "effect": {
                        "type": "gpu-effect",
                        "gpuEffectType": e.kind,
                        "params": params,
                    }
                })
            })
            .collect(),
    )
}

fn layer_styles_to_value(styles: &[LayerStyle]) -> Value {
    Value::Array(
        styles
            .iter()
            .map(|s| {
                let pos = match s.stroke_position {
                    StrokePosition::Outside => "outside",
                    StrokePosition::Inside => "inside",
                    StrokePosition::Center => "center",
                };
                let spread_or_choke_key = if matches!(
                    s.kind,
                    LayerStyleKind::InnerShadow | LayerStyleKind::InnerGlow
                ) {
                    "choke"
                } else {
                    "spread"
                };
                json!({
                    "id": s.id,
                    "kind": s.kind.as_str(),
                    "enabled": s.enabled,
                    "color": hex_rgba(s.color),
                    "secondaryColor": hex_rgba(s.secondary_color),
                    "opacity": s.opacity,
                    "angle": s.angle_deg,
                    "distance": s.distance,
                    spread_or_choke_key: s.spread_or_choke,
                    "size": s.size,
                    "soften": s.soften,
                    "depth": s.depth,
                    "altitude": s.altitude_deg,
                    "position": pos,
                })
            })
            .collect(),
    )
}

fn path_vertices_to_value(verts: &[MaskVertex]) -> Value {
    Value::Array(
        verts
            .iter()
            .map(|v| {
                json!({
                    "position": [v.position[0], v.position[1]],
                    "inHandle": [v.in_handle[0], v.in_handle[1]],
                    "outHandle": [v.out_handle[0], v.out_handle[1]],
                })
            })
            .collect(),
    )
}

fn easing_name(e: Easing) -> &'static str {
    match e {
        Easing::Linear => "linear",
        Easing::EaseIn => "ease-in",
        Easing::EaseOut => "ease-out",
        Easing::EaseInOut => "ease-in-out",
        Easing::Hold => "hold",
        Easing::CubicBezier => "cubic-bezier",
        Easing::Spring => "spring",
    }
}

fn property_value_to_value(v: &PropertyValue) -> Value {
    match v {
        PropertyValue::Scalar(s) => json!(*s),
        PropertyValue::Vec2([x, y]) => json!({ "x": x, "y": y }),
        PropertyValue::Vec3([x, y, z]) => json!([x, y, z]),
        PropertyValue::ColorRgba([r, g, b, a]) => json!([r, g, b, a]),
        PropertyValue::Path(pts) => path_vertices_to_value(pts),
        PropertyValue::Bool(b) => Value::Bool(*b),
        PropertyValue::Enum(s) => Value::String(s.clone()),
        PropertyValue::Text(s) => Value::String(s.clone()),
    }
}

fn keyframe_to_value(k: &UnifiedKeyframe) -> Value {
    let mut m = Map::new();
    m.insert("frame".into(), json!(k.frame));
    m.insert("value".into(), property_value_to_value(&k.value));
    m.insert("easing".into(), Value::String(easing_name(k.easing).into()));
    if let Some(cfg) = &k.config {
        let mut cm = Map::new();
        cm.insert("type".into(), Value::String(easing_name(cfg.kind).into()));
        if let Some(b) = &cfg.bezier {
            cm.insert(
                "bezier".into(),
                json!({ "x1": b.x1, "y1": b.y1, "x2": b.x2, "y2": b.y2 }),
            );
        }
        if let Some(s) = &cfg.spring {
            cm.insert(
                "spring".into(),
                json!({ "tension": s.tension, "friction": s.friction, "mass": s.mass }),
            );
        }
        m.insert("easingConfig".into(), Value::Object(cm));
    }
    if k.ease_in.is_some() || k.ease_out.is_some() {
        let mut te = Map::new();
        if let Some(h) = &k.ease_in {
            te.insert(
                "in".into(),
                json!({ "speed": h.speed, "influence": h.influence }),
            );
        }
        if let Some(h) = &k.ease_out {
            te.insert(
                "out".into(),
                json!({ "speed": h.speed, "influence": h.influence }),
            );
        }
        m.insert("temporalEase".into(), Value::Object(te));
    }
    if let Some(sp) = &k.spatial {
        let mut sm = Map::new();
        if let Some(it) = sp.in_tangent {
            sm.insert("inTangent".into(), json!([it[0], it[1]]));
        }
        if let Some(ot) = sp.out_tangent {
            sm.insert("outTangent".into(), json!([ot[0], ot[1]]));
        }
        m.insert("spatial".into(), Value::Object(sm));
    }
    Value::Object(m)
}

fn keyframes_to_value(item_id: &str, k: &ItemKeyframes) -> Value {
    let lanes: Vec<Value> = k
        .lanes
        .iter()
        .map(|lane| {
            json!({
                "property": PropertyRegistry::canonical_key(&lane.property),
                "keyframes": lane.keyframes.iter().map(keyframe_to_value).collect::<Vec<_>>(),
            })
        })
        .collect();
    let links: Vec<Value> = k
        .links
        .iter()
        .map(|l| {
            json!({
                "type": "link",
                "targetProperty": PropertyRegistry::canonical_key(&l.target),
                "sourceItemId": l.source_item,
                "sourceProperty": l.source.as_ref().map_or_else(String::new, PropertyRegistry::canonical_key),
                "enabled": l.enabled,
                "timeOffsetFrames": l.offset,
            })
        })
        .collect();
    let expressions: Vec<Value> = k
        .expressions
        .iter()
        .map(|e| {
            let mut m = json!({
                "type": "expression",
                "targetProperty": PropertyRegistry::canonical_key(&e.target),
                "source": e.source(),
                "enabled": e.enabled,
            });
            if e.language() == crate::graph::Language::AfterEffects
                && let Some(m) = m.as_object_mut()
            {
                m.insert(
                    "language".into(),
                    Value::String(EXPRESSION_LANGUAGE_AE.into()),
                );
            }
            m
        })
        .collect();
    let mut out = json!({
        "itemId": item_id,
        "lanes": lanes,
        "links": links,
        "expressions": expressions,
    });
    if !k.controls.is_empty()
        && let Some(m) = out.as_object_mut()
    {
        m.insert(
            "controls".into(),
            Value::Array(k.controls.iter().map(control_to_value).collect()),
        );
    }
    out
}

fn speed_curve_to_value(curve: &SpeedCurve) -> Value {
    let keys: Vec<Value> = curve
        .keys
        .iter()
        .map(|k| {
            let mut m = Map::new();
            m.insert("frame".into(), json!(k.frame));
            m.insert("speed".into(), json!(k.speed));
            if let Some(e) = k.ease {
                let s = match e {
                    Ease::Linear => "linear",
                    Ease::Smooth => "smooth",
                    Ease::EaseIn => "ease-in",
                    Ease::EaseOut => "ease-out",
                };
                m.insert("ease".into(), Value::String(s.into()));
            }
            if let Some(sl) = k.ease_slice {
                m.insert(
                    "easeSlice".into(),
                    json!({ "offset": sl.offset, "length": sl.length, "from": sl.from, "to": sl.to }),
                );
            }
            Value::Object(m)
        })
        .collect();
    json!({ "keys": keys })
}

fn shape_kind_fields(m: &mut Map<String, Value>, shape: &MaskShapeKind) {
    match shape {
        MaskShapeKind::Rectangle => {
            m.insert("shapeType".into(), Value::String("rectangle".into()));
        }
        MaskShapeKind::Ellipse => {
            m.insert("shapeType".into(), Value::String("ellipse".into()));
        }
        MaskShapeKind::Circle => {
            m.insert("shapeType".into(), Value::String("circle".into()));
        }
        MaskShapeKind::Triangle(d) => {
            m.insert("shapeType".into(), Value::String("triangle".into()));
            let ds = match d {
                TriangleDirection::Up => "up",
                TriangleDirection::Down => "down",
                TriangleDirection::Left => "left",
                TriangleDirection::Right => "right",
            };
            m.insert("direction".into(), Value::String(ds.into()));
        }
        MaskShapeKind::Star {
            points,
            inner_radius,
        } => {
            m.insert("shapeType".into(), Value::String("star".into()));
            m.insert("points".into(), json!(*points));
            m.insert("innerRadius".into(), json!(*inner_radius));
        }
        MaskShapeKind::Polygon { points } => {
            m.insert("shapeType".into(), Value::String("polygon".into()));
            m.insert("points".into(), json!(*points));
        }
        MaskShapeKind::Heart => {
            m.insert("shapeType".into(), Value::String("heart".into()));
        }
        MaskShapeKind::Path(verts) => {
            m.insert("shapeType".into(), Value::String("path".into()));
            m.insert("pathVertices".into(), path_vertices_to_value(verts));
        }
    }
}

fn motion_layers_to_value(layers: &[MotionAnimationLayer]) -> Value {
    Value::Array(
        layers
            .iter()
            .map(|l| {
                json!({
                    "enabled": l.enabled,
                    "tracks": l.tracks.iter().map(|t| {
                        let blend = match t.blend {
                            MotionLayerBlendMode::Add => "add",
                            MotionLayerBlendMode::Multiply => "multiply",
                        };
                        json!({
                            "property": PropertyRegistry::canonical_key(&t.property),
                            "blend": blend,
                            "keyframes": t.keyframes.iter().map(keyframe_to_value).collect::<Vec<_>>(),
                        })
                    }).collect::<Vec<_>>(),
                })
            })
            .collect(),
    )
}

fn motion_modifiers_to_value(mods: &[MotionModifier]) -> Value {
    Value::Array(
        mods.iter()
            .map(|mm| {
                let kind = match mm.kind {
                    MotionModifierKind::FloatDrift => "float-drift",
                    MotionModifierKind::BreathPulse => "breath-pulse",
                    MotionModifierKind::MicroShake => "micro-shake",
                    MotionModifierKind::Sway => "sway",
                    MotionModifierKind::Spin => "spin",
                };
                let mut m = Map::new();
                m.insert("type".into(), Value::String(kind.into()));
                m.insert("enabled".into(), Value::Bool(mm.enabled));
                m.insert("amplitude".into(), json!(mm.amplitude));
                m.insert("frequency".into(), json!(mm.frequency));
                m.insert("phaseFrames".into(), json!(mm.phase_frames));
                m.insert("seed".into(), json!(mm.seed));
                let cg = &mm.channel_gains;
                if cg.x.is_some()
                    || cg.y.is_some()
                    || cg.width.is_some()
                    || cg.height.is_some()
                    || cg.rotation.is_some()
                    || cg.opacity.is_some()
                {
                    let mut cgm = Map::new();
                    if let Some(v) = cg.x {
                        cgm.insert("x".into(), json!(v));
                    }
                    if let Some(v) = cg.y {
                        cgm.insert("y".into(), json!(v));
                    }
                    if let Some(v) = cg.width {
                        cgm.insert("width".into(), json!(v));
                    }
                    if let Some(v) = cg.height {
                        cgm.insert("height".into(), json!(v));
                    }
                    if let Some(v) = cg.rotation {
                        cgm.insert("rotation".into(), json!(v));
                    }
                    if let Some(v) = cg.opacity {
                        cgm.insert("opacity".into(), json!(v));
                    }
                    m.insert("channelGains".into(), Value::Object(cgm));
                }
                Value::Object(m)
            })
            .collect(),
    )
}

fn eq_band_str(t: EqBandType) -> &'static str {
    match t {
        EqBandType::LowShelf => "low-shelf",
        EqBandType::Peaking => "peaking",
        EqBandType::HighShelf => "high-shelf",
        EqBandType::HighPass => "high-pass",
        EqBandType::LowPass => "low-pass",
        EqBandType::Notch => "notch",
    }
}

fn font_weight_name(w: u16) -> &'static str {
    match w {
        500 => "medium",
        600 => "semibold",
        700 => "bold",
        _ => "normal",
    }
}

fn text_motion_effect_to_value(eff: &TextMotionEffect) -> Value {
    let order = match eff.order {
        TextMotionOrder::Forward => "forward",
        TextMotionOrder::Backward => "backward",
        TextMotionOrder::Center => "center",
        TextMotionOrder::Random => "random",
    };
    let easing = match eff.easing {
        TextMotionEasing::Linear => "linear",
        TextMotionEasing::EaseIn => "ease-in",
        TextMotionEasing::EaseOut => "ease-out",
        TextMotionEasing::EaseInOut => "ease-in-out",
        TextMotionEasing::Overshoot => "overshoot",
    };
    let mut m = Map::new();
    m.insert(
        "presetId".into(),
        Value::String(eff.preset_id.as_str().into()),
    );
    m.insert("durationFrames".into(), json!(eff.duration_frames));
    m.insert("staggerFrames".into(), json!(eff.stagger_frames));
    m.insert("intensity".into(), json!(eff.intensity));
    m.insert("order".into(), Value::String(order.into()));
    m.insert("easing".into(), Value::String(easing.into()));
    m.insert("seed".into(), json!(eff.seed));
    if let Some(unit) = eff.unit {
        let u = match unit {
            TextMotionUnit::Character => "character",
            TextMotionUnit::Word => "word",
            TextMotionUnit::Line => "line",
            TextMotionUnit::WholeClip => "whole-clip",
        };
        m.insert("unit".into(), Value::String(u.into()));
    }
    m.insert("offsetFrames".into(), json!(eff.offset_frames));
    Value::Object(m)
}

fn text_motion_to_value(spec: &TextMotionSpec) -> Value {
    let mut m = Map::new();
    if let Some(eff) = &spec.r#in {
        m.insert("in".into(), text_motion_effect_to_value(eff));
    }
    if let Some(eff) = &spec.out {
        m.insert("out".into(), text_motion_effect_to_value(eff));
    }
    if let Some(eff) = &spec.r#loop {
        m.insert("loop".into(), text_motion_effect_to_value(eff));
    }
    Value::Object(m)
}

fn audio_ducking_to_value(d: &AudioDuckingSettings) -> Value {
    json!({
        "enabled": d.enabled,
        "targetGainDb": d.target_gain_db,
        "thresholdDb": d.threshold_db,
        "attackMs": d.attack_ms,
        "releaseMs": d.release_ms,
        "triggerTrackIds": d.trigger_track_ids,
    })
}

fn insert_audio_fade_fields(
    m: &mut Map<String, Value>,
    fade_in: (f64, f64, f64),
    fade_out: (f64, f64, f64),
) {
    if fade_in.0 > 0.0 || fade_in.1 != 0.0 || (fade_in.2 - 0.52).abs() > 1e-9 {
        m.insert("audioFadeIn".into(), json!(fade_in.0));
        if fade_in.1 != 0.0 {
            m.insert("audioFadeInCurve".into(), json!(fade_in.1));
        }
        if (fade_in.2 - 0.52).abs() > 1e-9 {
            m.insert("audioFadeInCurveX".into(), json!(fade_in.2));
        }
    }
    if fade_out.0 > 0.0 || fade_out.1 != 0.0 || (fade_out.2 - 0.52).abs() > 1e-9 {
        m.insert("audioFadeOut".into(), json!(fade_out.0));
        if fade_out.1 != 0.0 {
            m.insert("audioFadeOutCurve".into(), json!(fade_out.1));
        }
        if (fade_out.2 - 0.52).abs() > 1e-9 {
            m.insert("audioFadeOutCurveX".into(), json!(fade_out.2));
        }
    }
}

fn insert_eq_fields(m: &mut Map<String, Value>, eq: &AudioEqSettings, prefix: &str) {
    let k = |name: &str| format!("{prefix}{name}");
    m.insert(k("Enabled"), Value::Bool(eq.enabled));
    m.insert(k("OutputGainDb"), json!(eq.output_gain_db));
    m.insert(k("Band1Enabled"), Value::Bool(eq.band1_enabled));
    m.insert(
        k("Band1Type"),
        Value::String(eq_band_str(eq.band1_type).into()),
    );
    m.insert(k("Band1FrequencyHz"), json!(eq.band1_freq_hz));
    m.insert(k("Band1GainDb"), json!(eq.band1_gain_db));
    m.insert(k("Band1Q"), json!(eq.band1_q));
    m.insert(k("Band1SlopeDb"), json!(eq.band1_slope_db));
    m.insert(k("LowCutEnabled"), Value::Bool(eq.low_cut_enabled));
    m.insert(k("LowCutFrequencyHz"), json!(eq.low_cut_freq_hz));
    m.insert(k("LowCutSlopeDb"), json!(eq.low_cut_slope_db));
    m.insert(k("LowEnabled"), Value::Bool(eq.low_enabled));
    m.insert(k("LowType"), Value::String(eq_band_str(eq.low_type).into()));
    m.insert(k("LowFrequencyHz"), json!(eq.low_freq_hz));
    m.insert(k("LowGainDb"), json!(eq.low_gain_db));
    m.insert(k("LowQ"), json!(eq.low_q));
    m.insert(k("LowMidEnabled"), Value::Bool(eq.low_mid_enabled));
    m.insert(
        k("LowMidType"),
        Value::String(eq_band_str(eq.low_mid_type).into()),
    );
    m.insert(k("LowMidFrequencyHz"), json!(eq.low_mid_freq_hz));
    m.insert(k("LowMidGainDb"), json!(eq.low_mid_gain_db));
    m.insert(k("LowMidQ"), json!(eq.low_mid_q));
    m.insert(k("MidGainDb"), json!(eq.mid_gain_db));
    m.insert(k("HighMidEnabled"), Value::Bool(eq.high_mid_enabled));
    m.insert(
        k("HighMidType"),
        Value::String(eq_band_str(eq.high_mid_type).into()),
    );
    m.insert(k("HighMidFrequencyHz"), json!(eq.high_mid_freq_hz));
    m.insert(k("HighMidGainDb"), json!(eq.high_mid_gain_db));
    m.insert(k("HighMidQ"), json!(eq.high_mid_q));
    m.insert(k("HighEnabled"), Value::Bool(eq.high_enabled));
    m.insert(
        k("HighType"),
        Value::String(eq_band_str(eq.high_type).into()),
    );
    m.insert(k("HighFrequencyHz"), json!(eq.high_freq_hz));
    m.insert(k("HighGainDb"), json!(eq.high_gain_db));
    m.insert(k("HighQ"), json!(eq.high_q));
    m.insert(k("Band6Enabled"), Value::Bool(eq.band6_enabled));
    m.insert(
        k("Band6Type"),
        Value::String(eq_band_str(eq.band6_type).into()),
    );
    m.insert(k("Band6FrequencyHz"), json!(eq.band6_freq_hz));
    m.insert(k("Band6GainDb"), json!(eq.band6_gain_db));
    m.insert(k("Band6Q"), json!(eq.band6_q));
    m.insert(k("Band6SlopeDb"), json!(eq.band6_slope_db));
    m.insert(k("HighCutEnabled"), Value::Bool(eq.high_cut_enabled));
    m.insert(k("HighCutFrequencyHz"), json!(eq.high_cut_freq_hz));
    m.insert(k("HighCutSlopeDb"), json!(eq.high_cut_slope_db));
}

fn layer_to_value(l: &Layer) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), Value::String(l.id.clone()));
    m.insert("trackId".into(), Value::String(l.track_id.clone()));
    m.insert("from".into(), json!(l.from));
    m.insert("durationInFrames".into(), json!(l.duration_in_frames));
    if let Some((w, h)) = l.source_size {
        m.insert("sourceWidth".into(), json!(w));
        m.insert("sourceHeight".into(), json!(h));
    }
    if let Some(t) = &l.transform {
        m.insert("transform".into(), transform_props_to_value(t));
    }
    if l.transform_3d != Transform3D::default() {
        m.insert(
            "transform3d".into(),
            json!({
                "position": l.transform_3d.position,
                "scale": l.transform_3d.scale,
                "anchor": l.transform_3d.anchor,
                "rotation": l.transform_3d.rotation,
                "orientation": l.transform_3d.orientation,
                "is3d": l.transform_3d.is_3d,
            }),
        );
    }
    if let Some(c) = &l.crop {
        m.insert("crop".into(), crop_to_value(c));
    }
    if l.blend_mode != 0 {
        let name = editor_types::blend::BLEND_MODES
            .get(l.blend_mode as usize)
            .copied()
            .unwrap_or("normal");
        m.insert("blendMode".into(), Value::String(name.into()));
    }
    if !l.effects.is_empty() {
        m.insert("effects".into(), effects_to_value(&l.effects));
    }
    if !l.layer_styles.is_empty() {
        m.insert("layerStyles".into(), layer_styles_to_value(&l.layer_styles));
    }
    if l.is_guide {
        m.insert("isGuide".into(), Value::Bool(true));
    }
    if l.auto_orient != AutoOrientMode::Off {
        let s = match l.auto_orient {
            AutoOrientMode::Off => "off",
            AutoOrientMode::TowardsPointOfInterest => "towardsPointOfInterest",
            AutoOrientMode::AlongPath => "alongPath",
            AutoOrientMode::TowardsCamera => "towardsCamera",
        };
        m.insert("autoOrient".into(), Value::String(s.into()));
    }
    if let Some(tr) = l.time_remap {
        m.insert("timeRemap".into(), json!(tr));
    }
    if let Some(p) = &l.parent {
        m.insert("transformParent".into(), binding_to_value(p));
    }
    if !l.motion_layers.is_empty() {
        m.insert(
            "motionLayers".into(),
            motion_layers_to_value(&l.motion_layers),
        );
    }
    if !l.motion_modifiers.is_empty() {
        m.insert(
            "motionModifiers".into(),
            motion_modifiers_to_value(&l.motion_modifiers),
        );
    }
    if let Some(pin) = &l.pin {
        m.insert(
            "cornerPin".into(),
            json!({
                "topLeft": pin.top_left,
                "topRight": pin.top_right,
                "bottomRight": pin.bottom_right,
                "bottomLeft": pin.bottom_left,
                "referenceWidth": pin.reference[0],
                "referenceHeight": pin.reference[1],
            }),
        );
    }
    if l.fade_in_seconds > 0.0 {
        m.insert("fadeIn".into(), json!(l.fade_in_seconds));
    }
    if l.fade_out_seconds > 0.0 {
        m.insert("fadeOut".into(), json!(l.fade_out_seconds));
    }
    if let Some(meta) = &l.metadata {
        m.insert("metadata".into(), metadata_to_value(meta));
    }
    if let Some(tm) = &l.track_matte {
        m.insert(
            "trackMatte".into(),
            json!({ "layerId": tm.layer_id, "mode": tm.mode.as_str() }),
        );
    }
    match &l.content {
        Content::Null => {
            m.insert("type".into(), Value::String("null".into()));
        }
        Content::Image { media_id } => {
            m.insert("type".into(), Value::String("image".into()));
            m.insert("mediaId".into(), Value::String(media_id.clone()));
        }
        Content::Composition {
            id,
            width,
            height,
            source_start,
            speed,
            source_fps,
            linked_group,
        } => {
            if let Some(group) = linked_group {
                m.insert("linkedGroupId".into(), Value::String(group.clone()));
            }
            m.insert("type".into(), Value::String("composition".into()));
            m.insert("compositionId".into(), Value::String(id.clone()));
            m.insert("compositionWidth".into(), json!(*width));
            m.insert("compositionHeight".into(), json!(*height));
            m.insert("sourceStart".into(), json!(*source_start));
            m.insert("speed".into(), json!(*speed));
            if let Some(fps) = source_fps {
                m.insert("sourceFps".into(), json!(*fps));
            }
            if !l.control_overrides.is_empty() {
                let overrides: Map<String, Value> = l
                    .control_overrides
                    .iter()
                    .map(|(id, v)| (id.clone(), control_value_to_json(v)))
                    .collect();
                m.insert(
                    "compositionControlOverrides".into(),
                    Value::Object(overrides),
                );
            }
        }
        Content::Lottie { media_id, timing } => {
            m.insert("type".into(), Value::String("lottie".into()));
            m.insert("mediaId".into(), Value::String(media_id.clone()));
            m.insert("totalFrames".into(), json!(timing.total_frames));
            m.insert("frameRate".into(), json!(timing.frame_rate));
            m.insert("speed".into(), json!(timing.speed));
            m.insert("loop".into(), Value::Bool(timing.looped));
            m.insert("reversed".into(), Value::Bool(timing.reversed));
            m.insert(
                "loopMode".into(),
                Value::String(match timing.loop_mode {
                    LoopMode::Loop => "loop".into(),
                    LoopMode::PingPong => "pingpong".into(),
                }),
            );
            if let Some(s) = timing.segment_start {
                m.insert("segmentStart".into(), json!(s));
            }
            if let Some(e) = timing.segment_end {
                m.insert("segmentEnd".into(), json!(e));
            }
        }
        Content::Video {
            media_id,
            clip,
            speaks,
            embedded_audio,
            input_color,
            look,
            stabilization,
            motion_blur,
            shadow_pieces,
            shadow_ranges,
        } => {
            m.insert("type".into(), Value::String("video".into()));
            m.insert("mediaId".into(), Value::String(media_id.clone()));
            if let Some(ss) = clip.timing.source_start {
                m.insert("sourceStart".into(), json!(ss));
            }
            if let Some(se) = clip.timing.source_end {
                m.insert("sourceEnd".into(), json!(se));
            }
            if let Some(fps) = clip.source_fps {
                m.insert("sourceFps".into(), json!(fps));
            }
            if let Some(dur) = clip.source_duration {
                m.insert("sourceDuration".into(), json!(dur));
            }
            if let Some(sp) = clip.timing.speed {
                m.insert("speed".into(), json!(sp));
            }
            if let Some(sc) = &clip.timing.speed_curve {
                m.insert("speedCurve".into(), speed_curve_to_value(sc));
            }
            if let Some(rem) = clip.timing.remainder {
                m.insert(
                    "sourceFrameOffset".into(),
                    json!({ "num": rem.num, "den": rem.den }),
                );
            }
            if clip.timing.reversed {
                m.insert("isReversed".into(), Value::Bool(true));
            }
            if embedded_audio.muted {
                m.insert("embeddedAudioMuted".into(), Value::Bool(true));
            }
            if *speaks || embedded_audio.has_src {
                m.insert("audioSrc".into(), Value::String("embedded".into()));
            }
            m.insert("volume".into(), json!(embedded_audio.volume));
            insert_audio_fade_fields(&mut m, embedded_audio.fade_in, embedded_audio.fade_out);
            if embedded_audio.pitch_semitones != 0.0 {
                m.insert(
                    "audioPitchSemitones".into(),
                    json!(embedded_audio.pitch_semitones),
                );
            }
            if let Some(eq) = &embedded_audio.eq {
                insert_eq_fields(&mut m, eq, "audioEq");
            }
            if let Some(ducking) = &embedded_audio.ducking {
                m.insert("audioDucking".into(), audio_ducking_to_value(ducking));
            }
            if let Some(map) = &embedded_audio.channel_map {
                m.insert("audioChannelMap".into(), json!(map));
            }
            if let Some(ic) = input_color {
                m.insert("inputColor".into(), Value::String(ic.clone()));
            }
            if let Some(lk) = look {
                let mut lm = Map::new();
                lm.insert("id".into(), Value::String(lk.id.clone()));
                lm.insert("intensity".into(), json!(lk.intensity));
                if let Some(cube) = &lk.cube {
                    lm.insert("cube".into(), Value::String(cube.clone()));
                }
                if lk.blue_fastest {
                    lm.insert("blueFastest".into(), Value::Bool(true));
                }
                m.insert("look".into(), Value::Object(lm));
            }
            if let Some(st) = stabilization {
                m.insert(
                    "stabilization".into(),
                    json!({
                        "enabled": st.enabled,
                        "method": st.method,
                        "params": st.params,
                        "fov": st.fov,
                        "horizonLockPercent": st.horizon_lock_percent,
                        "horizonLockRoll": st.horizon_lock_roll,
                        "adaptiveZoomSeconds": st.adaptive_zoom_seconds,
                        "framingX": st.framing_x,
                        "framingY": st.framing_y,
                        "lensProfile": st.lens_profile,
                    }),
                );
            }
            if let Some(mb) = motion_blur {
                let mut mbm = Map::new();
                mbm.insert("shutterDegrees".into(), json!(mb.shutter_degrees));
                if let Some(mode) = mb.smooth_slow_motion {
                    match mode {
                        SmoothSlowMotion::Blend => {
                            mbm.insert("blendSlowMotion".into(), Value::Bool(true));
                        }
                        SmoothSlowMotion::OpticalFlow => {
                            mbm.insert(
                                "smoothSlowMotion".into(),
                                Value::String("optical-flow".into()),
                            );
                        }
                    }
                }
                if mb.high_detail {
                    mbm.insert("flowDetail".into(), Value::String("high".into()));
                }
                if mb.nearest_edges {
                    mbm.insert("flowEdges".into(), Value::String("nearest".into()));
                }
                m.insert("motionBlur".into(), Value::Object(mbm));
            }
            if !shadow_pieces.is_empty() || !shadow_ranges.is_empty() {
                m.insert(
                    "shadowRemoval".into(),
                    json!({
                        "pieces": shadow_pieces.iter().map(|p| json!({
                            "jobId": p.job_id,
                            "startFrame": p.start_frame,
                            "frames": p.frames,
                            "fileName": p.file_name,
                            "path": p.path,
                        })).collect::<Vec<_>>(),
                        "ranges": shadow_ranges.iter().map(|r| json!({
                            "jobId": r.job_id,
                            "startFrame": r.start_frame,
                            "endFrame": r.end_frame,
                        })).collect::<Vec<_>>(),
                    }),
                );
            }
        }
        Content::Text(ts) => {
            m.insert("type".into(), Value::String("text".into()));
            m.insert("text".into(), Value::String(ts.text.clone()));
            m.insert("fontSize".into(), json!(ts.font_size));
            m.insert("fontFamily".into(), Value::String(ts.font_family.clone()));
            m.insert(
                "fontWeight".into(),
                Value::String(font_weight_name(ts.font_weight).into()),
            );
            m.insert(
                "fontStyle".into(),
                Value::String(
                    if ts.spans.first().is_some_and(|s| s.font.italic) {
                        "italic"
                    } else {
                        "normal"
                    }
                    .into(),
                ),
            );
            m.insert("color".into(), Value::String(hex_rgb(ts.color)));
            m.insert("letterSpacing".into(), json!(ts.letter_spacing));
            m.insert("lineHeight".into(), json!(ts.line_height));
            m.insert("textPadding".into(), json!(ts.padding));
            m.insert("backgroundRadius".into(), json!(ts.background_radius));
            m.insert("underline".into(), Value::Bool(ts.underline));
            m.insert(
                "spanLayout".into(),
                Value::String(if ts.inline { "inline" } else { "stack" }.into()),
            );
            if !ts.spans.is_empty() {
                m.insert(
                    "textSpans".into(),
                    Value::Array(
                        ts.spans
                            .iter()
                            .map(|sp| {
                                let mut span_obj = Map::new();
                                span_obj.insert("text".into(), Value::String(sp.text.clone()));
                                if sp.own_size {
                                    span_obj.insert("fontSize".into(), json!(sp.font.size));
                                }
                                span_obj.insert(
                                    "fontFamily".into(),
                                    Value::String(sp.font.family.clone()),
                                );
                                span_obj.insert(
                                    "fontWeight".into(),
                                    Value::String(font_weight_name(sp.font.weight).into()),
                                );
                                span_obj.insert(
                                    "fontStyle".into(),
                                    Value::String(
                                        if sp.font.italic { "italic" } else { "normal" }.into(),
                                    ),
                                );
                                span_obj.insert("color".into(), Value::String(hex_rgb(sp.color)));
                                span_obj.insert("letterSpacing".into(), json!(sp.letter_spacing));
                                span_obj.insert("underline".into(), Value::Bool(sp.underline));
                                Value::Object(span_obj)
                            })
                            .collect(),
                    ),
                );
            }
            if let Some(motion) = &ts.motion {
                m.insert("textMotion".into(), text_motion_to_value(motion));
            }
            if let Some(bg) = ts.background {
                m.insert("backgroundColor".into(), Value::String(hex_rgba(bg)));
            }
            m.insert(
                "textAlign".into(),
                Value::String(match ts.align {
                    HAlign::Left => "left".into(),
                    HAlign::Center => "center".into(),
                    HAlign::Right => "right".into(),
                }),
            );
            m.insert(
                "verticalAlign".into(),
                Value::String(match ts.vertical {
                    VAlign::Top => "top".into(),
                    VAlign::Middle => "middle".into(),
                    VAlign::Bottom => "bottom".into(),
                }),
            );
            if let Some((w, c)) = ts.stroke {
                m.insert("stroke".into(), json!({ "width": w, "color": hex_rgb(c) }));
            }
            if let Some(sh) = &ts.shadow {
                m.insert(
                    "textShadow".into(),
                    json!({
                        "color": hex_rgba(sh.color),
                        "offsetX": sh.offset_x,
                        "offsetY": sh.offset_y,
                        "blur": sh.blur,
                    }),
                );
            }
        }
        Content::Shape(sh) => {
            m.insert("type".into(), Value::String("shape".into()));
            shape_kind_fields(&mut m, &sh.shape);
            m.insert("cornerRadius".into(), json!(sh.corner_radius));
            m.insert("fillEnabled".into(), Value::Bool(sh.fill_enabled));
            if let Some(fc) = sh.fill_color {
                m.insert("fillColor".into(), Value::String(hex_rgb(fc)));
            }
            if let Some(grad) = &sh.fill_gradient {
                m.insert("fillType".into(), Value::String("linear".into()));
                m.insert(
                    "gradientStartColor".into(),
                    Value::String(hex_rgb(grad.start_color)),
                );
                m.insert(
                    "gradientEndColor".into(),
                    Value::String(hex_rgb(grad.end_color)),
                );
                m.insert("gradientAngle".into(), json!(grad.angle_degrees));
            }
            m.insert("strokeEnabled".into(), Value::Bool(sh.stroke_enabled));
            if let Some(sc) = sh.stroke_color {
                m.insert("strokeColor".into(), Value::String(hex_rgb(sc)));
            }
            m.insert("strokeWidth".into(), json!(sh.stroke_width));
            m.insert(
                "strokeLineCap".into(),
                Value::String(
                    match sh.stroke_cap {
                        StrokeCap::Butt => "butt",
                        StrokeCap::Round => "round",
                        StrokeCap::Square => "square",
                    }
                    .into(),
                ),
            );
            m.insert(
                "strokeLineJoin".into(),
                Value::String(
                    match sh.stroke_join {
                        StrokeJoin::Miter => "miter",
                        StrokeJoin::Round => "round",
                        StrokeJoin::Bevel => "bevel",
                    }
                    .into(),
                ),
            );
            m.insert("strokeMiterLimit".into(), json!(sh.stroke_miter_limit));
            if !sh.aspect_locked
                && let Some(Value::Object(tm)) = m.get_mut("transform")
            {
                tm.insert("aspectRatioLocked".into(), Value::Bool(false));
            }
            if let Some(pts) = &sh.live_path_vertices {
                let mut lp = match m.remove("livePreview") {
                    Some(Value::Object(obj)) => obj,
                    _ => Map::new(),
                };
                lp.insert("pathVertices".into(), path_vertices_to_value(pts));
                m.insert("livePreview".into(), Value::Object(lp));
            }
            m.insert("pathClosed".into(), Value::Bool(sh.path_closed));
            m.insert("trimPathStart".into(), json!(sh.trim_start));
            m.insert("trimPathEnd".into(), json!(sh.trim_end));
            m.insert("trimPathOffset".into(), json!(sh.trim_offset));
            m.insert("taperStartWidth".into(), json!(sh.taper_start_width));
            m.insert("taperEndWidth".into(), json!(sh.taper_end_width));
            m.insert("taperStartLength".into(), json!(sh.taper_start_length));
            m.insert("taperEndLength".into(), json!(sh.taper_end_length));
        }
        Content::Subtitle(sub) => {
            m.insert("type".into(), Value::String("subtitle".into()));
            m.insert("fontFamily".into(), Value::String(sub.font_family.clone()));
            m.insert("fontSize".into(), json!(sub.font_size));
            m.insert(
                "fontWeight".into(),
                Value::String(font_weight_name(sub.font_weight).into()),
            );
            m.insert(
                "fontStyle".into(),
                Value::String(if sub.italic { "italic" } else { "normal" }.into()),
            );
            m.insert("underline".into(), Value::Bool(sub.underline));
            m.insert("color".into(), Value::String(hex_rgb(sub.color)));
            m.insert("letterSpacing".into(), json!(sub.letter_spacing));
            m.insert("lineHeight".into(), json!(sub.line_height));
            m.insert("textPadding".into(), json!(sub.padding));
            m.insert("backgroundRadius".into(), json!(sub.background_radius));
            if let Some(bg) = sub.background {
                m.insert("backgroundColor".into(), Value::String(hex_rgba(bg)));
            }
            m.insert(
                "textAlign".into(),
                Value::String(match sub.align {
                    HAlign::Left => "left".into(),
                    HAlign::Center => "center".into(),
                    HAlign::Right => "right".into(),
                }),
            );
            m.insert(
                "verticalAlign".into(),
                Value::String(match sub.vertical {
                    VAlign::Top => "top".into(),
                    VAlign::Middle => "middle".into(),
                    VAlign::Bottom => "bottom".into(),
                }),
            );
            if let Some((w, c)) = sub.stroke {
                m.insert("stroke".into(), json!({ "width": w, "color": hex_rgb(c) }));
            }
            if let Some(sh) = &sub.shadow {
                m.insert(
                    "textShadow".into(),
                    json!({
                        "color": hex_rgba(sh.color),
                        "offsetX": sh.offset_x,
                        "offsetY": sh.offset_y,
                        "blur": sh.blur,
                    }),
                );
            }
            m.insert(
                "cues".into(),
                Value::Array(
                    sub.cues
                        .iter()
                        .map(|c| {
                            json!({
                                "startSeconds": c.start_seconds,
                                "endSeconds": c.end_seconds,
                                "text": c.text,
                            })
                        })
                        .collect(),
                ),
            );
        }
    }
    Value::Object(m)
}

fn timeline_to_value(
    tl: &Timeline,
    master_bus_db: f64,
    bus_audio_eq: Option<&AudioEqSettings>,
    comps: Option<&Value>,
) -> Value {
    let tracks: Vec<Value> = tl
        .tracks
        .iter()
        .map(|t| {
            let mut track = json!({
                "id": t.id,
                "kind": "video",
                "order": t.order,
                "visible": t.visible,
                "solo": t.solo,
                "muted": t.muted,
                "volume": t.volume,
                "items": [],
            });
            if let Some(m) = track.as_object_mut() {
                routing_into(m, &t.routing);
            }
            track
        })
        .collect();
    let mut items: Vec<Value> = tl.layers.iter().map(layer_to_value).collect();
    for mask in &tl.masks {
        let mut mm = Map::new();
        mm.insert("id".into(), Value::String(mask.id.clone()));
        mm.insert("trackId".into(), Value::String(mask.track_id.clone()));
        mm.insert("from".into(), json!(mask.from));
        mm.insert("durationInFrames".into(), json!(mask.duration_in_frames));
        mm.insert("type".into(), Value::String("shape".into()));
        mm.insert("isMask".into(), Value::Bool(true));
        mm.insert(
            "maskType".into(),
            Value::String(if mask.clip { "clip" } else { "alpha" }.into()),
        );
        mm.insert(
            "maskMode".into(),
            Value::String(
                match mask.boolean_mode {
                    MaskBooleanMode::Add => "add",
                    MaskBooleanMode::Subtract => "subtract",
                    MaskBooleanMode::Intersect => "intersect",
                    MaskBooleanMode::Difference => "difference",
                }
                .into(),
            ),
        );
        mm.insert("maskExpansion".into(), json!(mask.expansion));
        mm.insert("maskInvert".into(), Value::Bool(mask.invert));
        mm.insert("maskOpacity".into(), json!(mask.opacity * 100.0));
        mm.insert("maskFeather".into(), json!(mask.feather));
        mm.insert("cornerRadius".into(), json!(mask.corner_radius));
        shape_kind_fields(&mut mm, &mask.shape);
        if let Some(t) = &mask.transform {
            mm.insert("transform".into(), transform_props_to_value(t));
        }
        if let Some(p) = &mask.parent {
            mm.insert("transformParent".into(), binding_to_value(p));
        }
        if !mask.motion_layers.is_empty() {
            mm.insert(
                "motionLayers".into(),
                motion_layers_to_value(&mask.motion_layers),
            );
        }
        if !mask.motion_modifiers.is_empty() {
            mm.insert(
                "motionModifiers".into(),
                motion_modifiers_to_value(&mask.motion_modifiers),
            );
        }
        items.push(Value::Object(mm));
    }
    for ctrl in &tl.controllers {
        let mut cm = Map::new();
        cm.insert("id".into(), Value::String(ctrl.id.clone()));
        cm.insert("trackId".into(), Value::String(ctrl.track_id.clone()));
        cm.insert("from".into(), json!(ctrl.from));
        cm.insert("durationInFrames".into(), json!(ctrl.duration_in_frames));
        cm.insert("type".into(), Value::String("controller".into()));
        cm.insert("controllerKind".into(), Value::String("null".into()));
        if let Some(t) = &ctrl.transform {
            cm.insert("transform".into(), transform_props_to_value(t));
        }
        if let Some(p) = &ctrl.parent {
            cm.insert("transformParent".into(), binding_to_value(p));
        }
        if !ctrl.motion_layers.is_empty() {
            cm.insert(
                "motionLayers".into(),
                motion_layers_to_value(&ctrl.motion_layers),
            );
        }
        if !ctrl.motion_modifiers.is_empty() {
            cm.insert(
                "motionModifiers".into(),
                motion_modifiers_to_value(&ctrl.motion_modifiers),
            );
        }
        items.push(Value::Object(cm));
    }
    for adj in &tl.adjustments {
        let mut am = Map::new();
        am.insert("id".into(), Value::String(adj.id.clone()));
        am.insert("trackId".into(), Value::String(adj.track_id.clone()));
        am.insert("from".into(), json!(adj.from));
        am.insert("durationInFrames".into(), json!(adj.duration_in_frames));
        am.insert("type".into(), Value::String("adjustment".into()));
        am.insert("effects".into(), effects_to_value(&adj.effects));
        if let Some(meta) = &adj.metadata {
            am.insert("metadata".into(), metadata_to_value(meta));
        }
        items.push(Value::Object(am));
    }
    for aud in &tl.audio {
        let mut am = Map::new();
        am.insert("id".into(), Value::String(aud.id.clone()));
        am.insert("trackId".into(), Value::String(aud.track_id.clone()));
        am.insert("from".into(), json!(aud.from));
        am.insert("durationInFrames".into(), json!(aud.duration_in_frames));
        am.insert("type".into(), Value::String("audio".into()));
        am.insert("mediaId".into(), Value::String(aud.media_id.clone()));
        if let Some(cid) = &aud.composition_id {
            am.insert("compositionId".into(), Value::String(cid.clone()));
        }
        if let Some(group) = &aud.linked_group {
            am.insert("linkedGroupId".into(), Value::String(group.clone()));
        }
        am.insert("sourceStart".into(), json!(aud.source_start_exact));
        if let Some(fps) = aud.source_fps {
            am.insert("sourceFps".into(), json!(fps));
        }
        am.insert("volume".into(), json!(aud.volume));
        am.insert("speed".into(), json!(aud.speed));
        if aud.is_reversed {
            am.insert("isReversed".into(), Value::Bool(true));
        }
        if aud.pitch_semitones != 0.0 {
            am.insert("audioPitchSemitones".into(), json!(aud.pitch_semitones));
        }
        insert_audio_fade_fields(&mut am, aud.fade_in, aud.fade_out);
        if let Some(eq) = &aud.eq {
            insert_eq_fields(&mut am, eq, "audioEq");
        }
        if let Some(ducking) = &aud.ducking {
            am.insert("audioDucking".into(), audio_ducking_to_value(ducking));
        }
        if let Some(meta) = &aud.metadata {
            am.insert("metadata".into(), metadata_to_value(meta));
        }
        if let Some(map) = &aud.channel_map {
            am.insert("audioChannelMap".into(), json!(map));
        }
        items.push(Value::Object(am));
    }
    let transitions: Vec<Value> = tl
        .transitions
        .iter()
        .map(|tr| {
            let timing_str = match tr.timing {
                Timing::Linear => "linear",
                Timing::EaseIn => "ease-in",
                Timing::EaseOut => "ease-out",
                Timing::EaseInOut => "ease-in-out",
                Timing::CubicBezier(_) => "cubic-bezier",
            };
            let dir_str = match tr.direction {
                1 => "from-right",
                2 => "from-top",
                3 => "from-bottom",
                _ => "from-left",
            };
            let mut tm = Map::new();
            tm.insert("id".into(), Value::String(tr.id.clone()));
            tm.insert("type".into(), Value::String("crossfade".into()));
            tm.insert(
                "presentation".into(),
                Value::String(tr.presentation.clone()),
            );
            tm.insert("timing".into(), Value::String(timing_str.into()));
            if let Timing::CubicBezier(Some(b)) = tr.timing {
                tm.insert(
                    "bezierPoints".into(),
                    json!({ "x1": b.x1, "y1": b.y1, "x2": b.x2, "y2": b.y2 }),
                );
            }
            tm.insert("leftClipId".into(), Value::String(tr.left_clip_id.clone()));
            tm.insert(
                "rightClipId".into(),
                Value::String(tr.right_clip_id.clone()),
            );
            tm.insert("trackId".into(), Value::String(tr.track_id.clone()));
            tm.insert("durationInFrames".into(), json!(tr.duration_in_frames));
            tm.insert("direction".into(), Value::String(dir_str.into()));
            if let Some(a) = tr.alignment {
                tm.insert("alignment".into(), json!(a));
            }
            Value::Object(tm)
        })
        .collect();
    let mut kf_keys: Vec<&String> = tl.keyframes.keys().collect();
    kf_keys.sort();
    let keyframes: Vec<Value> = kf_keys
        .into_iter()
        .filter_map(|id| tl.keyframes.get(id).map(|k| keyframes_to_value(id, k)))
        .collect();
    let mut out = Map::new();
    out.insert("masterBusDb".into(), json!(master_bus_db));
    if let Some(eq) = bus_audio_eq {
        let mut eqm = Map::new();
        insert_eq_fields(&mut eqm, eq, "audioEq");
        out.insert("busAudioEq".into(), Value::Object(eqm));
    }
    if !tl.audio_buses.is_empty() {
        out.insert(
            "audioBuses".into(),
            Value::Array(tl.audio_buses.iter().map(audio_bus_to_value).collect()),
        );
    }
    out.insert("tracks".into(), Value::Array(tracks));
    out.insert("items".into(), Value::Array(items));
    out.insert("transitions".into(), Value::Array(transitions));
    out.insert("keyframes".into(), Value::Array(keyframes));
    if let Some(c) = comps {
        out.insert("compositions".into(), c.clone());
    }
    Value::Object(out)
}

fn composition_to_value(id: &str, c: &Composition) -> Value {
    let mut tl_val = timeline_to_value(&c.timeline, 0.0, c.bus_audio_eq.as_ref(), None);
    if let Some(m) = tl_val.as_object_mut() {
        // The master bus is the project's: a composition has none.
        m.remove("masterBusDb");
        m.insert("id".into(), Value::String(id.to_string()));
        m.insert("name".into(), Value::String(id.to_string()));
        m.insert("fps".into(), json!(c.fps));
        m.insert("durationInFrames".into(), json!(c.duration_in_frames));
        m.insert("width".into(), json!(c.width));
        m.insert("height".into(), json!(c.height));
        if let Some(bg) = c.background {
            m.insert("backgroundColor".into(), Value::String(hex_rgb(bg)));
        }
        if !c.controls.is_empty() {
            m.insert(
                "compositionControls".into(),
                composition_controls_to_value(&c.controls),
            );
        }
    }
    tl_val
}

/// The `format` a Motion Graphics Template package declares.
pub const TEMPLATE_PACKAGE_FORMAT: &str = "video-editor-template";

/// A Motion Graphics Template package: the template composition `root`, every composition it
/// nests, and the media they draw, as JSON. `name` is what template browsers list it as.
pub fn template_package_to_json(
    project: &Project,
    root: &str,
    name: &str,
) -> Result<String, ProjectError> {
    if !project.compositions.contains_key(root) {
        return Err(refuse(format!("the composition `{root}` is not there")));
    }
    let ids = crate::template::closure(project, root);
    let compositions: Vec<Value> = ids
        .iter()
        .filter_map(|id| {
            project
                .compositions
                .get(id)
                .map(|c| composition_to_value(id, c))
        })
        .collect();
    let media: Map<String, Value> = crate::template::media_of(project, &ids)
        .into_iter()
        .map(|(id, path)| (id, Value::String(path)))
        .collect();
    serde_json::to_string_pretty(&json!({
        "format": TEMPLATE_PACKAGE_FORMAT,
        "version": 1,
        "name": name,
        "root": root,
        "compositions": compositions,
        "media": media,
    }))
    .map_err(|e| refuse(format!("the template package did not serialize: {e}")))
}

pub fn parse_template_package(
    json: &str,
) -> Result<crate::template::TemplatePackage, ProjectError> {
    let value: Value = serde_json::from_str(json)
        .map_err(|e| refuse(format!("the template package is not JSON: {e}")))?;
    let what = "the template package";
    let map = object(&value, what)?;
    if map.get("format").and_then(Value::as_str) != Some(TEMPLATE_PACKAGE_FORMAT) {
        return Err(refuse(format!(
            "{what} is not a `{TEMPLATE_PACKAGE_FORMAT}` file"
        )));
    }
    if map.get("version").and_then(Value::as_u64) != Some(1) {
        return Err(refuse(format!("{what} has a version v2 does not read")));
    }
    let name = string(map, "name", what)?.to_string();
    let root = string(map, "root", what)?.to_string();
    let mut warnings = Vec::new();
    let mut compositions = Vec::new();
    for entry in map
        .get("compositions")
        .and_then(Value::as_array)
        .ok_or_else(|| refuse(format!("{what} has no `compositions` list")))?
    {
        compositions.push(composition(entry, &mut warnings)?);
    }
    if !compositions.iter().any(|(id, _)| *id == root) {
        return Err(refuse(format!(
            "{what} does not hold its composition `{root}`"
        )));
    }
    let mut media = std::collections::BTreeMap::new();
    if let Some(entries) = map.get("media").and_then(Value::as_object) {
        for (id, path) in entries {
            let path = path
                .as_str()
                .ok_or_else(|| refuse(format!("{what} has a media path that is not a string")))?;
            media.insert(id.clone(), path.to_string());
        }
    }
    Ok(crate::template::TemplatePackage {
        name,
        root,
        compositions,
        media,
    })
}

fn project_to_value(project: &Project) -> Value {
    let mut comp_keys: Vec<&String> = project.compositions.keys().collect();
    comp_keys.sort();
    let comps = Value::Array(
        comp_keys
            .into_iter()
            .filter_map(|id| {
                project
                    .compositions
                    .get(id)
                    .map(|c| composition_to_value(id, c))
            })
            .collect(),
    );
    let mut media_map = Map::new();
    let mut mkeys: Vec<&String> = project.media.keys().collect();
    mkeys.sort();
    for k in mkeys {
        if let Some(v) = project.media.get(k) {
            media_map.insert(k.clone(), Value::String(v.clone()));
        }
    }
    let mut metadata = json!({
        "width": project.width,
        "height": project.height,
        "fps": project.fps,
        "backgroundColor": hex_rgb(project.background),
    });
    if project.working_format != WorkingFormat::Float16 {
        metadata["workingFormat"] = Value::String(project.working_format.as_str().into());
    }
    if let Some(color) = &project.color_management {
        metadata["colorManagement"] = json!({
            "config": color.config,
            "workingSpace": color.working_space,
            "display": color.display,
            "view": color.view,
            "hdrView": color.hdr_view,
        });
    }
    json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "p",
        "name": "p",
        "metadata": metadata,
        "media": Value::Object(media_map),
        "timeline": timeline_to_value(
            &project.timeline,
            project.master_bus_db,
            project.bus_audio_eq.as_ref(),
            Some(&comps),
        ),
    })
}

fn apply_json_op(root: &mut Value, op: &Value) -> Result<(), ProjectError> {
    let kind = op["op"]
        .as_str()
        .ok_or_else(|| refuse("an operation without `op`"))?;
    if kind == "set" {
        let key = op["key"]
            .as_str()
            .ok_or_else(|| refuse("a `set` without `key`"))?;
        let value = op
            .get("value")
            .cloned()
            .ok_or_else(|| refuse("a `set` without `value`"))?;
        let slot = match key {
            "metadata" => &mut root["metadata"],
            "tracks" => &mut root["timeline"]["tracks"],
            "masterBusDb" => &mut root["timeline"]["masterBusDb"],
            "busAudioEq" => &mut root["timeline"]["busAudioEq"],
            "audioBuses" => {
                return Err(refuse(
                    "a `set` of `audioBuses`: buses change only through the mixer commands (addAudioBus, \
                     removeAudioBus, updateMixerStrip, setAudioSend)",
                ));
            }
            other => {
                return Err(refuse(format!(
                    "a `set` of `{other}`: only metadata, tracks, masterBusDb, and busAudioEq are set whole"
                )));
            }
        };
        *slot = value;
        return Ok(());
    }
    let collection = op["in"]
        .as_str()
        .ok_or_else(|| refuse(format!("a `{kind}` without `in`")))?;
    if !matches!(
        collection,
        "items" | "tracks" | "transitions" | "keyframes" | "compositions"
    ) {
        return Err(refuse(format!(
            "the collection `{collection}` is not one a patch names"
        )));
    }
    let composition = op.get("composition").and_then(Value::as_str);
    if composition.is_some() && !matches!(collection, "items" | "keyframes" | "transitions") {
        return Err(refuse(format!(
            "a sub-composition has no `{collection}` a patch names"
        )));
    }
    let list_val = match composition {
        None => &mut root["timeline"][collection],
        Some(comp_id) => {
            let comps = root["timeline"]["compositions"]
                .as_array_mut()
                .ok_or_else(|| refuse("the project has no compositions list"))?;
            let comp = comps
                .iter_mut()
                .find(|c| c["id"] == comp_id)
                .ok_or_else(|| refuse(format!("the composition `{comp_id}` is not there")))?;
            &mut comp[collection]
        }
    };
    let list = list_val
        .as_array_mut()
        .ok_or_else(|| refuse(format!("`{collection}` is not a list")))?;
    let key = if collection == "keyframes" {
        "itemId"
    } else {
        "id"
    };
    match kind {
        "upsert" => {
            let value = op
                .get("value")
                .cloned()
                .ok_or_else(|| refuse("an `upsert` without `value`"))?;
            let id = value[key]
                .as_str()
                .ok_or_else(|| refuse(format!("an `upsert` into `{collection}` without `{key}`")))?
                .to_owned();
            if let Some(pos) = list.iter().position(|r| r[key] == id.as_str()) {
                list[pos] = value;
            } else {
                list.push(value);
            }
            Ok(())
        }
        "remove" => {
            let id = op["id"]
                .as_str()
                .ok_or_else(|| refuse("a `remove` without `id`"))?;
            list.retain(|r| r[key] != id);
            Ok(())
        }
        other => Err(refuse(format!("the operation `{other}`"))),
    }
}

/// What only the engine's commands change stays the engine's through a document patch, so a document that is missing
/// it or holds an older copy cannot undo them: the working format and colour management (`setProjectMetadata`), and on the root timeline and
/// each composition both projects have, the buses, each track's routing (pan, output bus, sends, automation), each
/// clip's channel map (the mixer commands) and each item's Expression Controls (`setExpressionControl`), for the
/// tracks and items both have. A track or item the patch adds keeps what the patch says.
fn keep_engine_owned(old: &Project, next: &mut Project) {
    next.working_format = old.working_format;
    next.color_management.clone_from(&old.color_management);
    keep_engine_owned_in(&old.timeline, &mut next.timeline);
    for (id, composition) in &mut next.compositions {
        if let Some(prev) = old.compositions.get(id) {
            keep_engine_owned_in(&prev.timeline, &mut composition.timeline);
        }
    }
}

fn keep_engine_owned_in(old: &Timeline, next: &mut Timeline) {
    next.audio_buses.clone_from(&old.audio_buses);
    let routing: HashMap<&str, &Routing> = old
        .tracks
        .iter()
        .map(|t| (t.id.as_str(), &t.routing))
        .collect();
    for track in &mut next.tracks {
        if let Some(prev) = routing.get(track.id.as_str()) {
            track.routing.clone_from(prev);
        }
    }
    let maps: HashMap<&str, &Option<Vec<u16>>> = old
        .audio
        .iter()
        .map(|a| (a.id.as_str(), &a.channel_map))
        .chain(old.layers.iter().filter_map(|l| match &l.content {
            Content::Video { embedded_audio, .. } => {
                Some((l.id.as_str(), &embedded_audio.channel_map))
            }
            _ => None,
        }))
        .collect();
    for clip in &mut next.audio {
        if let Some(prev) = maps.get(clip.id.as_str()) {
            clip.channel_map.clone_from(prev);
        }
    }
    for layer in &mut next.layers {
        if let Content::Video { embedded_audio, .. } = &mut layer.content
            && let Some(prev) = maps.get(layer.id.as_str())
        {
            embedded_audio.channel_map.clone_from(prev);
        }
    }
    let ids = |t: &Timeline| -> Vec<String> {
        let layers = t.layers.iter().map(|l| &l.id);
        let audio = t.audio.iter().map(|a| &a.id);
        let masks = t.masks.iter().map(|m| &m.id);
        let controllers = t.controllers.iter().map(|c| &c.id);
        let adjustments = t.adjustments.iter().map(|a| &a.id);
        layers
            .chain(audio)
            .chain(masks)
            .chain(controllers)
            .chain(adjustments)
            .cloned()
            .collect()
    };
    let before: std::collections::HashSet<String> = ids(old).into_iter().collect();
    for id in ids(next).into_iter().filter(|id| before.contains(id)) {
        let controls = old
            .keyframes
            .get(&id)
            .map(|k| k.controls.clone())
            .unwrap_or_default();
        match next.keyframes.get_mut(&id) {
            Some(k) => k.controls = controls,
            None if !controls.is_empty() => {
                next.keyframes.insert(
                    id,
                    ItemKeyframes {
                        controls,
                        ..ItemKeyframes::default()
                    },
                );
            }
            None => {}
        }
    }
}

/// Merge non-engine UI metadata from `prior` into an engine-serialized `2.1` project JSON value.
///
/// Engine-owned sections (`schemaVersion`, `metadata` core dimensions, `media`, `revision`, and
/// canonical track/item/transition/keyframe/composition geometry) remain authoritative on `out`,
/// while desktop UI fields (`id`, `name`, `description`, `createdAt`, `updatedAt`, `duration`,
/// `thumbnailId`, `markers`, `zoomLevel`, track heights/names/kinds, item labels, composition
/// display metadata) are preserved losslessly.
pub fn merge_non_engine_metadata(out: &mut Value, prior: &Value) {
    merge_metadata_with_mode(out, prior, false);
}

/// Overlay non-engine desktop UI metadata onto an engine-serialized `2.1` project JSON value.
///
/// Unlike [`merge_non_engine_metadata`], this updates UI-owned fields (project name, description,
/// thumbnail, markers, in/out points, viewport scroll/zoom, track names/heights/locks, item labels,
/// and composition display metadata) while still never overwriting engine-owned schema, timing,
/// transform, effect, or media sections.
pub fn merge_non_engine_metadata_overlay(out: &mut Value, overlay: &Value) {
    merge_metadata_with_mode(out, overlay, true);
}

/// The `revision` the project document `json` records, if it is JSON and records one.
pub fn document_revision(json: &str) -> Option<u64> {
    serde_json::from_str::<Value>(json)
        .ok()?
        .get("revision")
        .and_then(Value::as_u64)
}

/// The project file a save writes: the engine's document `engine_json` with the non-engine metadata of the file it
/// replaces (`prior`, skipped when it is not JSON) merged in, then the editor's own document (`editor`) overlaid,
/// stamped with `revision`, pretty-printed and ending in a newline.
pub fn saved_project_json(
    engine_json: &str,
    prior: Option<&str>,
    editor: Option<&str>,
    revision: u64,
) -> Result<String, String> {
    let mut out: Value =
        serde_json::from_str(engine_json).map_err(|e| format!("parse session json: {e}"))?;
    if let Some(prior) = prior.and_then(|text| serde_json::from_str::<Value>(text).ok()) {
        merge_non_engine_metadata(&mut out, &prior);
    }
    if let Some(editor) = editor {
        let editor: Value =
            serde_json::from_str(editor).map_err(|e| format!("parse ui metadata json: {e}"))?;
        merge_non_engine_metadata_overlay(&mut out, &editor);
    }
    if let Some(obj) = out.as_object_mut() {
        obj.insert("revision".into(), json!(revision));
    }
    let mut formatted =
        serde_json::to_string_pretty(&out).map_err(|e| format!("format project json: {e}"))?;
    formatted.push('\n');
    Ok(formatted)
}

fn merge_metadata_with_mode(out: &mut Value, prior: &Value, overwrite_ui: bool) {
    let (Some(out_obj), Some(prior_obj)) = (out.as_object_mut(), prior.as_object()) else {
        return;
    };

    for (key, val) in prior_obj {
        if matches!(
            key.as_str(),
            "schemaVersion" | "metadata" | "media" | "timeline" | "revision"
        ) {
            continue;
        }
        if overwrite_ui && val.is_null() {
            out_obj.remove(key);
        } else {
            out_obj.insert(key.clone(), val.clone());
        }
    }

    if let (Some(out_meta), Some(prior_meta)) = (
        out_obj.get_mut("metadata").and_then(Value::as_object_mut),
        prior_obj.get("metadata").and_then(Value::as_object),
    ) {
        for (key, val) in prior_meta {
            // The engine writes its keys only when they are not the default, so their absence is a value.
            if !ENGINE_METADATA_KEYS.contains(&key.as_str()) && !out_meta.contains_key(key) {
                out_meta.insert(key.clone(), val.clone());
            }
        }
    }

    if let (Some(out_tl), Some(prior_tl)) = (out_obj.get_mut("timeline"), prior_obj.get("timeline"))
    {
        merge_timeline_metadata(out_tl, prior_tl, overwrite_ui);
    }
}

fn merge_timeline_metadata(out_tl: &mut Value, prior_tl: &Value, overwrite_ui: bool) {
    let (Some(out_obj), Some(prior_obj)) = (out_tl.as_object_mut(), prior_tl.as_object()) else {
        return;
    };

    for (key, val) in prior_obj {
        if matches!(
            key.as_str(),
            "tracks"
                | "items"
                | "transitions"
                | "keyframes"
                | "compositions"
                | "masterBusDb"
                | "busAudioEq"
                | "audioBuses"
                | "id"
                | "fps"
                | "durationInFrames"
                | "width"
                | "height"
                | "backgroundColor"
        ) {
            continue;
        }
        if key == "name" {
            if val.is_string() {
                out_obj.insert(key.clone(), val.clone());
            }
            continue;
        }
        if overwrite_ui {
            if val.is_null() {
                out_obj.remove(key);
            } else {
                out_obj.insert(key.clone(), val.clone());
            }
        } else if !out_obj.contains_key(key) {
            out_obj.insert(key.clone(), val.clone());
        }
    }

    if let (Some(out_tracks), Some(prior_tracks)) = (
        out_obj.get_mut("tracks").and_then(Value::as_array_mut),
        prior_obj.get("tracks").and_then(Value::as_array),
    ) {
        merge_keyed_array(out_tracks, prior_tracks, true, overwrite_ui);
    }

    if let (Some(out_items), Some(prior_items)) = (
        out_obj.get_mut("items").and_then(Value::as_array_mut),
        prior_obj.get("items").and_then(Value::as_array),
    ) {
        merge_keyed_array(out_items, prior_items, false, overwrite_ui);
    }

    if let (Some(out_comps), Some(prior_comps)) = (
        out_obj
            .get_mut("compositions")
            .and_then(Value::as_array_mut),
        prior_obj.get("compositions").and_then(Value::as_array),
    ) {
        let mut by_id: HashMap<&str, &Value> = HashMap::new();
        for comp in prior_comps {
            if let Some(id) = comp.get("id").and_then(Value::as_str) {
                by_id.insert(id, comp);
            }
        }
        for out_comp in out_comps.iter_mut() {
            let Some(id) = out_comp
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_owned)
            else {
                continue;
            };
            if let Some(prior_comp) = by_id.get(id.as_str()) {
                merge_timeline_metadata(out_comp, prior_comp, overwrite_ui);
            }
        }
    }
}

fn is_ui_display_key(key: &str, is_track: bool) -> bool {
    if is_track {
        matches!(key, "name" | "kind" | "height" | "locked" | "syncLock")
    } else {
        matches!(
            key,
            "label" | "src" | "audioSrc" | "thumbnailUrl" | "originId" | "linkedGroupId"
        )
    }
}

/// Whether the engine reads an item's `linkedGroupId` ([`linked_group`]): a composition clip's and an audio item's.
fn engine_reads_link(item: &Map<String, Value>) -> bool {
    matches!(
        item.get("type").and_then(Value::as_str),
        Some("composition" | "audio")
    )
}

fn merge_keyed_array(
    out_list: &mut [Value],
    prior_list: &[Value],
    preserve_track_kind: bool,
    overwrite_ui: bool,
) {
    let mut by_id: HashMap<&str, &Map<String, Value>> = HashMap::new();
    for entry in prior_list {
        if let Some(obj) = entry.as_object()
            && let Some(id) = obj.get("id").and_then(Value::as_str)
        {
            by_id.insert(id, obj);
        }
    }

    for out_entry in out_list.iter_mut() {
        let Some(out_obj) = out_entry.as_object_mut() else {
            continue;
        };
        let Some(id) = out_obj.get("id").and_then(Value::as_str).map(str::to_owned) else {
            continue;
        };
        let Some(prior_obj) = by_id.get(id.as_str()) else {
            continue;
        };
        for (key, val) in *prior_obj {
            if preserve_track_kind && key == "items" {
                continue;
            }
            if preserve_track_kind && key == "kind" && val.is_string() {
                out_obj.insert(key.clone(), val.clone());
                continue;
            }
            let engine_mix_keys = if preserve_track_kind {
                ENGINE_TRACK_MIX_KEYS
            } else {
                ENGINE_ITEM_MIX_KEYS
            };
            if engine_mix_keys.contains(&key.as_str()) {
                continue;
            }
            // The engine's link stays, set or not, on an item it reads `linkedGroupId` for: the editor changes it
            // through patches, and the file being overwritten can still hold a link the editor removed.
            if !preserve_track_kind && key == "linkedGroupId" && engine_reads_link(out_obj) {
                continue;
            }
            if overwrite_ui && is_ui_display_key(key, preserve_track_kind) {
                if val.is_null() {
                    out_obj.remove(key);
                } else {
                    out_obj.insert(key.clone(), val.clone());
                }
                continue;
            }
            if !out_obj.contains_key(key) {
                out_obj.insert(key.clone(), val.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests;
