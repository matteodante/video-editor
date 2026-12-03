use super::{
    ProjectError,
    items::{effects, vertices},
    refuse,
    types::{LivePreview, MaskVertex},
};
use crate::graph::{Binding, parse_binding_with_warnings};
use crate::transforms::{CropSettings, TransformOverride, TransformProperties};
use serde_json::{Map, Value};

pub(super) const METADATA_KEYS: &[&str] = &["width", "height", "fps", "backgroundColor"];

pub(super) const TIMELINE_KEYS: &[&str] = &[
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
    "currentFrame",
    "zoomLevel",
    "scrollPosition",
];

pub(super) const TRACK_KEYS: &[&str] = &[
    "id", "name", "kind", "height", "locked", "syncLock", "visible", "muted", "solo", "order",
    "items", "volume",
];

pub(super) const COMPOSITION_KEYS: &[&str] = &[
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

pub(super) const TRANSFORM_KEYS: &[&str] = &[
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

pub(super) const CROP_KEYS: &[&str] = &["left", "right", "top", "bottom", "softness", "refit"];

pub(super) fn object<'a>(
    value: &'a Value,
    what: &str,
) -> Result<&'a Map<String, Value>, ProjectError> {
    value
        .as_object()
        .ok_or_else(|| refuse(format!("{what} is not an object")))
}

/// Records structured warnings for unknown extra UI keys while allowing parsing to succeed (D24).
pub(super) fn warn_unknown_keys(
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

/// A number, `None` for an absent key or `null`.
pub(super) fn number(
    map: &Map<String, Value>,
    key: &str,
    what: &str,
) -> Result<Option<f64>, ProjectError> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .map(Some)
            .ok_or_else(|| refuse(format!("{what}: `{key}` is not a number"))),
    }
}

pub(super) fn required_number(
    map: &Map<String, Value>,
    key: &str,
    what: &str,
) -> Result<f64, ProjectError> {
    number(map, key, what)?.ok_or_else(|| refuse(format!("{what} has no `{key}`")))
}

pub(super) fn string<'a>(
    map: &'a Map<String, Value>,
    key: &str,
    what: &str,
) -> Result<&'a str, ProjectError> {
    map.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| refuse(format!("{what} has no `{key}` string")))
}

pub(super) fn flag(
    map: &Map<String, Value>,
    key: &str,
    what: &str,
) -> Result<Option<bool>, ProjectError> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_bool()
            .map(Some)
            .ok_or_else(|| refuse(format!("{what}: `{key}` is not true or false"))),
    }
}

pub(super) fn whole_frames(
    map: &Map<String, Value>,
    key: &str,
    what: &str,
) -> Result<i64, ProjectError> {
    let v = required_number(map, key, what)?;
    if v.fract() != 0.0 {
        return Err(refuse(format!("{what}: `{key}` is not a whole frame")));
    }
    Ok(v as i64)
}

/// `#rrggbb` (opaque) or `#rrggbbaa`.
pub(super) fn hex_colour_alpha(text: &str) -> Option<[u8; 4]> {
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

pub(super) fn hex_colour(text: &str) -> Option<[u8; 3]> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    Some([(value >> 16) as u8, (value >> 8) as u8, value as u8])
}

/// Whether a controls-override value overrides nothing (absent, null, an empty object or list).
pub(super) fn empty_overrides(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::Object(m)) => m.is_empty(),
        Some(Value::Array(l)) => l.is_empty(),
        Some(_) => false,
    }
}

/// An item's `livePreview` (M4/M5): transform, pathVertices (on masks/shapes) and effects.
pub(super) fn live_preview(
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
        Some(vertices(live, &what, warnings)?)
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

pub(super) fn transform(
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

pub(super) fn crop(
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

/// An item's `transformParent`, if it has one.
pub(super) fn binding(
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

/// Mask vertex list used by masks and vector shapes.
pub(super) fn parse_mask_vertices(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Vec<MaskVertex>, ProjectError> {
    let list = match map.get("pathVertices") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(list)) => list,
        Some(_) => return Err(refuse(format!("{what}: `pathVertices` is not a list"))),
    };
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
