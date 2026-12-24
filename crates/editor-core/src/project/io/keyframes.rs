use super::helpers::{
    hex_colour_alpha, metadata_to_value, parse_vertex_list, path_vertices_to_value, to_metadata,
};
use crate::graph::{Expression, Link};
use crate::keyframes::{
    Bezier, Easing, EasingConfig, ItemKeyframes, KeyframeLane, Spatial, Spring, TemporalHandle,
    UnifiedKeyframe, sanitize_spring_params,
};
use crate::motion::{
    MotionAnimationLayer, MotionLayerBlendMode, MotionLayerTrack, MotionModifier,
    MotionModifierChannelGains, MotionModifierKind,
};
use crate::property_registry::PropertyRegistry;
use editor_types::property::{PropertyId, PropertyKind, PropertyValue};
use serde_json::{Map, Value, json};

/// The `language` of an After Effects expression; an expression without one is in the 0.1.11
/// language (`expression::legacy`).
pub const EXPRESSION_LANGUAGE_AE: &str = "ae";

pub fn parse_item_keyframes_json(json: &str) -> Result<(String, ItemKeyframes), String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("not JSON: {e}"))?;
    parse_item_keyframes_with_warnings(&v, &mut Vec::new())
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

pub(super) fn kf_list<'a>(
    map: &'a Map<String, Value>,
    key: &str,
    what: &str,
) -> Result<&'a [Value], String> {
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
    let id = k
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let source = k.get("source").filter(|v| !v.is_null()).map(to_metadata);
    let mut kf = UnifiedKeyframe::scalar(
        kf_required(k, "frame", what)?,
        kf_required(k, "value", what)?,
        kf_easing(k.get("easing"), what)?,
        kf_easing_config(k.get("easingConfig"), what, warnings)?,
    );
    kf.id = id;
    kf.source = source;
    Ok(kf)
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
            } else if let Some(arr) = val.as_array().filter(|a| a.len() == 3 || a.len() == 4) {
                Ok(PropertyValue::ColorRgba([
                    arr[0].as_f64().ok_or_else(|| format!("{what}: color[0]"))? as f32,
                    arr[1].as_f64().ok_or_else(|| format!("{what}: color[1]"))? as f32,
                    arr[2].as_f64().ok_or_else(|| format!("{what}: color[2]"))? as f32,
                    arr.get(3).and_then(Value::as_f64).unwrap_or(1.0) as f32,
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

fn is_light_linkable_scalar(id: &PropertyId) -> bool {
    matches!(
        id,
        PropertyId::Z
            | PropertyId::LightIntensity
            | PropertyId::LightConeAngle
            | PropertyId::LightConeFeather
            | PropertyId::LightTargetX
            | PropertyId::LightTargetY
            | PropertyId::LightTargetZ
            | PropertyId::LightDirectionX
            | PropertyId::LightDirectionY
            | PropertyId::LightDirectionZ
    )
}

fn is_particle_linkable_scalar(id: &PropertyId) -> bool {
    matches!(
        id,
        PropertyId::ParticleBirthRate
            | PropertyId::ParticleLongevity
            | PropertyId::ParticleVelocity
            | PropertyId::ParticleGravity
            | PropertyId::ParticleSize
    )
}

fn resolve_linkable_id(
    name: &str,
    enabled: bool,
    what: &str,
) -> Result<Option<PropertyId>, String> {
    if let Some(id) = PropertyRegistry::parse_id(name) {
        if PropertyRegistry::is_evaluated_transform_linkable(&id)
            || is_light_linkable_scalar(&id)
            || is_particle_linkable_scalar(&id)
        {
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
        || is_light_linkable_scalar(target)
        || is_particle_linkable_scalar(target)
        || crate::compose::is_text_property(target)
        || crate::compose::is_shape_property(target)
        || matches!(
            target,
            PropertyId::LightColor
                | PropertyId::ParticleColor
                | PropertyId::ParticleSeed
                | PropertyId::Effect { .. }
                | PropertyId::ExpressionControl { .. }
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

pub(super) fn parse_item_keyframes_with_warnings(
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

pub(super) fn parse_keyframe(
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
            if !matches!(kind, PropertyKind::Vec2 | PropertyKind::Vec3) {
                warnings.push(format!(
                    "{what}: ignoring spatial tangents on non-vector property ({kind:?})"
                ));
                None
            } else {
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
                    continuous: s.get("continuous").and_then(Value::as_bool),
                })
            }
        }
        None => None,
    };
    let id = ko
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let source = ko.get("source").filter(|v| !v.is_null()).map(to_metadata);
    Ok(UnifiedKeyframe {
        id,
        frame: kf_required(ko, "frame", what)?,
        value: parse_property_value(kind, ko.get("value"), what, warnings)?,
        easing: kf_easing(ko.get("easing"), what)?,
        config: kf_easing_config(ko.get("easingConfig"), what, warnings)?,
        ease_in: ease.0,
        ease_out: ease.1,
        spatial,
        source,
    })
}

fn motion_transform_property(name: &str) -> Option<PropertyId> {
    let id = PropertyRegistry::parse_id(name)?;
    id.is_transform_scalar().then_some(id)
}

pub(super) fn parse_motion_layers_with_warnings(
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
        let id = layer
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let name = layer
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let source = layer
            .get("source")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let source_preset_id = layer
            .get("sourcePresetId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        out.push(MotionAnimationLayer {
            id,
            name,
            enabled,
            source,
            source_preset_id,
            tracks,
        });
    }
    Ok(out)
}

pub(super) fn parse_motion_modifiers_with_warnings(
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
        let version = m
            .get("version")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok());
        let id = m
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        out.push(MotionModifier {
            version,
            id,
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

pub(super) fn keyframe_to_value(k: &UnifiedKeyframe) -> Value {
    let mut m = Map::new();
    if let Some(id) = &k.id {
        m.insert("id".into(), Value::String(id.clone()));
    }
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
    if let Some(sp) = &k.spatial
        && matches!(k.value, PropertyValue::Vec2(_) | PropertyValue::Vec3(_))
    {
        let mut sm = Map::new();
        if let Some(it) = sp.in_tangent {
            sm.insert("inTangent".into(), json!([it[0], it[1]]));
        }
        if let Some(ot) = sp.out_tangent {
            sm.insert("outTangent".into(), json!([ot[0], ot[1]]));
        }
        if let Some(continuous) = sp.continuous {
            sm.insert("continuous".into(), Value::Bool(continuous));
        }
        m.insert("spatial".into(), Value::Object(sm));
    }
    if let Some(source) = &k.source {
        m.insert("source".into(), metadata_to_value(source));
    }
    Value::Object(m)
}

pub(super) fn keyframes_to_value(item_id: &str, k: &ItemKeyframes) -> Value {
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

pub(super) fn motion_layers_to_value(layers: &[MotionAnimationLayer]) -> Value {
    Value::Array(
        layers
            .iter()
            .map(|l| {
                let mut m = Map::new();
                if !l.id.is_empty() {
                    m.insert("id".into(), Value::String(l.id.clone()));
                }
                if !l.name.is_empty() {
                    m.insert("name".into(), Value::String(l.name.clone()));
                }
                m.insert("enabled".into(), Value::Bool(l.enabled));
                if let Some(source) = &l.source {
                    m.insert("source".into(), Value::String(source.clone()));
                }
                if let Some(preset_id) = &l.source_preset_id {
                    m.insert("sourcePresetId".into(), Value::String(preset_id.clone()));
                }
                m.insert(
                    "tracks".into(),
                    Value::Array(
                        l.tracks
                            .iter()
                            .map(|t| {
                                let blend = match t.blend {
                                    MotionLayerBlendMode::Add => "add",
                                    MotionLayerBlendMode::Multiply => "multiply",
                                };
                                json!({
                                    "property": PropertyRegistry::canonical_key(&t.property),
                                    "blend": blend,
                                    "keyframes": t.keyframes.iter().map(keyframe_to_value).collect::<Vec<_>>(),
                                })
                            })
                            .collect(),
                    ),
                );
                Value::Object(m)
            })
            .collect(),
    )
}

pub(super) fn motion_modifiers_to_value(mods: &[MotionModifier]) -> Value {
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
                if let Some(version) = mm.version {
                    m.insert("version".into(), json!(version));
                }
                if !mm.id.is_empty() {
                    m.insert("id".into(), Value::String(mm.id.clone()));
                }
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
