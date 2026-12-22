use super::super::{
    ProjectError, refuse,
    types::{MaskVertex, MediaFit, MetadataValue, TimelineMarker},
};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

pub(super) fn to_metadata(v: &Value) -> MetadataValue {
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

const LEGACY_TOP_LEVEL_METADATA_KEYS: [&str; 2] = ["particleSystem", "shapeModifiers"];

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
    "autoMark",
    "separatedVectorProperties",
    "masterBusDb",
    "busAudioEq",
    "audioBuses",
    "cameras",
    "lights",
    "extrusions",
    "scene3d",
    "currentFrame",
    "zoomLevel",
    "scrollPosition",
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
    "autoMark",
    "separatedVectorProperties",
    "busAudioEq",
    "cameras",
    "lights",
    "extrusions",
    "scene3d",
];

pub(super) const LOTTIE_ITEM_KEYS: &[&str] = &[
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

pub(super) fn opt_metadata(map: &Map<String, Value>) -> Option<MetadataValue> {
    let mut base = map
        .get("metadata")
        .filter(|v| !v.is_null())
        .map(to_metadata);
    for key in LEGACY_TOP_LEVEL_METADATA_KEYS {
        let Some(raw) = map.get(key).filter(|v| !v.is_null()) else {
            continue;
        };
        match &mut base {
            Some(MetadataValue::Object(obj)) => {
                obj.entry(key.to_owned())
                    .or_insert_with(|| to_metadata(raw));
            }
            None => {
                let mut obj = BTreeMap::new();
                obj.insert(key.to_owned(), to_metadata(raw));
                base = Some(MetadataValue::Object(obj));
            }
            Some(_) => {}
        }
    }
    base
}

pub(super) fn object<'a>(
    value: &'a Value,
    what: &str,
) -> Result<&'a Map<String, Value>, ProjectError> {
    value
        .as_object()
        .ok_or_else(|| refuse(format!("{what} is not an object")))
}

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

pub(super) fn parse_source_frame_offset(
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

pub(crate) fn hex_colour_alpha(text: &str) -> Option<[u8; 4]> {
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
pub(super) fn css_colour_alpha(text: &str) -> Option<[u8; 4]> {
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

pub(super) fn hex_colour(text: &str) -> Option<[u8; 3]> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    Some([(value >> 16) as u8, (value >> 8) as u8, value as u8])
}

pub(super) fn parse_vertex_list(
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
    parse_vertex_list(list, what, warnings)
}

pub(super) fn opt_bool_m(map: &Map<String, Value>, k: &str) -> Option<bool> {
    map.get(k).and_then(Value::as_bool)
}

pub(super) fn opt_f64_m(map: &Map<String, Value>, k: &str) -> Option<f64> {
    map.get(k).and_then(Value::as_f64).filter(|v| v.is_finite())
}

pub(super) fn opt_str_m<'a>(map: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    map.get(k).and_then(Value::as_str)
}

pub(super) fn lower_first(suffix: &str) -> String {
    let mut chars = suffix.chars();
    match chars.next() {
        Some(c) => format!("{}{}", c.to_ascii_lowercase(), chars.as_str()),
        None => String::new(),
    }
}

pub(super) fn hex_rgb(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

pub(super) fn hex_rgba(c: [u8; 4]) -> String {
    if c[3] == 255 {
        format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
    } else {
        format!("#{:02x}{:02x}{:02x}{:02x}", c[0], c[1], c[2], c[3])
    }
}

pub(super) fn metadata_to_value(m: &MetadataValue) -> Value {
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

pub(super) fn path_vertices_to_value(verts: &[MaskVertex]) -> Value {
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

const MARKER_KEYS: &[&str] = &["id", "frame", "label", "color"];

pub(super) fn parse_timeline_markers(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Vec<TimelineMarker>, ProjectError> {
    let Some(entries) = map.get("markers").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let list = entries
        .as_array()
        .ok_or_else(|| refuse(format!("{what}'s `markers` is not a list")))?;
    let mut markers = Vec::with_capacity(list.len());
    for (idx, entry) in list.iter().enumerate() {
        let m_what = format!("{what}'s markers[{idx}]");
        let obj = object(entry, &m_what)?;
        warn_unknown_keys(obj, MARKER_KEYS, &m_what, warnings);
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| refuse(format!("{m_what}.id must be a non-empty string")))?
            .to_owned();
        let frame = obj
            .get("frame")
            .and_then(|v| {
                v.as_i64().or_else(|| {
                    v.as_f64()
                        .filter(|f| f.is_finite() && f.fract() == 0.0 && *f <= i64::MAX as f64)
                        .map(|f| f as i64)
                })
            })
            .filter(|f| *f >= 0)
            .ok_or_else(|| refuse(format!("{m_what}.frame must be an integer >= 0")))?;
        let label = match obj.get("label").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => Some(
                v.as_str()
                    .ok_or_else(|| refuse(format!("{m_what}.label must be a string")))?
                    .to_owned(),
            ),
        };
        let color = match obj.get("color").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => Some(
                v.as_str()
                    .ok_or_else(|| refuse(format!("{m_what}.color must be a string")))?
                    .to_owned(),
            ),
        };
        markers.push(TimelineMarker {
            id,
            frame,
            label,
            color,
        });
    }
    markers.sort_by(|a, b| a.frame.cmp(&b.frame).then_with(|| a.id.cmp(&b.id)));
    Ok(markers)
}

pub(super) const FONT_WEIGHT_ALLOWED: &str = "normal, medium, semibold, bold, or CSS numeric weight 100-900 (100, 200, 300, 400, 500, 600, 700, 800, 900)";
pub(super) const TRANSITION_TIMING_ALLOWED: &str =
    "linear, spring, ease-in, ease-out, ease-in-out, cubic-bezier";
pub(super) const TRANSITION_DIR_ALLOWED: &str = "from-left, from-right, from-top, from-bottom";
pub(super) const MEDIA_FIT_ALLOWED: &str = "contain, cover, stretch";

pub(super) fn parse_media_fit(
    map: &Map<String, Value>,
    what: &str,
) -> Result<Option<MediaFit>, ProjectError> {
    match map.get("fit") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_str() {
            Some("contain") => Ok(Some(MediaFit::Contain)),
            Some("cover") => Ok(Some(MediaFit::Cover)),
            Some("stretch") => Ok(Some(MediaFit::Stretch)),
            _ => Err(invalid_enum_value(what, "fit", v, MEDIA_FIT_ALLOWED)),
        },
    }
}

pub(super) fn parse_transition_timing_val(
    value: Option<&Value>,
    bezier: Option<crate::keyframes::Bezier>,
    what: &str,
) -> Result<crate::transitions::Timing, ProjectError> {
    use crate::transitions::Timing;
    match value {
        None | Some(Value::Null) => Ok(Timing::Linear),
        Some(v) => match v.as_str() {
            Some("linear") | Some("spring") => Ok(Timing::Linear),
            Some("ease-in") => Ok(Timing::EaseIn),
            Some("ease-out") => Ok(Timing::EaseOut),
            Some("ease-in-out") => Ok(Timing::EaseInOut),
            Some("cubic-bezier") => Ok(Timing::CubicBezier(bezier)),
            _ => Err(invalid_enum_value(
                what,
                "timing",
                v,
                TRANSITION_TIMING_ALLOWED,
            )),
        },
    }
}

pub(super) fn parse_transition_dir_val(
    value: Option<&Value>,
    presentation: &str,
    what: &str,
) -> Result<u32, ProjectError> {
    match value {
        None | Some(Value::Null) => Ok(if presentation == "edgeWipe" { 2 } else { 0 }),
        Some(v) => match v.as_str() {
            Some("from-left") => Ok(0),
            Some("from-right") => Ok(1),
            Some("from-top") => Ok(2),
            Some("from-bottom") => Ok(3),
            _ => Err(invalid_enum_value(
                what,
                "direction",
                v,
                TRANSITION_DIR_ALLOWED,
            )),
        },
    }
}

pub(super) fn invalid_enum(what: &str, field: &str, value: &str, allowed: &str) -> ProjectError {
    refuse(format!(
        "{what} has invalid `{field}: {value}` (allowed: {allowed})"
    ))
}

pub(super) fn invalid_enum_value(
    what: &str,
    field: &str,
    value: &Value,
    allowed: &str,
) -> ProjectError {
    refuse(format!(
        "{what} has invalid `{field}: {value}` (allowed: {allowed})"
    ))
}

pub(super) fn parse_font_weight(
    value: &Value,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<u16, ProjectError> {
    let warn_mapped = |warnings: &mut Vec<String>, raw: u16, target_name: &str, target_num: u16| {
        warnings.push(format!(
            "{what}: `fontWeight: {raw}` is mapped to `{target_name}` ({target_num}) because supported weights are normal (400), medium (500), semibold (600), and bold (700)"
        ));
    };
    let map_numeric = |warnings: &mut Vec<String>, num: u64| -> Option<u16> {
        match num {
            100 | 200 | 300 => {
                warn_mapped(warnings, num as u16, "normal", 400);
                Some(400)
            }
            400 => Some(400),
            500 => Some(500),
            600 => Some(600),
            700 => Some(700),
            800 | 900 => {
                warn_mapped(warnings, num as u16, "bold", 700);
                Some(700)
            }
            _ => None,
        }
    };
    match value {
        Value::String(s) => match s.as_str() {
            "normal" => Ok(400),
            "medium" => Ok(500),
            "semibold" => Ok(600),
            "bold" => Ok(700),
            other => other
                .parse::<u64>()
                .ok()
                .and_then(|n| map_numeric(warnings, n))
                .ok_or_else(|| invalid_enum(what, "fontWeight", other, FONT_WEIGHT_ALLOWED)),
        },
        Value::Number(n) => {
            let int = n.as_u64().or_else(|| {
                n.as_f64()
                    .filter(|f| f.is_finite() && f.fract() == 0.0 && *f >= 0.0)
                    .map(|f| f as u64)
            });
            int.and_then(|num| map_numeric(warnings, num))
                .ok_or_else(|| invalid_enum_value(what, "fontWeight", value, FONT_WEIGHT_ALLOWED))
        }
        other => Err(invalid_enum_value(
            what,
            "fontWeight",
            other,
            FONT_WEIGHT_ALLOWED,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opt_metadata_merges_legacy_top_level_particles_and_shape_modifiers() {
        let legacy: Map<String, Value> = serde_json::from_value(json!({
            "particleSystem": { "birthRate": 80.0 },
            "shapeModifiers": [{ "type": "repeater", "copies": 3 }]
        }))
        .expect("object");
        let parsed = opt_metadata(&legacy).expect("merged metadata");
        let MetadataValue::Object(obj) = parsed else {
            panic!("expected metadata object");
        };
        assert!(obj.contains_key("particleSystem"));
        assert!(obj.contains_key("shapeModifiers"));

        // Canonical metadata.* takes precedence over legacy top-level keys while preserving siblings.
        let both: Map<String, Value> = serde_json::from_value(json!({
            "particleSystem": { "birthRate": 10.0 },
            "shapeModifiers": [{ "type": "trimPath" }],
            "metadata": {
                "particleSystem": { "birthRate": 200.0 },
                "customTag": "keep"
            }
        }))
        .expect("object");
        let merged = opt_metadata(&both).expect("merged metadata");
        let MetadataValue::Object(obj) = merged else {
            panic!("expected metadata object");
        };
        assert_eq!(
            obj.get("customTag"),
            Some(&MetadataValue::String("keep".into()))
        );
        let Some(MetadataValue::Object(ps)) = obj.get("particleSystem") else {
            panic!("expected particleSystem object");
        };
        assert_eq!(ps.get("birthRate"), Some(&MetadataValue::Number(200.0)));
        assert!(obj.contains_key("shapeModifiers"));

        // Null legacy fields without metadata remain None.
        let empty: Map<String, Value> = serde_json::from_value(json!({
            "particleSystem": null,
            "shapeModifiers": null
        }))
        .expect("object");
        assert_eq!(opt_metadata(&empty), None);
    }
}
