use super::super::{
    ProjectError, SCHEMA_VERSION, refuse,
    timeline::validate_timeline,
    types::{ColorManagement, Composition, Item, Project, Timeline, Track, WorkingFormat},
};
use super::audio::{audio_bus, audio_eq_from_value, routing};
use super::helpers::{
    flag, hex_colour, number, object, required_number, string, warn_unknown_keys,
};
use super::items::item;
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
