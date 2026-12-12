use super::super::{
    ProjectError, refuse,
    types::{LayerStyle, LivePreview, Transform3D},
};
use super::helpers::{
    flag, hex_colour_alpha, hex_rgba, number, object, parse_mask_vertices, string,
    warn_unknown_keys,
};
use crate::effects::{EFFECTS, Effect, Param};
use crate::graph::{Binding, Reference};
use crate::pin::CornerPin;
use crate::transforms::{CropSettings, TransformOverride, TransformProperties};
use editor_types::layer::{LayerStyleKind, StrokePosition};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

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

pub fn parse_binding_json(json: &str, what: &str) -> Result<Binding, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("not JSON: {e}"))?;
    parse_binding_with_warnings(&v, what, &mut Vec::new())
}

pub(super) fn parse_corner_pin(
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

pub(super) fn parse_transform_3d(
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

pub(super) fn parse_layer_styles(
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

fn is_warp_effect_kind(kind: &str) -> bool {
    matches!(
        kind,
        "gpu-puppet" | "gpu-puppet-pin" | "gpu-mesh-warp" | "gpu-bezier-warp" | "gpu-liquify"
    )
}

fn is_plugin_effect_kind(kind: &str) -> bool {
    kind.strip_prefix("ofx.").is_some_and(|id| !id.is_empty())
        || kind.strip_prefix("wasm.").is_some_and(|id| !id.is_empty())
}

pub(crate) fn parse_effects_json(json: &str, what: &str) -> Result<Vec<Effect>, ProjectError> {
    let value: Value = serde_json::from_str(json)
        .map_err(|e| refuse(format!("{what}'s `effects` is not JSON: {e}")))?;
    let mut wrapper = Map::new();
    wrapper.insert("effects".to_owned(), value);
    effects(&wrapper, what, &mut Vec::new())
}

pub(super) fn effects(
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
        let enabled = flag(e, "enabled", what)?.unwrap_or(true);
        if e.get("audioPulse").is_some_and(|v| !v.is_null()) {
            if !enabled {
                continue;
            }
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
            if !enabled {
                continue;
            }
            return Err(refuse(format!(
                "{what} has an effect that is not a GPU effect, which 0.1.11 does not draw"
            )));
        }
        let kind = string(effect, "gpuEffectType", what)?;
        let is_warp = is_warp_effect_kind(kind);
        let is_plugin = is_plugin_effect_kind(kind);
        if !EFFECTS.contains(&kind) && !is_warp && !is_plugin {
            if !enabled {
                continue;
            }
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
                let fits = if is_warp || is_plugin {
                    true
                } else {
                    match (&param, key.as_str()) {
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
                            | "lutData" | "skyColor" | "horizonColor" | "masterPoints"
                            | "redPoints" | "greenPoints" | "bluePoints" | "colorA" | "colorB"
                            | "dotColor" | "bgColor" | "direction" | "method" | "mode" | "palette"
                            | "pattern" | "charset" | "glowColor" | "colorBack" | "colorShadow"
                            | "colorHighlight" | "distortionShape" | "colorFront" | "grid" | "type"
                            | "dotStyle" | "style" | "charSet" | "customChars" | "font"
                            | "textColor" | "inkColor" | "paperColor" | "order" | "orientation",
                        ) => true,
                        (
                            Param::Number(_),
                            "invert" | "horizontal" | "vertical" | "invertMask" | "showMask"
                            | "animate" | "originalColors" | "inverted" | "matchSourceColor"
                            | "transparentBg" | "edgeDetect" | "keyColor" | "shape" | "preset"
                            | "customStops" | "lutName" | "lutSize" | "lutData" | "skyColor"
                            | "horizonColor" | "masterPoints" | "redPoints" | "greenPoints"
                            | "bluePoints" | "colorA" | "colorB" | "dotColor" | "bgColor"
                            | "direction" | "method" | "mode" | "palette" | "pattern" | "charset"
                            | "glowColor" | "colorBack" | "colorShadow" | "colorHighlight"
                            | "distortionShape" | "colorFront" | "grid" | "type" | "dotStyle"
                            | "style" | "charSet" | "customChars" | "font" | "textColor"
                            | "inkColor" | "paperColor" | "order" | "orientation",
                        ) => false,
                        (Param::Number(_), _) => true,
                        _ => false,
                    }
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
            enabled,
            params,
        });
    }
    Ok(out)
}

pub(super) fn transform_props_to_value(t: &TransformProperties) -> Value {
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

pub(super) fn binding_to_value(b: &Binding) -> Value {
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

pub(super) fn crop_to_value(c: &CropSettings) -> Value {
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

pub(super) fn effects_to_value(effects: &[Effect]) -> Value {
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
                    "enabled": e.enabled,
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

pub(super) fn layer_styles_to_value(styles: &[LayerStyle]) -> Value {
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
