use super::super::{
    ProjectError, refuse,
    types::{MaskShapeKind, MaskVertex, TriangleDirection},
};
use super::helpers::{
    css_colour_alpha, flag, hex_colour, hex_rgb, hex_rgba, number, object, parse_mask_vertices,
    path_vertices_to_value, required_number, string, warn_unknown_keys,
};
use crate::shape::{ShapeLinearGradient, ShapeStyle};
use crate::subtitle::{SubtitleCue, SubtitleSegment};
use crate::text::{Font, HAlign, Span, TextShadow, TextStyle, VAlign};
use crate::text_motion::{
    TextMotionEasing, TextMotionEffect, TextMotionOrder, TextMotionPresetId, TextMotionSpec,
    TextMotionUnit,
};
use editor_types::text::{StrokeCap, StrokeJoin};
use serde_json::{Map, Value, json};

pub(super) const SHAPE_ITEM_KEYS: &[&str] = &[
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

pub(super) const TEXT_ITEM_KEYS: &[&str] = &[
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

pub(super) const SUBTITLE_ITEM_KEYS: &[&str] = &[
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

pub fn parse_text_motion_json(json: &str, what: &str) -> Result<Option<TextMotionSpec>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("not JSON: {e}"))?;
    let map = v
        .as_object()
        .ok_or_else(|| format!("{what} is not an object"))?;
    parse_text_motion_with_warnings(map, what, &mut Vec::new())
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

pub(super) fn shape_style(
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

pub(super) fn text_style(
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

pub(super) fn subtitle_segment(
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

pub(super) fn shape_kind_fields(m: &mut Map<String, Value>, shape: &MaskShapeKind) {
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

pub(super) fn write_text_content(m: &mut Map<String, Value>, ts: &TextStyle) {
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
                        span_obj.insert("fontFamily".into(), Value::String(sp.font.family.clone()));
                        span_obj.insert(
                            "fontWeight".into(),
                            Value::String(font_weight_name(sp.font.weight).into()),
                        );
                        span_obj.insert(
                            "fontStyle".into(),
                            Value::String(if sp.font.italic { "italic" } else { "normal" }.into()),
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

pub(super) fn write_shape_content(m: &mut Map<String, Value>, sh: &ShapeStyle) {
    m.insert("type".into(), Value::String("shape".into()));
    shape_kind_fields(m, &sh.shape);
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

pub(super) fn write_subtitle_content(m: &mut Map<String, Value>, sub: &SubtitleSegment) {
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
