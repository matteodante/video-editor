use super::super::{
    ProjectError, refuse,
    types::{MaskShapeKind, MaskVertex, TriangleDirection},
};
use super::helpers::{
    css_colour_alpha, flag, hex_colour, hex_rgb, hex_rgba, metadata_to_value, number, object,
    parse_mask_vertices, parse_vertex_list, path_vertices_to_value, required_number, string,
    to_metadata, warn_unknown_keys,
};
use crate::shape::{ShapeLinearGradient, ShapeStyle};
use crate::subtitle::{SubtitleCue, SubtitleSegment};
use crate::text::{Font, HAlign, Span, TextShadow, TextStyle, VAlign};
use crate::text_animator::{
    AnimatorProperties, RangeSelector, RangeShape, RangeUnits, SelectorBasis, SelectorMode,
    TextAnimator, TextPath, TextSelector, WigglySelector,
};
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
    "textAnimators",
    "textPath",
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
    let animators = parse_text_animators(map, what, warnings)?;
    let path = parse_text_path(map, what, warnings)?;
    let text_role = text("textRole")?.map(str::to_owned);
    let caption_source = match map.get("captionSource").filter(|v| !v.is_null()) {
        None => None,
        Some(v) => {
            let cs = object(v, &format!("{what}'s `captionSource`"))?;
            let kind = opt_string(cs, "type", &format!("{what}'s `captionSource`"))?
                .filter(|s| !s.is_empty())
                .ok_or_else(|| refuse(format!("{what}'s `captionSource.type` must be text")))?
                .to_owned();
            let clip_id = opt_string(cs, "clipId", &format!("{what}'s `captionSource`"))?
                .filter(|s| !s.is_empty())
                .ok_or_else(|| refuse(format!("{what}'s `captionSource.clipId` must be text")))?
                .to_owned();
            let media_id = opt_string(cs, "mediaId", &format!("{what}'s `captionSource`"))?
                .filter(|s| !s.is_empty())
                .ok_or_else(|| refuse(format!("{what}'s `captionSource.mediaId` must be text")))?
                .to_owned();
            Some(crate::text::CaptionSource {
                kind,
                clip_id,
                media_id,
            })
        }
    };
    let preset_id = text("textStylePresetId")?.map(str::to_owned);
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
        preset: preset_id.is_some(),
        preset_id,
        motion,
        animators,
        path,
        text_role,
        caption_source,
    })
}

fn parse_pair_f64(
    map: &Map<String, Value>,
    key: &str,
    what: &str,
) -> Result<Option<[f64; 2]>, ProjectError> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(arr)) => match arr.as_slice() {
            [a, b] => match (a.as_f64(), b.as_f64()) {
                (Some(x), Some(y)) if x.is_finite() && y.is_finite() => Ok(Some([x, y])),
                _ => Err(refuse(format!(
                    "{what}: `{key}` must be two finite numbers"
                ))),
            },
            _ => Err(refuse(format!(
                "{what}: `{key}` must be two finite numbers"
            ))),
        },
        Some(_) => Err(refuse(format!(
            "{what}: `{key}` must be two finite numbers"
        ))),
    }
}

fn opt_string<'a>(
    map: &'a Map<String, Value>,
    key: &str,
    what: &str,
) -> Result<Option<&'a str>, ProjectError> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(refuse(format!("{what}: `{key}` is not text"))),
    }
}

fn parse_hex_opt(
    map: &Map<String, Value>,
    key: &str,
    what: &str,
) -> Result<Option<[u8; 3]>, ProjectError> {
    match opt_string(map, key, what)? {
        None => Ok(None),
        Some(s) => hex_colour(s)
            .map(Some)
            .ok_or_else(|| refuse(format!("{what}: `{key}` is not a hex colour"))),
    }
}

fn parse_text_selector(
    v: &Value,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<TextSelector, ProjectError> {
    let m = object(v, what)?;
    let kind = opt_string(m, "type", what)?.unwrap_or("range");
    let id = opt_string(m, "id", what)?
        .filter(|s| !s.is_empty() && !s.contains(':'))
        .ok_or_else(|| {
            refuse(format!(
                "{what}: selector `id` must be non-empty without `:`"
            ))
        })?
        .to_owned();
    let mode = match opt_string(m, "mode", what)? {
        None => SelectorMode::Add,
        Some(s) => SelectorMode::parse(s)
            .ok_or_else(|| refuse(format!("{what}: unknown selector mode `{s}`")))?,
    };
    let based_on = match opt_string(m, "basedOn", what)? {
        None => SelectorBasis::Characters,
        Some(s) => SelectorBasis::parse(s)
            .ok_or_else(|| refuse(format!("{what}: unknown selector basedOn `{s}`")))?,
    };
    match kind {
        "range" => {
            warn_unknown_keys(
                m,
                &[
                    "type",
                    "id",
                    "mode",
                    "basedOn",
                    "units",
                    "start",
                    "end",
                    "offset",
                    "shape",
                    "smoothness",
                    "easeHigh",
                    "easeLow",
                    "randomizeOrder",
                    "randomSeed",
                    "amount",
                ],
                what,
                warnings,
            );
            let units = match opt_string(m, "units", what)? {
                None => RangeUnits::Percent,
                Some(s) => RangeUnits::parse(s)
                    .ok_or_else(|| refuse(format!("{what}: unknown range units `{s}`")))?,
            };
            let shape = match opt_string(m, "shape", what)? {
                None => RangeShape::Square,
                Some(s) => RangeShape::parse(s)
                    .ok_or_else(|| refuse(format!("{what}: unknown range shape `{s}`")))?,
            };
            let def = RangeSelector::default();
            let seed = number(m, "randomSeed", what)?
                .map(|n| n.max(0.0).round() as u32)
                .unwrap_or(def.random_seed);
            Ok(TextSelector::Range(RangeSelector {
                id,
                mode,
                based_on,
                units,
                start: number(m, "start", what)?.unwrap_or(def.start),
                end: number(m, "end", what)?.unwrap_or(def.end),
                offset: number(m, "offset", what)?.unwrap_or(def.offset),
                shape,
                smoothness: number(m, "smoothness", what)?
                    .unwrap_or(def.smoothness)
                    .clamp(0.0, 100.0),
                ease_high: number(m, "easeHigh", what)?
                    .unwrap_or(def.ease_high)
                    .clamp(-100.0, 100.0),
                ease_low: number(m, "easeLow", what)?
                    .unwrap_or(def.ease_low)
                    .clamp(-100.0, 100.0),
                randomize_order: flag(m, "randomizeOrder", what)?.unwrap_or(def.randomize_order),
                random_seed: seed,
                amount: number(m, "amount", what)?
                    .unwrap_or(def.amount)
                    .clamp(-100.0, 100.0),
            }))
        }
        "wiggly" => {
            warn_unknown_keys(
                m,
                &[
                    "type",
                    "id",
                    "mode",
                    "basedOn",
                    "maxAmount",
                    "minAmount",
                    "wigglesPerSecond",
                    "correlation",
                    "temporalPhase",
                    "spatialPhase",
                    "lockDimensions",
                    "randomSeed",
                ],
                what,
                warnings,
            );
            let def = WigglySelector::default();
            let seed = number(m, "randomSeed", what)?
                .map(|n| n.max(0.0).round() as u32)
                .unwrap_or(def.random_seed);
            Ok(TextSelector::Wiggly(WigglySelector {
                id,
                mode,
                based_on,
                max_amount: number(m, "maxAmount", what)?
                    .unwrap_or(def.max_amount)
                    .clamp(-100.0, 100.0),
                min_amount: number(m, "minAmount", what)?
                    .unwrap_or(def.min_amount)
                    .clamp(-100.0, 100.0),
                wiggles_per_second: number(m, "wigglesPerSecond", what)?
                    .unwrap_or(def.wiggles_per_second),
                correlation: number(m, "correlation", what)?
                    .unwrap_or(def.correlation)
                    .clamp(0.0, 100.0),
                temporal_phase: number(m, "temporalPhase", what)?.unwrap_or(def.temporal_phase),
                spatial_phase: number(m, "spatialPhase", what)?.unwrap_or(def.spatial_phase),
                lock_dimensions: flag(m, "lockDimensions", what)?.unwrap_or(def.lock_dimensions),
                random_seed: seed,
            }))
        }
        other => Err(refuse(format!("{what}: unknown selector type `{other}`"))),
    }
}

fn parse_text_animators(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Vec<TextAnimator>, ProjectError> {
    let list = match map.get("textAnimators") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(list)) => list,
        Some(_) => return Err(refuse(format!("{what}: `textAnimators` is not a list"))),
    };
    let mut out = Vec::with_capacity(list.len());
    for (idx, item) in list.iter().enumerate() {
        let aw = format!("{what}.textAnimators[{idx}]");
        let m = object(item, &aw)?;
        warn_unknown_keys(
            m,
            &["id", "name", "enabled", "properties", "selectors"],
            &aw,
            warnings,
        );
        let id = opt_string(m, "id", &aw)?
            .filter(|s| !s.is_empty() && !s.contains(':'))
            .ok_or_else(|| refuse(format!("{aw}: `id` must be non-empty without `:`")))?
            .to_owned();
        let name = opt_string(m, "name", &aw)?.unwrap_or("Animator").to_owned();
        let enabled = flag(m, "enabled", &aw)?.unwrap_or(true);
        let properties = match m.get("properties") {
            None | Some(Value::Null) => AnimatorProperties::default(),
            Some(pv) => {
                let pm = object(pv, &format!("{aw}.properties"))?;
                warn_unknown_keys(
                    pm,
                    &[
                        "position",
                        "scale",
                        "rotation",
                        "skew",
                        "skewAxis",
                        "tracking",
                        "fillColor",
                        "strokeColor",
                        "opacity",
                        "blur",
                    ],
                    &format!("{aw}.properties"),
                    warnings,
                );
                AnimatorProperties {
                    position: parse_pair_f64(pm, "position", &aw)?,
                    scale: parse_pair_f64(pm, "scale", &aw)?,
                    rotation: number(pm, "rotation", &aw)?,
                    skew: number(pm, "skew", &aw)?.map(|v| v.clamp(-85.0, 85.0)),
                    skew_axis: number(pm, "skewAxis", &aw)?,
                    tracking: number(pm, "tracking", &aw)?,
                    fill_color: parse_hex_opt(pm, "fillColor", &aw)?,
                    stroke_color: parse_hex_opt(pm, "strokeColor", &aw)?,
                    opacity: number(pm, "opacity", &aw)?.map(|v| v.clamp(0.0, 100.0)),
                    blur: number(pm, "blur", &aw)?.map(|v| v.max(0.0)),
                }
            }
        };
        let selectors = match m.get("selectors") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(arr)) => arr
                .iter()
                .enumerate()
                .map(|(si, sv)| parse_text_selector(sv, &format!("{aw}.selectors[{si}]"), warnings))
                .collect::<Result<Vec<_>, _>>()?,
            Some(_) => return Err(refuse(format!("{aw}: `selectors` is not a list"))),
        };
        out.push(TextAnimator {
            id,
            name,
            enabled,
            properties,
            selectors,
        });
    }
    Ok(out)
}

fn parse_text_path(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<TextPath>, ProjectError> {
    let val = match map.get("textPath") {
        None | Some(Value::Null) => return Ok(None),
        Some(v) => v,
    };
    let pw = format!("{what}.textPath");
    let m = object(val, &pw)?;
    warn_unknown_keys(
        m,
        &[
            "vertices",
            "closed",
            "reversed",
            "perpendicular",
            "forceAlignment",
            "firstMargin",
            "lastMargin",
        ],
        &pw,
        warnings,
    );
    let vertices = match m.get("vertices") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(list)) => parse_vertex_list(list, &pw, warnings)?,
        Some(_) => return Err(refuse(format!("{pw}: `vertices` is not a list"))),
    };
    Ok(Some(TextPath {
        vertices,
        closed: flag(m, "closed", &pw)?.unwrap_or(false),
        reversed: flag(m, "reversed", &pw)?.unwrap_or(false),
        perpendicular: flag(m, "perpendicular", &pw)?.unwrap_or(true),
        force_alignment: flag(m, "forceAlignment", &pw)?.unwrap_or(false),
        first_margin: number(m, "firstMargin", &pw)?.unwrap_or(0.0),
        last_margin: number(m, "lastMargin", &pw)?.unwrap_or(0.0),
    }))
}

fn text_selector_to_value(sel: &TextSelector) -> Value {
    match sel {
        TextSelector::Range(r) => json!({
            "type": "range",
            "id": r.id,
            "mode": r.mode.as_str(),
            "basedOn": r.based_on.as_str(),
            "units": r.units.as_str(),
            "start": r.start,
            "end": r.end,
            "offset": r.offset,
            "shape": r.shape.as_str(),
            "smoothness": r.smoothness,
            "easeHigh": r.ease_high,
            "easeLow": r.ease_low,
            "randomizeOrder": r.randomize_order,
            "randomSeed": r.random_seed,
            "amount": r.amount,
        }),
        TextSelector::Wiggly(w) => json!({
            "type": "wiggly",
            "id": w.id,
            "mode": w.mode.as_str(),
            "basedOn": w.based_on.as_str(),
            "maxAmount": w.max_amount,
            "minAmount": w.min_amount,
            "wigglesPerSecond": w.wiggles_per_second,
            "correlation": w.correlation,
            "temporalPhase": w.temporal_phase,
            "spatialPhase": w.spatial_phase,
            "lockDimensions": w.lock_dimensions,
            "randomSeed": w.random_seed,
        }),
    }
}

fn text_animator_to_value(anim: &TextAnimator) -> Value {
    let mut props = Map::new();
    let p = &anim.properties;
    if let Some([x, y]) = p.position {
        props.insert("position".into(), json!([x, y]));
    }
    if let Some([x, y]) = p.scale {
        props.insert("scale".into(), json!([x, y]));
    }
    if let Some(v) = p.rotation {
        props.insert("rotation".into(), json!(v));
    }
    if let Some(v) = p.skew {
        props.insert("skew".into(), json!(v));
    }
    if let Some(v) = p.skew_axis {
        props.insert("skewAxis".into(), json!(v));
    }
    if let Some(v) = p.tracking {
        props.insert("tracking".into(), json!(v));
    }
    if let Some(c) = p.fill_color {
        props.insert("fillColor".into(), Value::String(hex_rgb(c)));
    }
    if let Some(c) = p.stroke_color {
        props.insert("strokeColor".into(), Value::String(hex_rgb(c)));
    }
    if let Some(v) = p.opacity {
        props.insert("opacity".into(), json!(v));
    }
    if let Some(v) = p.blur {
        props.insert("blur".into(), json!(v));
    }
    json!({
        "id": anim.id,
        "name": anim.name,
        "enabled": anim.enabled,
        "properties": Value::Object(props),
        "selectors": Value::Array(anim.selectors.iter().map(text_selector_to_value).collect()),
    })
}

fn text_path_to_value(path: &TextPath) -> Value {
    json!({
        "vertices": path_vertices_to_value(&path.vertices),
        "closed": path.closed,
        "reversed": path.reversed,
        "perpendicular": path.perpendicular,
        "forceAlignment": path.force_alignment,
        "firstMargin": path.first_margin,
        "lastMargin": path.last_margin,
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
            let id = obj.get("id").and_then(Value::as_str).map(str::to_owned);
            let start = required_number(obj, "startSeconds", what)?;
            let end = required_number(obj, "endSeconds", what)?;
            let text = obj
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            cues.push(SubtitleCue {
                id,
                start_seconds: start,
                end_seconds: end,
                text,
            });
        }
    }
    let source = map.get("source").filter(|v| !v.is_null()).map(to_metadata);
    let source_label = map
        .get("sourceLabel")
        .and_then(Value::as_str)
        .map(str::to_owned);
    Ok(SubtitleSegment {
        cues,
        source,
        source_label,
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
    if !ts.animators.is_empty() {
        m.insert(
            "textAnimators".into(),
            Value::Array(ts.animators.iter().map(text_animator_to_value).collect()),
        );
    }
    if let Some(path) = &ts.path {
        m.insert("textPath".into(), text_path_to_value(path));
    }
    if let Some(pid) = &ts.preset_id {
        m.insert("textStylePresetId".into(), Value::String(pid.clone()));
    } else if ts.preset {
        m.insert("textStylePresetId".into(), Value::String("preset".into()));
    }
    if let Some(role) = &ts.text_role {
        m.insert("textRole".into(), Value::String(role.clone()));
    }
    if let Some(cs) = &ts.caption_source {
        let mut obj = Map::new();
        obj.insert("type".into(), Value::String(cs.kind.clone()));
        obj.insert("clipId".into(), Value::String(cs.clip_id.clone()));
        obj.insert("mediaId".into(), Value::String(cs.media_id.clone()));
        m.insert("captionSource".into(), Value::Object(obj));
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
    if let Some(source) = &sub.source {
        m.insert("source".into(), metadata_to_value(source));
    }
    if let Some(label) = &sub.source_label {
        m.insert("sourceLabel".into(), Value::String(label.clone()));
    }
    m.insert(
        "cues".into(),
        Value::Array(
            sub.cues
                .iter()
                .map(|c| {
                    let mut cue = Map::new();
                    if let Some(id) = &c.id {
                        cue.insert("id".into(), Value::String(id.clone()));
                    }
                    cue.insert("startSeconds".into(), json!(c.start_seconds));
                    cue.insert("endSeconds".into(), json!(c.end_seconds));
                    cue.insert("text".into(), Value::String(c.text.clone()));
                    Value::Object(cue)
                })
                .collect(),
        ),
    );
}
