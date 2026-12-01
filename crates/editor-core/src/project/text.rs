use super::{
    ProjectError,
    parse::{hex_colour, hex_colour_alpha, number, object, required_number, warn_unknown_keys},
    refuse,
};
use crate::subtitle::{SubtitleCue, SubtitleSegment};
use crate::text::{Font, HAlign, Span, TextShadow, TextStyle, VAlign};
use crate::text_motion::parse_text_motion_with_warnings;
use serde_json::{Map, Value};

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

/// A text item's style with its spans resolved over it.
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
                .and_then(hex_colour_alpha)
                .ok_or_else(|| {
                    refuse(format!(
                        "{what}: the shadow's colour is not #rrggbb or #rrggbbaa, which v2 does not read yet"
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
    let underline = flag_bool(map, "underline", what)?;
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
    let background = colour("backgroundColor", [0, 0, 0])?;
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
    })
}

fn flag_bool(map: &Map<String, Value>, key: &str, what: &str) -> Result<bool, ProjectError> {
    Ok(super::parse::flag(map, key, what)? == Some(true))
}

/// Parse a timed `SubtitleSegmentItem` (`type: 'subtitle'`, M6).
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
