use super::super::{
    ProjectError, SCHEMA_VERSION, refuse,
    timeline::validate_timeline,
    types::{
        Camera3D, CameraDepthOfField, CameraNodeMode, ColorManagement, Composition, Item, Light3D,
        Light3DKind, LightFalloff, Project, Timeline, Track, WorkingFormat,
    },
};
use super::audio::{audio_bus, audio_eq_from_value, routing};
use super::helpers::{
    flag, hex_colour, number, object, required_number, string, warn_unknown_keys,
};
use super::items::{item, parse_extrusion};
use super::keyframes::parse_item_keyframes_with_warnings;
use super::templates::composition_controls;
use crate::keyframes::{Bezier, ItemKeyframes};
use crate::transitions::{
    Property as TransitionProperty, Timing, Transition, is_supported_transition, resolve_windows,
};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};

#[derive(Default)]
pub struct ReadMemo {
    pub(in crate::project) items: HashMap<String, (Value, Item, Vec<String>)>,
    pub(in crate::project) keyframes: HashMap<String, (Value, ItemKeyframes, Vec<String>)>,
}

const METADATA_KEYS: &[&str] = &[
    "width",
    "height",
    "fps",
    "backgroundColor",
    "workingFormat",
    "colorManagement",
];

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
    "cameras",
    "lights",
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
    "dsp",
    "plugins",
    "audioEq",
    "color",
    "isGroup",
    "isCollapsed",
    "parentTrackId",
];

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
    "cameras",
    "lights",
];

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

fn read_project(root: &Value, memo: Option<&mut ReadMemo>) -> Result<Project, ProjectError> {
    let mut project = read_document(root, memo)?;
    project.warn_routing();
    Ok(project)
}

impl Project {
    /// Warns about routing that cannot be honoured (an unknown bus, a loop of buses).
    pub(super) fn warn_routing(&mut self) {
        let mut routing_warnings = Vec::new();
        self.mixer_strips(&mut routing_warnings);
        self.warnings.extend(routing_warnings);
    }
}

/// The project a document describes, before its routing is checked.
pub(super) fn read_document(
    root: &Value,
    memo: Option<&mut ReadMemo>,
) -> Result<Project, ProjectError> {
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
        locked: flag(map, "locked", &what)?.unwrap_or(false),
        sync_locked: flag(map, "syncLock", &what)?.unwrap_or(true),
        routing: routing(map, &what, warnings)?,
        audio_eq: map
            .get("audioEq")
            .filter(|v| !v.is_null())
            .and_then(audio_eq_from_value),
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

pub(super) fn composition(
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
            duration_in_frames: super::helpers::whole_frames(map, "durationInFrames", &what)?,
            width: required_number(map, "width", &what)?,
            height: required_number(map, "height", &what)?,
            background,
            bus_audio_eq,
            controls,
        },
    ))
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
    let mut extrusions = BTreeMap::new();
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
            Item::Image(l) => {
                if let Some(obj) = entry.as_object()
                    && let Some(ext) = parse_extrusion(obj, &format!("item `{}`", l.id), warnings)?
                {
                    extrusions.insert(l.id.clone(), ext);
                }
                layers.push(*l);
            }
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
    let mut cameras = Vec::new();
    if let Some(entries) = map.get("cameras").filter(|v| !v.is_null()) {
        for v in entries
            .as_array()
            .ok_or_else(|| refuse(format!("{what}'s `cameras` is not a list")))?
        {
            cameras.push(parse_camera_3d(v, warnings)?);
        }
    }
    let mut lights = Vec::new();
    if let Some(entries) = map.get("lights").filter(|v| !v.is_null()) {
        for v in entries
            .as_array()
            .ok_or_else(|| refuse(format!("{what}'s `lights` is not a list")))?
        {
            lights.push(parse_light_3d(v, warnings)?);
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
        cameras,
        lights,
        extrusions,
    };
    validate_timeline(&timeline, what)?;
    Ok(timeline)
}

const CAMERA_KEYS: &[&str] = &[
    "id",
    "name",
    "trackId",
    "from",
    "durationInFrames",
    "mode",
    "position",
    "pointOfInterest",
    "orientation",
    "rotation",
    "focalLengthMm",
    "filmSizeMm",
    "zoomPx",
    "nearPlane",
    "farPlane",
    "dof",
    "parentId",
    "enabled",
];

const CAMERA_DOF_KEYS: &[&str] = &["enabled", "focusDistance", "aperture", "blurLevel", "fStop"];

fn parse_vec3(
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

fn parse_camera_3d(value: &Value, warnings: &mut Vec<String>) -> Result<Camera3D, ProjectError> {
    let map = object(value, "a 3D camera")?;
    let id = string(map, "id", "a 3D camera")?.to_owned();
    let what = format!("camera `{id}`");
    warn_unknown_keys(map, CAMERA_KEYS, &what, warnings);
    let name = map
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Camera")
        .to_owned();
    let track_id = map
        .get("trackId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let from = map.get("from").and_then(Value::as_i64).unwrap_or(0);
    let duration_in_frames = map
        .get("durationInFrames")
        .and_then(Value::as_i64)
        .unwrap_or(i64::MAX / 4)
        .max(1);
    let mode = match map.get("mode").and_then(Value::as_str) {
        None => CameraNodeMode::TwoNode,
        Some(s) => CameraNodeMode::from_str_id(s)
            .ok_or_else(|| refuse(format!("{what}: unknown camera mode `{s}`")))?,
    };
    let focal_length_mm = number(map, "focalLengthMm", &what)?
        .unwrap_or(50.0)
        .max(1.0);
    let film_size_mm = number(map, "filmSizeMm", &what)?.unwrap_or(36.0).max(1.0);
    let zoom_px = number(map, "zoomPx", &what)?.filter(|z| z.is_finite() && *z > 0.0);
    let near_plane = number(map, "nearPlane", &what)?.unwrap_or(1.0).max(0.01);
    let far_plane = number(map, "farPlane", &what)?
        .unwrap_or(100_000.0)
        .max(near_plane + 1.0);
    let dof = match map.get("dof").filter(|v| !v.is_null()) {
        None => CameraDepthOfField::default(),
        Some(v) => {
            let dwhat = format!("{what}'s dof");
            let dmap = object(v, &dwhat)?;
            warn_unknown_keys(dmap, CAMERA_DOF_KEYS, &dwhat, warnings);
            CameraDepthOfField {
                enabled: flag(dmap, "enabled", &dwhat)?.unwrap_or(false),
                focus_distance: number(dmap, "focusDistance", &dwhat)?
                    .unwrap_or(1000.0)
                    .max(1.0),
                aperture: number(dmap, "aperture", &dwhat)?.unwrap_or(30.0).max(0.0),
                blur_level: number(dmap, "blurLevel", &dwhat)?.unwrap_or(1.0).max(0.0),
                f_stop: number(dmap, "fStop", &dwhat)?.unwrap_or(2.8).max(0.1),
            }
        }
    };
    let parent_id = map
        .get("parentId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let enabled = flag(map, "enabled", &what)?.unwrap_or(true);
    Ok(Camera3D {
        id,
        name,
        track_id,
        from,
        duration_in_frames,
        mode,
        position: parse_vec3(map, "position", [0.0, 0.0, -1000.0], &what)?,
        point_of_interest: parse_vec3(map, "pointOfInterest", [0.0, 0.0, 0.0], &what)?,
        orientation: parse_vec3(map, "orientation", [0.0, 0.0, 0.0], &what)?,
        rotation: parse_vec3(map, "rotation", [0.0, 0.0, 0.0], &what)?,
        focal_length_mm,
        film_size_mm,
        zoom_px,
        near_plane,
        far_plane,
        dof,
        parent_id,
        enabled,
    })
}

const LIGHT_KEYS: &[&str] = &[
    "id",
    "name",
    "trackId",
    "from",
    "durationInFrames",
    "kind",
    "color",
    "intensity",
    "falloff",
    "radius",
    "falloffDistance",
    "coneAngleDeg",
    "coneFeather",
    "castsShadows",
    "shadowDarkness",
    "shadowDiffusion",
    "shadowBias",
    "position",
    "target",
    "direction",
    "parentId",
    "enabled",
];

fn parse_light_3d(value: &Value, warnings: &mut Vec<String>) -> Result<Light3D, ProjectError> {
    let map = object(value, "a 3D light")?;
    let id = string(map, "id", "a 3D light")?.to_owned();
    let what = format!("light `{id}`");
    warn_unknown_keys(map, LIGHT_KEYS, &what, warnings);
    let kind = match map.get("kind").and_then(Value::as_str) {
        None => Light3DKind::Spot,
        Some(s) => Light3DKind::from_str_id(s)
            .ok_or_else(|| refuse(format!("{what}: unknown light kind `{s}`")))?,
    };
    let track_id = map
        .get("trackId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let from = map.get("from").and_then(Value::as_i64).unwrap_or(0);
    let duration_in_frames = map
        .get("durationInFrames")
        .and_then(Value::as_i64)
        .unwrap_or(i64::MAX / 4)
        .max(1);
    let mut light = Light3D::with_defaults(id, track_id, from, duration_in_frames, kind);
    if let Some(name) = map.get("name").and_then(Value::as_str) {
        light.name = name.to_owned();
    }
    light.color = parse_vec3(map, "color", light.color, &what)?;
    if let Some(v) = number(map, "intensity", &what)? {
        light.intensity = v.max(0.0);
    }
    if let Some(s) = map.get("falloff").and_then(Value::as_str) {
        light.falloff = LightFalloff::from_str_id(s)
            .ok_or_else(|| refuse(format!("{what}: unknown light falloff `{s}`")))?;
    }
    if let Some(v) = number(map, "radius", &what)? {
        light.radius = v.max(1.0);
    }
    if let Some(v) = number(map, "falloffDistance", &what)? {
        light.falloff_distance = v.max(1.0);
    }
    if let Some(v) = number(map, "coneAngleDeg", &what)? {
        light.cone_angle_deg = v.clamp(1.0, 178.0);
    }
    if let Some(v) = number(map, "coneFeather", &what)? {
        light.cone_feather = v.clamp(0.0, 1.0);
    }
    if let Some(v) = flag(map, "castsShadows", &what)? {
        light.casts_shadows = v;
    }
    if let Some(v) = number(map, "shadowDarkness", &what)? {
        light.shadow_darkness = v.clamp(0.0, 1.0);
    }
    if let Some(v) = number(map, "shadowDiffusion", &what)? {
        light.shadow_diffusion = v.clamp(0.0, 16.0);
    }
    if let Some(v) = number(map, "shadowBias", &what)? {
        light.shadow_bias = v.clamp(0.0, 0.1);
    }
    light.position = parse_vec3(map, "position", light.position, &what)?;
    light.target = parse_vec3(map, "target", light.target, &what)?;
    light.direction = parse_vec3(map, "direction", light.direction, &what)?;
    light.parent_id = map
        .get("parentId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    light.enabled = flag(map, "enabled", &what)?.unwrap_or(true);
    Ok(light)
}

pub(crate) struct ParsedItemsPayload {
    pub items: Vec<Item>,
    pub extrusions: BTreeMap<String, super::super::types::ExtrusionSettings>,
}

pub(crate) fn parse_tracks_json(tracks_json: &str) -> Result<Vec<Track>, ProjectError> {
    let val: Value =
        serde_json::from_str(tracks_json).map_err(|e| refuse(format!("tracks JSON: {e}")))?;
    let list = val
        .as_array()
        .ok_or_else(|| refuse("tracksJson must be a JSON array"))?;
    let mut warnings = Vec::new();
    let mut tracks = Vec::with_capacity(list.len());
    let mut seen = std::collections::HashSet::with_capacity(list.len());
    for entry in list {
        let parsed = track(entry, &mut warnings)?;
        if parsed.id.is_empty() {
            return Err(refuse("track id must not be empty"));
        }
        if !parsed.order.is_finite() || !parsed.volume.is_finite() {
            return Err(refuse(format!(
                "track `{}` has non-finite order or volume",
                parsed.id
            )));
        }
        if !seen.insert(parsed.id.clone()) {
            return Err(refuse(format!("duplicate track id `{}`", parsed.id)));
        }
        tracks.push(parsed);
    }
    Ok(tracks)
}

pub(crate) fn parse_items_json(items_json: &str) -> Result<ParsedItemsPayload, ProjectError> {
    let val: Value =
        serde_json::from_str(items_json).map_err(|e| refuse(format!("items JSON: {e}")))?;
    parse_items_value(&val)
}

pub(crate) fn parse_items_value(val: &Value) -> Result<ParsedItemsPayload, ProjectError> {
    let list = val
        .as_array()
        .ok_or_else(|| refuse("itemsJson must be a JSON array"))?;
    let mut warnings = Vec::new();
    let mut items = Vec::with_capacity(list.len());
    let mut extrusions = BTreeMap::new();
    let mut seen = std::collections::HashSet::with_capacity(list.len());
    for entry in list {
        let parsed = item(entry, false, &mut warnings)?;
        let id = parsed.id().to_owned();
        if id.is_empty() {
            return Err(refuse("item id must not be empty"));
        }
        if !seen.insert(id.clone()) {
            return Err(refuse(format!("duplicate item id `{id}` in upsertItems")));
        }
        if let Item::Image(l) = &parsed
            && let Some(obj) = entry.as_object()
            && let Some(ext) = parse_extrusion(obj, &format!("item `{}`", l.id), &mut warnings)?
        {
            extrusions.insert(l.id.clone(), ext);
        }
        items.push(parsed);
    }
    Ok(ParsedItemsPayload { items, extrusions })
}

pub(crate) struct ParsedPatchedItemsPayload {
    pub(crate) items: Vec<Item>,
    pub(crate) old_spans: std::collections::HashMap<String, (i64, i64)>,
}

pub(crate) enum PatchItemsParseError {
    Parse(String),
    Invalid(String),
    NotFound(String),
}

pub(crate) fn parse_patched_items_json(
    tl: &Timeline,
    patches_json: &str,
) -> Result<ParsedPatchedItemsPayload, PatchItemsParseError> {
    let raw: Value = serde_json::from_str(patches_json)
        .map_err(|e| PatchItemsParseError::Parse(format!("patches JSON: {e}")))?;
    let patch_list = raw
        .as_array()
        .ok_or_else(|| PatchItemsParseError::Parse("patchesJson must be a JSON array".into()))?;

    let mut merged_entries = Vec::with_capacity(patch_list.len());
    let mut old_spans = std::collections::HashMap::with_capacity(patch_list.len());
    let mut seen = std::collections::HashSet::with_capacity(patch_list.len());

    for entry in patch_list {
        let patch_obj = entry.as_object().ok_or_else(|| {
            PatchItemsParseError::Invalid("each entry in patchesJson must be a JSON object".into())
        })?;
        let id = patch_obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                PatchItemsParseError::Invalid(
                    "patchItems entry requires a non-empty string `id`".into(),
                )
            })?;
        if !seen.insert(id.to_owned()) {
            return Err(PatchItemsParseError::Invalid(format!(
                "duplicate item id `{id}` in patchItems"
            )));
        }
        let Some(mut base_val) = super::write::serialize_item_in_timeline(tl, id) else {
            return Err(PatchItemsParseError::NotFound(format!("item `{id}`")));
        };
        let base_obj = base_val.as_object_mut().ok_or_else(|| {
            PatchItemsParseError::Invalid(format!("failed to serialize authoritative item `{id}`"))
        })?;
        if let Some(old_from) = base_obj.get("from").and_then(Value::as_i64)
            && let Some(old_dur) = base_obj.get("durationInFrames").and_then(Value::as_i64)
        {
            old_spans.insert(id.to_owned(), (old_from, old_from + old_dur));
        }
        if let Some(patch_type) = patch_obj.get("type") {
            if patch_type.is_null() {
                return Err(PatchItemsParseError::Invalid(format!(
                    "patchItems cannot clear `type` on `{id}`"
                )));
            }
            fn normalize_kind(v: &Value) -> Option<&str> {
                match v.as_str() {
                    Some("gltfModel") => Some("gltf"),
                    other => other,
                }
            }
            if base_obj.get("type").and_then(normalize_kind) != normalize_kind(patch_type) {
                return Err(PatchItemsParseError::Invalid(format!(
                    "patchItems cannot change `type` on `{id}`"
                )));
            }
        }
        if base_obj.get("type").and_then(Value::as_str) == Some("text")
            && !patch_obj.contains_key("textSpans")
        {
            if patch_obj.contains_key("text") {
                base_obj.remove("textSpans");
            } else {
                const SPAN_STYLE_KEYS: &[&str] = &[
                    "color",
                    "fontSize",
                    "fontFamily",
                    "fontWeight",
                    "fontStyle",
                    "letterSpacing",
                    "underline",
                ];
                let touched_span_keys: Vec<&str> = SPAN_STYLE_KEYS
                    .iter()
                    .copied()
                    .filter(|k| patch_obj.contains_key(*k))
                    .collect();
                if !touched_span_keys.is_empty()
                    && let Some(Value::Array(spans)) = base_obj.get_mut("textSpans")
                {
                    for span in spans.iter_mut() {
                        if let Some(span_obj) = span.as_object_mut() {
                            for key in &touched_span_keys {
                                span_obj.remove(*key);
                            }
                        }
                    }
                }
            }
        }
        if patch_obj.contains_key("metadataPatch") {
            if patch_obj.contains_key("metadata") {
                return Err(PatchItemsParseError::Invalid(format!(
                    "patchItems entry for `{id}` cannot set both `metadata` and `metadataPatch`"
                )));
            }
            let meta_patch = patch_obj
                .get("metadataPatch")
                .and_then(Value::as_object)
                .ok_or_else(|| {
                    PatchItemsParseError::Invalid(format!(
                        "patchItems `metadataPatch` on `{id}` must be a JSON object"
                    ))
                })?;
            let mut next_meta = base_obj
                .get("metadata")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            for (mk, mv) in meta_patch {
                if mv.is_null() {
                    next_meta.remove(mk);
                } else {
                    next_meta.insert(mk.clone(), mv.clone());
                }
            }
            if next_meta.is_empty() {
                base_obj.remove("metadata");
            } else {
                base_obj.insert("metadata".into(), Value::Object(next_meta));
            }
        }
        for (k, v) in patch_obj {
            if matches!(k.as_str(), "id" | "type" | "metadataPatch" | "extrusion") {
                continue;
            }
            if k == "audioEq" && v.is_null() {
                base_obj.retain(|bk, _| !bk.starts_with("audioEq"));
                continue;
            }
            if v.is_null() {
                base_obj.remove(k);
            } else {
                base_obj.insert(k.clone(), v.clone());
            }
        }
        merged_entries.push(base_val);
    }

    let parsed = parse_items_value(&Value::Array(merged_entries))
        .map_err(|e| PatchItemsParseError::Parse(e.0))?;
    Ok(ParsedPatchedItemsPayload {
        items: parsed.items,
        old_spans,
    })
}

pub(crate) fn parse_composition_json(
    composition_json: &str,
) -> Result<(String, Composition), ProjectError> {
    let val: Value = serde_json::from_str(composition_json)
        .map_err(|e| refuse(format!("composition JSON: {e}")))?;
    let mut warnings = Vec::new();
    composition(&val, &mut warnings)
}

pub(crate) fn parse_audio_eq_json(
    eq_json: &str,
) -> Result<crate::audio_dsp::AudioEqSettings, ProjectError> {
    let val: Value =
        serde_json::from_str(eq_json).map_err(|e| refuse(format!("audio EQ JSON: {e}")))?;
    audio_eq_from_value(&val).ok_or_else(|| refuse("busAudioEq must be a JSON object"))
}
