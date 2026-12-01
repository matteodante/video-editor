use super::{
    ProjectError,
    parse::{flag, hex_colour, number, parse_mask_vertices, string},
    refuse,
    types::{MaskShapeKind, MaskVertex, TriangleDirection},
};
use crate::shape::{ShapeLinearGradient, ShapeStyle};
use serde_json::{Map, Value};

pub(super) const SHAPE_ITEM_KEYS: &[&str] = &[
    "shapeType",
    "isMask",
    "maskType",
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
    "taperStartEase",
    "taperEndEase",
];

/// Parse a drawn vector shape (`type: 'shape'`, `isMask: false`, M6).
pub(super) fn shape_style(
    map: &Map<String, Value>,
    what: &str,
    live_path_vertices: Option<Vec<MaskVertex>>,
    warnings: &mut Vec<String>,
) -> Result<ShapeStyle, ProjectError> {
    use editor_types::text::{StrokeCap, StrokeJoin};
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
