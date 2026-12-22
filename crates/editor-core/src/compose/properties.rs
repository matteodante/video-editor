use super::Scene;
use crate::graph;
use crate::project::Layer;
use crate::shape::ShapeStyle;
use crate::text::{TextShadow, TextStyle};
use editor_types::property::{PropertyId, PropertyValue};

/// A layer's effects at `frame` with expressions applied to their parameters.
pub fn express_effects(
    scene: &Scene,
    layer: &Layer,
    effects: &mut [crate::effects::Effect],
    frame: i64,
) {
    graph::expressed_effects(
        scene,
        &layer.id,
        effects,
        scene.frame_time(frame),
        scene.fps,
    );
}

pub fn is_text_property(p: &PropertyId) -> bool {
    matches!(
        p,
        PropertyId::SourceText
            | PropertyId::TextColor
            | PropertyId::FontSize
            | PropertyId::LineHeight
            | PropertyId::TextPadding
            | PropertyId::BackgroundRadius
            | PropertyId::TextShadowOffsetX
            | PropertyId::TextShadowOffsetY
            | PropertyId::TextShadowBlur
            | PropertyId::TextPathFirstMargin
            | PropertyId::TextPathLastMargin
            | PropertyId::TextAnimator { .. }
            | PropertyId::TextSelector { .. }
            | PropertyId::StrokeWidth
    )
}

pub fn is_shape_property(p: &PropertyId) -> bool {
    matches!(
        p,
        PropertyId::FillColor
            | PropertyId::StrokeColor
            | PropertyId::StrokeWidth
            | PropertyId::TrimPathStart
            | PropertyId::TrimPathEnd
            | PropertyId::TrimPathOffset
            | PropertyId::TaperStartWidth
            | PropertyId::TaperEndWidth
            | PropertyId::TaperStartLength
            | PropertyId::TaperEndLength
    )
}

pub(crate) fn rgba([r, g, b]: [u8; 3]) -> PropertyValue {
    PropertyValue::ColorRgba([
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
        1.0,
    ])
}

pub(crate) fn rgb(value: &PropertyValue) -> Option<[u8; 3]> {
    let [r, g, b, _] = value.as_color_rgba()?;
    let byte = |c: f32| (f64::from(c).clamp(0.0, 1.0) * 255.0).round() as u8;
    Some([byte(r), byte(g), byte(b)])
}

fn plain_text(style: &TextStyle) -> String {
    if style.spans.is_empty() {
        style.text.clone()
    } else {
        style.spans.iter().map(|s| s.text.as_str()).collect()
    }
}

/// A text property's value in a style (the expression's value before it runs).
pub fn text_property(style: &TextStyle, p: &PropertyId) -> Option<PropertyValue> {
    let shadow = style.shadow.unwrap_or(TextShadow {
        offset_x: 0.0,
        offset_y: 0.0,
        blur: 0.0,
        color: [0, 0, 0, 255],
    });
    Some(match p {
        PropertyId::SourceText => PropertyValue::Text(plain_text(style)),
        PropertyId::TextColor => rgba(style.color),
        PropertyId::FontSize => PropertyValue::Scalar(style.font_size),
        PropertyId::LineHeight => PropertyValue::Scalar(style.line_height),
        PropertyId::TextPadding => PropertyValue::Scalar(style.padding),
        PropertyId::BackgroundRadius => PropertyValue::Scalar(style.background_radius),
        PropertyId::TextShadowOffsetX => PropertyValue::Scalar(shadow.offset_x),
        PropertyId::TextShadowOffsetY => PropertyValue::Scalar(shadow.offset_y),
        PropertyId::TextShadowBlur => PropertyValue::Scalar(shadow.blur),
        PropertyId::TextPathFirstMargin => {
            PropertyValue::Scalar(style.path.as_ref().map_or(0.0, |tp| tp.first_margin))
        }
        PropertyId::TextPathLastMargin => {
            PropertyValue::Scalar(style.path.as_ref().map_or(0.0, |tp| tp.last_margin))
        }
        PropertyId::TextAnimator { animator_id, prop } => {
            let anim = style.animators.iter().find(|a| &a.id == animator_id)?;
            let ap = &anim.properties;
            match prop.as_str() {
                "position" => PropertyValue::Vec2(ap.position.unwrap_or([0.0, 0.0])),
                "positionX" => PropertyValue::Scalar(ap.position.map_or(0.0, |p| p[0])),
                "positionY" => PropertyValue::Scalar(ap.position.map_or(0.0, |p| p[1])),
                "scale" => PropertyValue::Vec2(ap.scale.unwrap_or([100.0, 100.0])),
                "scaleX" => PropertyValue::Scalar(ap.scale.map_or(100.0, |s| s[0])),
                "scaleY" => PropertyValue::Scalar(ap.scale.map_or(100.0, |s| s[1])),
                "rotation" => PropertyValue::Scalar(ap.rotation.unwrap_or(0.0)),
                "skew" => PropertyValue::Scalar(ap.skew.unwrap_or(0.0)),
                "skewAxis" => PropertyValue::Scalar(ap.skew_axis.unwrap_or(0.0)),
                "tracking" => PropertyValue::Scalar(ap.tracking.unwrap_or(0.0)),
                "fillColor" => rgba(ap.fill_color.unwrap_or(style.color)),
                "strokeColor" => rgba(
                    ap.stroke_color
                        .unwrap_or_else(|| style.stroke.map_or([0, 0, 0], |s| s.1)),
                ),
                "opacity" => PropertyValue::Scalar(ap.opacity.unwrap_or(100.0)),
                "blur" => PropertyValue::Scalar(ap.blur.unwrap_or(0.0)),
                _ => return None,
            }
        }
        PropertyId::TextSelector {
            animator_id,
            selector_id,
            param,
        } => {
            let anim = style.animators.iter().find(|a| &a.id == animator_id)?;
            let sel = anim.selectors.iter().find(|s| s.id() == selector_id)?;
            match sel {
                crate::text_animator::TextSelector::Range(r) => {
                    PropertyValue::Scalar(match param.as_str() {
                        "start" => r.start,
                        "end" => r.end,
                        "offset" => r.offset,
                        "smoothness" => r.smoothness,
                        "easeHigh" => r.ease_high,
                        "easeLow" => r.ease_low,
                        "amount" => r.amount,
                        _ => return None,
                    })
                }
                crate::text_animator::TextSelector::Wiggly(w) => {
                    PropertyValue::Scalar(match param.as_str() {
                        "maxAmount" => w.max_amount,
                        "minAmount" => w.min_amount,
                        "wigglesPerSecond" => w.wiggles_per_second,
                        "correlation" => w.correlation,
                        "temporalPhase" => w.temporal_phase,
                        "spatialPhase" => w.spatial_phase,
                        _ => return None,
                    })
                }
            }
        }
        PropertyId::StrokeWidth => PropertyValue::Scalar(style.stroke.map_or(0.0, |s| s.0)),
        _ => return None,
    })
}

/// Writes an expression's result into a style, with the same limits keyframes keep.
pub fn set_text_property(style: &mut TextStyle, p: &PropertyId, value: &PropertyValue) {
    if let PropertyId::SourceText = p {
        if let Some(text) = value.as_text()
            && text != plain_text(style)
        {
            // One span in the first span's look: layout draws spans, so the text needs one.
            let look = style
                .spans
                .first()
                .cloned()
                .unwrap_or_else(|| crate::text::Span {
                    text: String::new(),
                    font: crate::text::Font {
                        family: style.font_family.clone(),
                        size: style.font_size,
                        weight: style.font_weight,
                        italic: false,
                    },
                    letter_spacing: style.letter_spacing,
                    color: style.color,
                    underline: style.underline,
                    own_size: false,
                });
            style.text = text.to_string();
            style.spans = vec![crate::text::Span {
                text: text.to_string(),
                ..look
            }];
        }
        return;
    }
    if let PropertyId::TextColor = p {
        if let Some(colour) = rgb(value) {
            style.color = colour;
            for span in &mut style.spans {
                span.color = colour;
            }
        }
        return;
    }
    if let PropertyId::TextAnimator { animator_id, prop } = p {
        let Some(anim) = style.animators.iter_mut().find(|a| &a.id == animator_id) else {
            return;
        };
        let ap = &mut anim.properties;
        match prop.as_str() {
            "position" => {
                if let Some(v) = value.as_vec2() {
                    ap.position = Some(v);
                }
            }
            "positionX" => {
                if let Some(v) = value.as_scalar() {
                    let cur = ap.position.unwrap_or([0.0, 0.0]);
                    ap.position = Some([v, cur[1]]);
                }
            }
            "positionY" => {
                if let Some(v) = value.as_scalar() {
                    let cur = ap.position.unwrap_or([0.0, 0.0]);
                    ap.position = Some([cur[0], v]);
                }
            }
            "scale" => {
                if let Some(v) = value.as_vec2() {
                    ap.scale = Some(v);
                }
            }
            "scaleX" => {
                if let Some(v) = value.as_scalar() {
                    let cur = ap.scale.unwrap_or([100.0, 100.0]);
                    ap.scale = Some([v, cur[1]]);
                }
            }
            "scaleY" => {
                if let Some(v) = value.as_scalar() {
                    let cur = ap.scale.unwrap_or([100.0, 100.0]);
                    ap.scale = Some([cur[0], v]);
                }
            }
            "rotation" => {
                if let Some(v) = value.as_scalar() {
                    ap.rotation = Some(v);
                }
            }
            "skew" => {
                if let Some(v) = value.as_scalar() {
                    ap.skew = Some(v.clamp(-85.0, 85.0));
                }
            }
            "skewAxis" => {
                if let Some(v) = value.as_scalar() {
                    ap.skew_axis = Some(v);
                }
            }
            "tracking" => {
                if let Some(v) = value.as_scalar() {
                    ap.tracking = Some(v);
                }
            }
            "fillColor" => {
                if let Some(c) = rgb(value) {
                    ap.fill_color = Some(c);
                }
            }
            "strokeColor" => {
                if let Some(c) = rgb(value) {
                    ap.stroke_color = Some(c);
                }
            }
            "opacity" => {
                if let Some(v) = value.as_scalar() {
                    ap.opacity = Some(v.clamp(0.0, 100.0));
                }
            }
            "blur" => {
                if let Some(v) = value.as_scalar() {
                    ap.blur = Some(v.max(0.0));
                }
            }
            _ => {}
        }
        return;
    }
    if let PropertyId::TextSelector {
        animator_id,
        selector_id,
        param,
    } = p
    {
        let Some(v) = value.as_scalar() else {
            return;
        };
        let Some(anim) = style.animators.iter_mut().find(|a| &a.id == animator_id) else {
            return;
        };
        let Some(sel) = anim.selectors.iter_mut().find(|s| s.id() == selector_id) else {
            return;
        };
        match sel {
            crate::text_animator::TextSelector::Range(r) => match param.as_str() {
                "start" => r.start = v,
                "end" => r.end = v,
                "offset" => r.offset = v,
                "smoothness" => r.smoothness = v.clamp(0.0, 100.0),
                "easeHigh" => r.ease_high = v.clamp(-100.0, 100.0),
                "easeLow" => r.ease_low = v.clamp(-100.0, 100.0),
                "amount" => r.amount = v.clamp(-100.0, 100.0),
                _ => {}
            },
            crate::text_animator::TextSelector::Wiggly(w) => match param.as_str() {
                "maxAmount" => w.max_amount = v.clamp(-100.0, 100.0),
                "minAmount" => w.min_amount = v.clamp(-100.0, 100.0),
                "wigglesPerSecond" => w.wiggles_per_second = v,
                "correlation" => w.correlation = v.clamp(0.0, 100.0),
                "temporalPhase" => w.temporal_phase = v,
                "spatialPhase" => w.spatial_phase = v,
                _ => {}
            },
        }
        return;
    }
    let Some(v) = value.as_scalar() else {
        return;
    };
    let mut shadow = style.shadow.unwrap_or(TextShadow {
        offset_x: 0.0,
        offset_y: 0.0,
        blur: 0.0,
        color: [0, 0, 0, 255],
    });
    match p {
        PropertyId::FontSize => {
            style.font_size = v.max(1.0);
            for span in &mut style.spans {
                if !span.own_size {
                    span.font.size = style.font_size;
                }
            }
        }
        PropertyId::LineHeight => style.line_height = v.max(0.1),
        PropertyId::TextPadding => style.padding = v.max(0.0),
        PropertyId::BackgroundRadius => style.background_radius = v.max(0.0),
        PropertyId::TextShadowOffsetX
        | PropertyId::TextShadowOffsetY
        | PropertyId::TextShadowBlur => {
            match p {
                PropertyId::TextShadowOffsetX => shadow.offset_x = v,
                PropertyId::TextShadowOffsetY => shadow.offset_y = v,
                _ => shadow.blur = v.max(0.0),
            }
            style.shadow = (shadow.offset_x != 0.0 || shadow.offset_y != 0.0 || shadow.blur != 0.0)
                .then_some(shadow);
        }
        PropertyId::TextPathFirstMargin => {
            if let Some(tp) = &mut style.path {
                tp.first_margin = v;
            }
        }
        PropertyId::TextPathLastMargin => {
            if let Some(tp) = &mut style.path {
                tp.last_margin = v;
            }
        }
        PropertyId::StrokeWidth => {
            let colour = style.stroke.map_or([0x11, 0x18, 0x27], |s| s.1);
            style.stroke = (v > 0.0).then_some((v, colour));
        }
        _ => {}
    }
}

/// A shape property's value in a style.
pub fn shape_property(style: &ShapeStyle, p: &PropertyId) -> Option<PropertyValue> {
    Some(match p {
        PropertyId::FillColor => rgba(style.fill_color.unwrap_or([255, 255, 255])),
        PropertyId::StrokeColor => rgba(style.stroke_color.unwrap_or([0, 0, 0])),
        PropertyId::StrokeWidth => PropertyValue::Scalar(style.stroke_width),
        PropertyId::TrimPathStart => PropertyValue::Scalar(style.trim_start),
        PropertyId::TrimPathEnd => PropertyValue::Scalar(style.trim_end),
        PropertyId::TrimPathOffset => PropertyValue::Scalar(style.trim_offset),
        PropertyId::TaperStartWidth => PropertyValue::Scalar(style.taper_start_width),
        PropertyId::TaperEndWidth => PropertyValue::Scalar(style.taper_end_width),
        PropertyId::TaperStartLength => PropertyValue::Scalar(style.taper_start_length),
        PropertyId::TaperEndLength => PropertyValue::Scalar(style.taper_end_length),
        _ => return None,
    })
}

pub fn set_shape_property(style: &mut ShapeStyle, p: &PropertyId, value: &PropertyValue) {
    match p {
        PropertyId::FillColor => {
            if let Some(colour) = rgb(value) {
                style.fill_color = Some(colour);
            }
        }
        PropertyId::StrokeColor => {
            if let Some(colour) = rgb(value) {
                style.stroke_color = Some(colour);
            }
        }
        _ => {
            let Some(v) = value.as_scalar() else {
                return;
            };
            match p {
                PropertyId::StrokeWidth => style.stroke_width = v.max(0.0),
                PropertyId::TrimPathStart => style.trim_start = v,
                PropertyId::TrimPathEnd => style.trim_end = v,
                PropertyId::TrimPathOffset => style.trim_offset = v,
                PropertyId::TaperStartWidth => style.taper_start_width = v,
                PropertyId::TaperEndWidth => style.taper_end_width = v,
                PropertyId::TaperStartLength => style.taper_start_length = v,
                PropertyId::TaperEndLength => style.taper_end_length = v,
                _ => {}
            }
        }
    }
}

/// A property of a layer's static settings (an effect parameter), before keyframes.
pub fn static_property(layer: &Layer, p: &PropertyId) -> Option<PropertyValue> {
    match p {
        PropertyId::Effect {
            effect_id,
            param_key,
            ..
        } => layer
            .effects
            .iter()
            .find(|e| &e.id == effect_id)
            .and_then(|e| {
                e.params
                    .get(param_key)
                    .and_then(|val| graph::effect_param_value_for(&e.kind, param_key, val))
                    .or_else(|| {
                        crate::effects::color_param_default(&e.kind, param_key)
                            .map(PropertyValue::ColorRgba)
                    })
            }),
        _ => None,
    }
}
