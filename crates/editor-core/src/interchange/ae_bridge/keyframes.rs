use super::AeImportReport;
use super::schema::{AeKeyframe, AeProperty};
use super::values::{
    value_as_bool, value_as_f64, value_as_first_f64, value_as_vec2, value_as_vec3, value_as_vec4,
};
use crate::graph::Expression;
use crate::interchange::InterchangeWarning;
use crate::keyframes::{
    Bezier, Easing, EasingConfig, ItemKeyframes, KeyframeLane, TemporalHandle, UnifiedKeyframe,
};
use editor_types::property::{ExpressionControlKind, PropertyId, PropertyValue};
use serde_json::Value;

const MAX_KEYFRAMES_PER_PROP: usize = 65_536;

pub(super) fn convert_property_keyframes(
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

pub(super) fn convert_vector_component_keyframes(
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

pub(super) fn import_property_expression(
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

pub(super) fn parse_expression_control_kind(raw: &str) -> Option<ExpressionControlKind> {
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

pub(super) fn extract_control_value(
    kind: ExpressionControlKind,
    prop: Option<&AeProperty>,
) -> PropertyValue {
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

pub(super) fn is_item_kf_empty(kf: &ItemKeyframes) -> bool {
    kf.lanes.is_empty()
        && kf.links.is_empty()
        && kf.expressions.is_empty()
        && kf.controls.is_empty()
}
