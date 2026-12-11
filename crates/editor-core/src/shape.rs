use crate::keyframes::{ItemKeyframes, interpolate, interpolate_path};
use crate::outline::{self, ShapeBox, ShapeTransform};
use crate::project::{MaskShapeKind, MaskVertex, MetadataValue};
use crate::shape_ops::{
    MergePathsMode, MergePathsModifier, OffsetLineJoin, OffsetPathsModifier, PathPointKind,
    RepeaterComposite, RepeaterModifier, RoundCornersModifier, ShapeModifier, WigglePathsModifier,
    ZigZagModifier, evaluate_shape_modifiers,
};
use crate::transforms::ResolvedTransform;
use editor_types::property::PropertyId;
use editor_types::text::{PathVerb, StrokeCap, StrokeJoin, TextDraw, TextPaint, TextShape};

/// Parse procedural shape modifiers from `Layer::metadata` (`shapeModifiers` or `shape_modifiers`).
pub fn shape_modifiers_from_metadata(metadata: Option<&MetadataValue>) -> Vec<ShapeModifier> {
    let Some(MetadataValue::Object(root)) = metadata else {
        return Vec::new();
    };
    let Some(MetadataValue::Array(items)) = root
        .get("shapeModifiers")
        .or_else(|| root.get("shape_modifiers"))
    else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len());
    for entry in items {
        let MetadataValue::Object(map) = entry else {
            continue;
        };
        let get_f64 = |k1: &str, k2: &str, default: f64| -> f64 {
            map.get(k1)
                .or_else(|| map.get(k2))
                .and_then(MetadataValue::as_f64)
                .filter(|v| v.is_finite())
                .unwrap_or(default)
        };
        let get_bool = |k: &str, default: bool| -> bool {
            match map.get(k) {
                Some(MetadataValue::Bool(b)) => *b,
                _ => default,
            }
        };
        let get_vec2 = |k: &str, default: [f64; 2]| -> [f64; 2] {
            match map.get(k) {
                Some(MetadataValue::Array(a)) if a.len() >= 2 => [
                    a[0].as_f64()
                        .filter(|v| v.is_finite())
                        .unwrap_or(default[0]),
                    a[1].as_f64()
                        .filter(|v| v.is_finite())
                        .unwrap_or(default[1]),
                ],
                _ => default,
            }
        };
        let get_str = |k1: &str, k2: &str| -> Option<&str> {
            map.get(k1)
                .or_else(|| map.get(k2))
                .and_then(MetadataValue::as_str)
        };
        let kind = map
            .get("kind")
            .and_then(MetadataValue::as_str)
            .unwrap_or("");
        let enabled = get_bool("enabled", true);
        let modifier = match kind {
            "repeater" => {
                let def = RepeaterModifier::default();
                let composite = match get_str("composite", "composite") {
                    Some("below") => RepeaterComposite::Below,
                    _ => RepeaterComposite::Above,
                };
                ShapeModifier::Repeater(RepeaterModifier {
                    enabled,
                    copies: get_f64("copies", "copies", def.copies),
                    offset: get_f64("offset", "offset", def.offset),
                    anchor: get_vec2("anchor", def.anchor),
                    position: get_vec2("position", def.position),
                    scale: get_vec2("scale", def.scale),
                    rotation: get_f64("rotation", "rotation", def.rotation),
                    start_opacity: get_f64("startOpacity", "start_opacity", def.start_opacity),
                    end_opacity: get_f64("endOpacity", "end_opacity", def.end_opacity),
                    composite,
                })
            }
            "wigglePaths" | "wiggle_paths" => {
                let def = WigglePathsModifier::default();
                let points = match get_str("points", "points") {
                    Some("smooth") => PathPointKind::Smooth,
                    _ => PathPointKind::Corner,
                };
                ShapeModifier::WigglePaths(WigglePathsModifier {
                    enabled,
                    size: get_f64("size", "size", def.size),
                    detail: get_f64("detail", "detail", def.detail),
                    points,
                    wiggles_per_second: get_f64(
                        "wigglesPerSecond",
                        "wiggles_per_second",
                        def.wiggles_per_second,
                    ),
                    correlation: get_f64("correlation", "correlation", def.correlation),
                    temporal_phase: get_f64("temporalPhase", "temporal_phase", def.temporal_phase),
                    spatial_phase: get_f64("spatialPhase", "spatial_phase", def.spatial_phase),
                    seed: get_f64("seed", "seed", def.seed as f64).max(0.0) as u64,
                })
            }
            "zigZag" | "zig_zag" => {
                let def = ZigZagModifier::default();
                let points = match get_str("points", "points") {
                    Some("smooth") => PathPointKind::Smooth,
                    _ => PathPointKind::Corner,
                };
                ShapeModifier::ZigZag(ZigZagModifier {
                    enabled,
                    size: get_f64("size", "size", def.size),
                    ridges_per_segment: get_f64(
                        "ridgesPerSegment",
                        "ridges_per_segment",
                        def.ridges_per_segment,
                    ),
                    points,
                })
            }
            "roundCorners" | "round_corners" => {
                let def = RoundCornersModifier::default();
                ShapeModifier::RoundCorners(RoundCornersModifier {
                    enabled,
                    radius: get_f64("radius", "radius", def.radius),
                })
            }
            "offsetPaths" | "offset_paths" => {
                let def = OffsetPathsModifier::default();
                let line_join = match get_str("lineJoin", "line_join") {
                    Some("round") => OffsetLineJoin::Round,
                    Some("bevel") => OffsetLineJoin::Bevel,
                    _ => OffsetLineJoin::Miter,
                };
                ShapeModifier::OffsetPaths(OffsetPathsModifier {
                    enabled,
                    amount: get_f64("amount", "amount", def.amount),
                    line_join,
                    miter_limit: get_f64("miterLimit", "miter_limit", def.miter_limit),
                })
            }
            "mergePaths" | "merge_paths" => {
                let mode = match get_str("mode", "mode") {
                    Some("merge") => MergePathsMode::Merge,
                    Some("subtract") => MergePathsMode::Subtract,
                    Some("intersect") => MergePathsMode::Intersect,
                    Some("exclude") => MergePathsMode::Exclude,
                    _ => MergePathsMode::Add,
                };
                ShapeModifier::MergePaths(MergePathsModifier { enabled, mode })
            }
            _ => continue,
        };
        out.push(modifier);
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeLinearGradient {
    pub start_color: [u8; 3],
    pub end_color: [u8; 3],
    pub angle_degrees: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShapeStyle {
    pub shape: MaskShapeKind,
    pub corner_radius: f64,
    pub aspect_locked: bool,
    pub path_closed: bool,
    pub fill_enabled: bool,
    pub fill_color: Option<[u8; 3]>,
    pub fill_gradient: Option<ShapeLinearGradient>,
    pub stroke_enabled: bool,
    pub stroke_color: Option<[u8; 3]>,
    pub stroke_width: f64,
    pub stroke_cap: StrokeCap,
    pub stroke_join: StrokeJoin,
    pub stroke_miter_limit: f64,
    pub trim_start: f64,
    pub trim_end: f64,
    pub trim_offset: f64,
    pub taper_start_width: f64,
    pub taper_end_width: f64,
    pub taper_start_length: f64,
    pub taper_end_length: f64,
    pub live_path_vertices: Option<Vec<MaskVertex>>,
}

pub fn animated_shape(
    style: &ShapeStyle,
    keyframes: Option<&ItemKeyframes>,
    relative_frame: f64,
) -> ShapeStyle {
    let mut out = style.clone();
    if let Some(k) = keyframes {
        let eval = |p: PropertyId, base: f64| {
            let lane = k.lane(&p);
            if lane.is_empty() {
                base
            } else {
                interpolate(lane, relative_frame, base)
            }
        };
        out.trim_start = eval(PropertyId::TrimPathStart, out.trim_start);
        out.trim_end = eval(PropertyId::TrimPathEnd, out.trim_end);
        out.trim_offset = eval(PropertyId::TrimPathOffset, out.trim_offset);
        out.taper_start_width = eval(PropertyId::TaperStartWidth, out.taper_start_width);
        out.taper_end_width = eval(PropertyId::TaperEndWidth, out.taper_end_width);
        out.taper_start_length = eval(PropertyId::TaperStartLength, out.taper_start_length);
        out.taper_end_length = eval(PropertyId::TaperEndLength, out.taper_end_length);
    }
    if let Some(live) = &style.live_path_vertices {
        out.shape = MaskShapeKind::Path(live.clone());
    } else if let (MaskShapeKind::Path(base), Some(k)) = (&style.shape, keyframes) {
        let path_lane = k.lane(&PropertyId::MaskPath);
        if !path_lane.is_empty() {
            out.shape = MaskShapeKind::Path(interpolate_path(path_lane, relative_frame, base));
        } else if k.has_path_vertex_lanes() {
            let mut verts = base.clone();
            for (idx, v) in verts.iter_mut().enumerate() {
                let eval_v = |id: PropertyId, cur: f64| {
                    let lane = k.lane(&id);
                    if lane.is_empty() {
                        cur
                    } else {
                        interpolate(lane, relative_frame, cur)
                    }
                };
                v.position[0] = eval_v(PropertyId::MaskVertexPositionX(idx), v.position[0]);
                v.position[1] = eval_v(PropertyId::MaskVertexPositionY(idx), v.position[1]);
                v.in_handle[0] = eval_v(PropertyId::MaskVertexInX(idx), v.in_handle[0]);
                v.in_handle[1] = eval_v(PropertyId::MaskVertexInY(idx), v.in_handle[1]);
                v.out_handle[0] = eval_v(PropertyId::MaskVertexOutX(idx), v.out_handle[0]);
                v.out_handle[1] = eval_v(PropertyId::MaskVertexOutY(idx), v.out_handle[1]);
            }
            out.shape = MaskShapeKind::Path(verts);
        }
    }
    out
}

fn colour([r, g, b]: [u8; 3], opacity: f64) -> [f32; 4] {
    [
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
        opacity as f32,
    ]
}

fn has_active_taper(style: &ShapeStyle) -> bool {
    (style.taper_start_length > 0.0 && style.taper_start_width != 100.0)
        || (style.taper_end_length > 0.0 && style.taper_end_width != 100.0)
}

fn taper_width_scale(progress: f64, style: &ShapeStyle) -> f64 {
    let pos = (progress * 100.0).clamp(0.0, 100.0);
    let start_len = style.taper_start_length.clamp(0.0, 100.0);
    let end_len = style.taper_end_length.clamp(0.0, 100.0);
    let start_w = style.taper_start_width.max(0.0) / 100.0;
    let end_w = style.taper_end_width.max(0.0) / 100.0;
    let start_scale = if start_len > 0.0 && pos < start_len {
        start_w + (1.0 - start_w) * (pos / start_len)
    } else {
        1.0
    };
    let dist_end = 100.0 - pos;
    let end_scale = if end_len > 0.0 && dist_end < end_len {
        end_w + (1.0 - end_w) * (dist_end / end_len)
    } else {
        1.0
    };
    start_scale * end_scale
}

#[derive(Clone, Copy)]
struct FlatPoint {
    x: f64,
    y: f64,
    progress: f64,
}

fn flatten_bezier_path(
    vertices: &[MaskVertex],
    width: f64,
    height: f64,
    closed: bool,
) -> (Vec<FlatPoint>, f64) {
    if vertices.len() < 2 {
        return (Vec::new(), 0.0);
    }
    let pt = |v: &MaskVertex| (v.position[0] * width, v.position[1] * height);
    let handle = |v: &MaskVertex, h: [f64; 2]| {
        (
            (v.position[0] + h[0]) * width,
            (v.position[1] + h[1]) * height,
        )
    };
    let mut raw: Vec<(f64, f64)> = vec![pt(&vertices[0])];
    let segs = if closed {
        vertices.len()
    } else {
        vertices.len() - 1
    };
    for i in 0..segs {
        let cur = &vertices[i];
        let next = &vertices[(i + 1) % vertices.len()];
        let p0 = pt(cur);
        let p3 = pt(next);
        if cur.out_handle == [0.0, 0.0] && next.in_handle == [0.0, 0.0] {
            raw.push(p3);
        } else {
            let p1 = handle(cur, cur.out_handle);
            let p2 = handle(next, next.in_handle);
            let steps = 24;
            for s in 1..=steps {
                let t = f64::from(s) / f64::from(steps);
                let mt = 1.0 - t;
                let x = mt * mt * mt * p0.0
                    + 3.0 * mt * mt * t * p1.0
                    + 3.0 * mt * t * t * p2.0
                    + t * t * t * p3.0;
                let y = mt * mt * mt * p0.1
                    + 3.0 * mt * mt * t * p1.1
                    + 3.0 * mt * t * t * p2.1
                    + t * t * t * p3.1;
                raw.push((x, y));
            }
        }
    }
    let mut cum = vec![0.0f64; raw.len()];
    let mut total = 0.0;
    for i in 1..raw.len() {
        total += (raw[i].0 - raw[i - 1].0).hypot(raw[i].1 - raw[i - 1].1);
        cum[i] = total;
    }
    let pts = raw
        .into_iter()
        .zip(cum)
        .map(|((x, y), d)| FlatPoint {
            x,
            y,
            progress: if total > 0.0 { d / total } else { 0.0 },
        })
        .collect();
    (pts, total)
}

fn dist2(a: [f64; 2], b: [f64; 2]) -> f64 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

fn mid2(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]
}

fn quad_arclen(p0: [f64; 2], p1: [f64; 2], p2: [f64; 2], depth: u32) -> f64 {
    let chord = dist2(p0, p2);
    let poly = dist2(p0, p1) + dist2(p1, p2);
    if poly - chord <= 1e-4 || depth >= 16 {
        return 0.5 * (chord + poly);
    }
    let q0 = mid2(p0, p1);
    let q1 = mid2(p1, p2);
    let r = mid2(q0, q1);
    quad_arclen(p0, q0, r, depth + 1) + quad_arclen(r, q1, p2, depth + 1)
}

fn cubic_arclen(p0: [f64; 2], p1: [f64; 2], p2: [f64; 2], p3: [f64; 2], depth: u32) -> f64 {
    let chord = dist2(p0, p3);
    let poly = dist2(p0, p1) + dist2(p1, p2) + dist2(p2, p3);
    if poly - chord <= 1e-4 || depth >= 16 {
        return 0.5 * (chord + poly);
    }
    let q0 = mid2(p0, p1);
    let q1 = mid2(p1, p2);
    let q2 = mid2(p2, p3);
    let r0 = mid2(q0, q1);
    let r1 = mid2(q1, q2);
    let s = mid2(r0, r1);
    cubic_arclen(p0, q0, r0, s, depth + 1) + cubic_arclen(s, r1, q2, p3, depth + 1)
}

fn path_arc_length(verbs: &[PathVerb]) -> f64 {
    let to64 = |p: [f32; 2]| [f64::from(p[0]), f64::from(p[1])];
    let mut total = 0.0;
    let mut cur = [0.0f64; 2];
    let mut start = [0.0f64; 2];
    for verb in verbs {
        match *verb {
            PathVerb::Move(p) => {
                cur = to64(p);
                start = cur;
            }
            PathVerb::Line(p) => {
                let next = to64(p);
                total += dist2(cur, next);
                cur = next;
            }
            PathVerb::Quad(c, p) => {
                let next = to64(p);
                total += quad_arclen(cur, to64(c), next, 0);
                cur = next;
            }
            PathVerb::Cubic(c1, c2, p) => {
                let next = to64(p);
                total += cubic_arclen(cur, to64(c1), to64(c2), next, 0);
                cur = next;
            }
            PathVerb::Close => {
                total += dist2(cur, start);
                cur = start;
            }
        }
    }
    total
}

fn wrap01(v: f64) -> f64 {
    ((v % 1.0) + 1.0) % 1.0
}

fn point_at_progress(pts: &[FlatPoint], progress: f64) -> FlatPoint {
    let target = progress.clamp(0.0, 1.0);
    if target <= 0.0 {
        return FlatPoint {
            progress: target,
            ..pts[0]
        };
    }
    if target >= 1.0 {
        return FlatPoint {
            progress: target,
            ..pts[pts.len() - 1]
        };
    }
    let mut lo = 0usize;
    let mut hi = pts.len() - 1;
    while lo + 1 < hi {
        let mid = (lo + hi) / 2;
        if pts[mid].progress < target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let a = pts[lo];
    let b = pts[hi];
    let span = (b.progress - a.progress).max(f64::EPSILON);
    let t = (target - a.progress) / span;
    FlatPoint {
        x: a.x + (b.x - a.x) * t,
        y: a.y + (b.y - a.y) * t,
        progress: target,
    }
}

fn add_circle_verbs(cx: f64, cy: f64, r: f64, out: &mut Vec<PathVerb>) {
    if r <= 0.0 {
        return;
    }
    let k = r * 0.552_284_749_8;
    let p = |x: f64, y: f64| [x as f32, y as f32];
    // Counter-clockwise in Y-down screen coordinates, matching the tapered ribbon
    // polygon so Fill::NonZero unions the caps instead of punching holes.
    out.push(PathVerb::Move(p(cx + r, cy)));
    out.push(PathVerb::Cubic(
        p(cx + r, cy - k),
        p(cx + k, cy - r),
        p(cx, cy - r),
    ));
    out.push(PathVerb::Cubic(
        p(cx - k, cy - r),
        p(cx - r, cy - k),
        p(cx - r, cy),
    ));
    out.push(PathVerb::Cubic(
        p(cx - r, cy + k),
        p(cx - k, cy + r),
        p(cx, cy + r),
    ));
    out.push(PathVerb::Cubic(
        p(cx + k, cy + r),
        p(cx + r, cy + k),
        p(cx + r, cy),
    ));
    out.push(PathVerb::Close);
}

fn build_tapered_path_verbs(
    vertices: &[MaskVertex],
    style: &ShapeStyle,
    resolved: &ResolvedTransform,
    canvas: (f64, f64),
    stroke_width: f64,
    flip_h: bool,
    flip_v: bool,
) -> Option<Vec<PathVerb>> {
    let (mut pts, total_len) =
        flatten_bezier_path(vertices, resolved.width, resolved.height, style.path_closed);
    if pts.len() < 2 || total_len <= 0.0 || stroke_width <= 0.0 {
        return None;
    }
    let left = canvas.0 / 2.0 + resolved.x - resolved.width / 2.0;
    let top = canvas.1 / 2.0 + resolved.y - resolved.height / 2.0;
    let cx = left + resolved.anchor_x;
    let cy = top + resolved.anchor_y;
    let sx = if flip_h { -1.0 } else { 1.0 };
    let sy = if flip_v { -1.0 } else { 1.0 };
    let (sin, cos) = resolved.rotation.to_radians().sin_cos();
    for p in &mut pts {
        let dx = (left + p.x - cx) * sx;
        let dy = (top + p.y - cy) * sy;
        p.x = cx + dx * cos - dy * sin;
        p.y = cy + dx * sin + dy * cos;
    }

    let raw_start = (style.trim_start / 100.0).clamp(0.0, 1.0);
    let raw_end = (style.trim_end / 100.0).clamp(0.0, 1.0);
    let lo = raw_start.min(raw_end);
    let hi = raw_start.max(raw_end);
    let len = hi - lo;
    if len <= 0.0 {
        return None;
    }
    let offset = style.trim_offset / 360.0;
    let s = wrap01(lo + offset);
    let ranges: Vec<(f64, f64, f64)> = if style.path_closed || s + len <= 1.0 + 1e-12 {
        vec![(s, len.min(1.0), 0.0)]
    } else {
        let first = 1.0 - s;
        let second = (len - first).max(0.0);
        if second <= 1e-12 {
            vec![(s, first, 0.0)]
        } else if first <= 1e-12 {
            vec![(0.0, second, 0.0)]
        } else {
            vec![(s, first, 0.0), (0.0, second, first / len)]
        }
    };
    let total_visible: f64 = ranges.iter().map(|r| r.1).sum();
    if total_visible <= 0.0 {
        return None;
    }
    let total_samples = ((total_len / 2.0).ceil() as usize).clamp(48, 256);
    let mut verbs = Vec::new();
    for (r_start, r_len, vis_start) in ranges {
        let count = ((total_samples as f64 * (r_len / total_visible)).ceil() as usize).max(2);
        let centerline: Vec<FlatPoint> = (0..=count)
            .map(|i| {
                let rp = i as f64 / count as f64;
                let vp = vis_start + (rp * r_len) / total_visible;
                let pp = r_start + rp * r_len;
                let p = point_at_progress(&pts, if style.path_closed { wrap01(pp) } else { pp });
                FlatPoint { progress: vp, ..p }
            })
            .collect();
        let last_idx = centerline.len() - 1;
        let mut left_edge = Vec::with_capacity(centerline.len());
        let mut right_edge = Vec::with_capacity(centerline.len());
        let mut radii = Vec::with_capacity(centerline.len());
        for (i, p) in centerline.iter().enumerate() {
            let prev = centerline[i.saturating_sub(1)];
            let next = centerline[(i + 1).min(last_idx)];
            let dx = next.x - prev.x;
            let dy = next.y - prev.y;
            let d = dx.hypot(dy);
            let (tx, ty) = if d > f64::EPSILON {
                (dx / d, dy / d)
            } else {
                (1.0, 0.0)
            };
            let radius = (stroke_width * taper_width_scale(p.progress, style)) / 2.0;
            let sq = if style.stroke_cap == StrokeCap::Square {
                if i == 0 {
                    -radius
                } else if i == last_idx {
                    radius
                } else {
                    0.0
                }
            } else {
                0.0
            };
            let x = p.x + tx * sq;
            let y = p.y + ty * sq;
            let (nx, ny) = (-ty, tx);
            left_edge.push([x + nx * radius, y + ny * radius]);
            right_edge.push([x - nx * radius, y - ny * radius]);
            radii.push(radius);
        }
        verbs.push(PathVerb::Move([
            left_edge[0][0] as f32,
            left_edge[0][1] as f32,
        ]));
        for p in &left_edge[1..] {
            verbs.push(PathVerb::Line([p[0] as f32, p[1] as f32]));
        }
        for p in right_edge.iter().rev() {
            verbs.push(PathVerb::Line([p[0] as f32, p[1] as f32]));
        }
        verbs.push(PathVerb::Close);
        if style.stroke_cap == StrokeCap::Round {
            add_circle_verbs(centerline[0].x, centerline[0].y, radii[0], &mut verbs);
            add_circle_verbs(
                centerline[last_idx].x,
                centerline[last_idx].y,
                radii[last_idx],
                &mut verbs,
            );
        }
    }
    Some(verbs)
}

pub fn shape_paint(
    style: &ShapeStyle,
    resolved: &ResolvedTransform,
    canvas: (f64, f64),
    scale_uniform: f64,
    opacity: f64,
) -> TextPaint {
    shape_paint_with_flip(
        style,
        resolved,
        canvas,
        scale_uniform,
        opacity,
        false,
        false,
    )
}

pub fn shape_paint_with_flip(
    style: &ShapeStyle,
    resolved: &ResolvedTransform,
    canvas: (f64, f64),
    scale_uniform: f64,
    opacity: f64,
    flip_h: bool,
    flip_v: bool,
) -> TextPaint {
    let mut draws = Vec::new();
    let corner_radius = (style.corner_radius * scale_uniform).max(0.0);
    let stroke_width = (style.stroke_width * scale_uniform).max(0.0);
    let left = canvas.0 / 2.0 + resolved.x - resolved.width / 2.0;
    let top = canvas.1 / 2.0 + resolved.y - resolved.height / 2.0;
    let shape_box = ShapeBox {
        shape: &style.shape,
        left,
        top,
        width: resolved.width,
        height: resolved.height,
        rotation: resolved.rotation,
        corner_radius,
        aspect_locked: style.aspect_locked,
    };
    let shape_xform = ShapeTransform {
        anchor_x: resolved.anchor_x,
        anchor_y: resolved.anchor_y,
        flip_h,
        flip_v,
    };
    let closed = !matches!(style.shape, MaskShapeKind::Path(_)) || style.path_closed;
    let verbs = outline::shape_verbs_with_transform(&shape_box, closed, shape_xform);
    if verbs.is_empty() {
        return TextPaint { draws };
    }

    let fill_enabled = !(matches!(style.shape, MaskShapeKind::Path(_)) && !style.path_closed)
        && style.fill_enabled;
    if fill_enabled {
        if let Some(grad) = style.fill_gradient {
            let rad = grad.angle_degrees.to_radians();
            let (sin_g, cos_g) = rad.sin_cos();
            let extent = 0.5 / cos_g.abs().max(sin_g.abs()).max(1e-6);
            let u_start = (0.5 - cos_g * extent, 0.5 - sin_g * extent);
            let u_end = (0.5 + cos_g * extent, 0.5 + sin_g * extent);
            let cx = left + resolved.anchor_x;
            let cy = top + resolved.anchor_y;
            let sx = if flip_h { -1.0 } else { 1.0 };
            let sy = if flip_v { -1.0 } else { 1.0 };
            let (sin_r, cos_r) = resolved.rotation.to_radians().sin_cos();
            let map_pt = |(ux, uy): (f64, f64)| -> [f32; 2] {
                let x = left + ux * resolved.width;
                let y = top + uy * resolved.height;
                let dx = (x - cx) * sx;
                let dy = (y - cy) * sy;
                [
                    (cx + dx * cos_r - dy * sin_r) as f32,
                    (cy + dx * sin_r + dy * cos_r) as f32,
                ]
            };
            draws.push(TextDraw {
                shape: TextShape::LinearGradientFill {
                    path: verbs.clone(),
                    start: map_pt(u_start),
                    end: map_pt(u_end),
                    start_color: colour(grad.start_color, opacity),
                    end_color: colour(grad.end_color, opacity),
                },
                color: [1.0, 1.0, 1.0, opacity as f32],
                shadow: None,
            });
        } else if let Some(rgb) = style.fill_color {
            draws.push(TextDraw {
                shape: TextShape::Fill(verbs.clone()),
                color: colour(rgb, opacity),
                shadow: None,
            });
        }
    }

    if style.stroke_enabled
        && stroke_width > 0.0
        && let Some(rgb) = style.stroke_color
    {
        let c = colour(rgb, opacity);
        if has_active_taper(style) {
            if let MaskShapeKind::Path(verts) = &style.shape {
                if let Some(taper_verbs) = build_tapered_path_verbs(
                    verts,
                    style,
                    resolved,
                    canvas,
                    stroke_width,
                    flip_h,
                    flip_v,
                ) {
                    draws.push(TextDraw {
                        shape: TextShape::Fill(taper_verbs),
                        color: c,
                        shadow: None,
                    });
                }
            } else {
                let perimeter = path_arc_length(&verbs);
                let raw_start = style.trim_start.clamp(0.0, 100.0);
                let raw_end = style.trim_end.clamp(0.0, 100.0);
                let lo = raw_start.min(raw_end);
                let hi = raw_start.max(raw_end);
                let visible = hi - lo;
                if perimeter > 0.0 && visible > 0.0 {
                    let count = 48usize;
                    let offset_pct = (style.trim_offset / 360.0) * 100.0;
                    let seg_len = visible / count as f64;
                    let overlap = (seg_len * 0.2).min(0.08);
                    for i in 0..count {
                        let prog = (i as f64 + 0.5) / count as f64;
                        let off = lo + offset_pct + i as f64 * seg_len;
                        let len = (seg_len + overlap).min(100.0);
                        let on = (len / 100.0) * perimeter;
                        let gap = (perimeter - on).max(0.0);
                        let w = stroke_width * taper_width_scale(prog, style);
                        if w > 0.0 && on > 0.0 {
                            draws.push(TextDraw {
                                shape: TextShape::VectorStroke {
                                    path: verbs.clone(),
                                    width: w as f32,
                                    cap: StrokeCap::Butt,
                                    join: style.stroke_join,
                                    miter_limit: style.stroke_miter_limit as f32,
                                    dash: Some((
                                        [on as f32, gap as f32],
                                        (-(off / 100.0) * perimeter) as f32,
                                    )),
                                },
                                color: c,
                                shadow: None,
                            });
                        }
                    }
                }
            }
        } else {
            let raw_start = style.trim_start.clamp(0.0, 100.0);
            let raw_end = style.trim_end.clamp(0.0, 100.0);
            let lo = raw_start.min(raw_end);
            let hi = raw_start.max(raw_end);
            let vis = hi - lo;
            if vis > 0.0 {
                let dash = if vis >= 100.0 {
                    None
                } else {
                    let perimeter = path_arc_length(&verbs);
                    if perimeter > 0.0 {
                        let on = (vis / 100.0) * perimeter;
                        let off = (perimeter - on).max(0.0);
                        let dash_offset =
                            -((lo / 100.0) * perimeter + (style.trim_offset / 360.0) * perimeter);
                        Some(([on as f32, off as f32], dash_offset as f32))
                    } else {
                        None
                    }
                };
                draws.push(TextDraw {
                    shape: TextShape::VectorStroke {
                        path: verbs,
                        width: stroke_width as f32,
                        cap: style.stroke_cap,
                        join: style.stroke_join,
                        miter_limit: style.stroke_miter_limit as f32,
                        dash,
                    },
                    color: c,
                    shadow: None,
                });
            }
        }
    }

    TextPaint { draws }
}

/// Paint a shape style with an ordered stack of procedural shape operators (`Repeater`,
/// `WigglePaths`, `ZigZag`, `RoundCorners`, `OffsetPaths`, `MergePaths`).
#[allow(clippy::too_many_arguments)]
pub fn shape_paint_with_modifiers(
    style: &ShapeStyle,
    modifiers: &[ShapeModifier],
    resolved: &ResolvedTransform,
    canvas: (f64, f64),
    scale_uniform: f64,
    opacity: f64,
    flip_h: bool,
    flip_v: bool,
    time_seconds: f64,
) -> TextPaint {
    shape_paint_stack(
        style,
        &[],
        modifiers,
        resolved,
        canvas,
        scale_uniform,
        opacity,
        flip_h,
        flip_v,
        time_seconds,
    )
}

/// Paint a primary shape plus optional secondary operand shapes through a stackable
/// procedural modifier pipeline into GPU-ready `TextPaint` draws.
#[allow(clippy::too_many_arguments)]
pub fn shape_paint_stack(
    style: &ShapeStyle,
    extra_shapes: &[(&MaskShapeKind, f64, f64, f64, f64)],
    modifiers: &[ShapeModifier],
    resolved: &ResolvedTransform,
    canvas: (f64, f64),
    scale_uniform: f64,
    opacity: f64,
    flip_h: bool,
    flip_v: bool,
    time_seconds: f64,
) -> TextPaint {
    if modifiers.is_empty() && extra_shapes.is_empty() {
        return shape_paint_with_flip(
            style,
            resolved,
            canvas,
            scale_uniform,
            opacity,
            flip_h,
            flip_v,
        );
    }

    let corner_radius = (style.corner_radius * scale_uniform).max(0.0);
    let stroke_width = (style.stroke_width * scale_uniform).max(0.0);
    let left = canvas.0 / 2.0 + resolved.x - resolved.width / 2.0;
    let top = canvas.1 / 2.0 + resolved.y - resolved.height / 2.0;
    let shape_box = ShapeBox {
        shape: &style.shape,
        left,
        top,
        width: resolved.width,
        height: resolved.height,
        rotation: resolved.rotation,
        corner_radius,
        aspect_locked: style.aspect_locked,
    };
    let shape_xform = ShapeTransform {
        anchor_x: resolved.anchor_x,
        anchor_y: resolved.anchor_y,
        flip_h,
        flip_v,
    };
    let closed = !matches!(style.shape, MaskShapeKind::Path(_)) || style.path_closed;
    let primary_verbs = outline::shape_verbs_with_transform(&shape_box, closed, shape_xform);
    if primary_verbs.is_empty() {
        return TextPaint { draws: Vec::new() };
    }

    let mut base_paths = Vec::with_capacity(1 + extra_shapes.len());
    base_paths.push(primary_verbs);
    for &(extra_kind, dx, dy, ew, eh) in extra_shapes {
        let extra_left = canvas.0 / 2.0 + resolved.x + dx - ew / 2.0;
        let extra_top = canvas.1 / 2.0 + resolved.y + dy - eh / 2.0;
        let extra_box = ShapeBox {
            shape: extra_kind,
            left: extra_left,
            top: extra_top,
            width: ew,
            height: eh,
            rotation: resolved.rotation,
            corner_radius: 0.0,
            aspect_locked: style.aspect_locked,
        };
        let extra_xform = ShapeTransform {
            anchor_x: ew / 2.0,
            anchor_y: eh / 2.0,
            flip_h,
            flip_v,
        };
        let extra_verbs = outline::shape_verbs_with_transform(&extra_box, true, extra_xform);
        if !extra_verbs.is_empty() {
            base_paths.push(extra_verbs);
        }
    }

    let pivot = [left + resolved.anchor_x, top + resolved.anchor_y];
    let instances = evaluate_shape_modifiers(&base_paths, modifiers, pivot, time_seconds);
    let mut draws = Vec::with_capacity(instances.len() * 2);
    let fill_enabled = !(matches!(style.shape, MaskShapeKind::Path(_)) && !style.path_closed)
        && style.fill_enabled;

    for inst in instances {
        let inst_opacity = (opacity * inst.opacity).clamp(0.0, 1.0);
        if inst_opacity <= 0.0 {
            continue;
        }
        let verbs = inst.combined_verbs();
        if verbs.is_empty() {
            continue;
        }

        if fill_enabled {
            if let Some(grad) = style.fill_gradient {
                let rad = grad.angle_degrees.to_radians();
                let (sin_g, cos_g) = rad.sin_cos();
                let extent = 0.5 / cos_g.abs().max(sin_g.abs()).max(1e-6);
                let u_start = (0.5 - cos_g * extent, 0.5 - sin_g * extent);
                let u_end = (0.5 + cos_g * extent, 0.5 + sin_g * extent);
                let cx = left + resolved.anchor_x;
                let cy = top + resolved.anchor_y;
                let sx = if flip_h { -1.0 } else { 1.0 };
                let sy = if flip_v { -1.0 } else { 1.0 };
                let (sin_r, cos_r) = resolved.rotation.to_radians().sin_cos();
                let map_pt = |(ux, uy): (f64, f64)| -> [f32; 2] {
                    let x = left + ux * resolved.width;
                    let y = top + uy * resolved.height;
                    let dx = (x - cx) * sx;
                    let dy = (y - cy) * sy;
                    [
                        (cx + dx * cos_r - dy * sin_r) as f32,
                        (cy + dx * sin_r + dy * cos_r) as f32,
                    ]
                };
                draws.push(TextDraw {
                    shape: TextShape::LinearGradientFill {
                        path: verbs.clone(),
                        start: map_pt(u_start),
                        end: map_pt(u_end),
                        start_color: colour(grad.start_color, inst_opacity),
                        end_color: colour(grad.end_color, inst_opacity),
                    },
                    color: [1.0, 1.0, 1.0, inst_opacity as f32],
                    shadow: None,
                });
            } else if let Some(rgb) = style.fill_color {
                draws.push(TextDraw {
                    shape: TextShape::Fill(verbs.clone()),
                    color: colour(rgb, inst_opacity),
                    shadow: None,
                });
            }
        }

        if style.stroke_enabled
            && stroke_width > 0.0
            && let Some(rgb) = style.stroke_color
        {
            let raw_start = style.trim_start.clamp(0.0, 100.0);
            let raw_end = style.trim_end.clamp(0.0, 100.0);
            let lo = raw_start.min(raw_end);
            let hi = raw_start.max(raw_end);
            let vis = hi - lo;
            if vis > 0.0 {
                let dash = if vis >= 100.0 {
                    None
                } else {
                    let perimeter = path_arc_length(&verbs);
                    if perimeter > 0.0 {
                        let on = (vis / 100.0) * perimeter;
                        let off = (perimeter - on).max(0.0);
                        let dash_offset =
                            -((lo / 100.0) * perimeter + (style.trim_offset / 360.0) * perimeter);
                        Some(([on as f32, off as f32], dash_offset as f32))
                    } else {
                        None
                    }
                };
                draws.push(TextDraw {
                    shape: TextShape::VectorStroke {
                        path: verbs,
                        width: stroke_width as f32,
                        cap: style.stroke_cap,
                        join: style.stroke_join,
                        miter_limit: style.stroke_miter_limit as f32,
                        dash,
                    },
                    color: colour(rgb, inst_opacity),
                    shadow: None,
                });
            }
        }
    }

    TextPaint { draws }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_style(shape: MaskShapeKind) -> ShapeStyle {
        ShapeStyle {
            shape,
            corner_radius: 0.0,
            aspect_locked: false,
            path_closed: false,
            fill_enabled: false,
            fill_color: None,
            fill_gradient: None,
            stroke_enabled: true,
            stroke_color: Some([255, 255, 255]),
            stroke_width: 10.0,
            stroke_cap: StrokeCap::Round,
            stroke_join: StrokeJoin::Round,
            stroke_miter_limit: 4.0,
            trim_start: 0.0,
            trim_end: 100.0,
            trim_offset: 0.0,
            taper_start_width: 100.0,
            taper_end_width: 100.0,
            taper_start_length: 0.0,
            taper_end_length: 0.0,
            live_path_vertices: None,
        }
    }

    fn base_transform(width: f64, height: f64) -> ResolvedTransform {
        ResolvedTransform {
            x: 0.0,
            y: 0.0,
            width,
            height,
            rotation: 0.0,
            opacity: 1.0,
            corner_radius: 0.0,
            anchor_x: width / 2.0,
            anchor_y: height / 2.0,
            flip_horizontal: false,
            flip_vertical: false,
        }
    }

    fn horiz_path() -> MaskShapeKind {
        MaskShapeKind::Path(vec![
            MaskVertex {
                position: [0.0, 0.5],
                in_handle: [0.0, 0.0],
                out_handle: [0.0, 0.0],
            },
            MaskVertex {
                position: [1.0, 0.5],
                in_handle: [0.0, 0.0],
                out_handle: [0.0, 0.0],
            },
        ])
    }

    fn subpath_signed_areas(verbs: &[PathVerb]) -> Vec<f64> {
        let mut areas = Vec::new();
        let mut pts: Vec<[f64; 2]> = Vec::new();
        let mut cur = [0.0f64; 2];
        let flush = |pts: &mut Vec<[f64; 2]>, areas: &mut Vec<f64>| {
            if pts.len() >= 3 {
                let mut a = 0.0;
                for i in 0..pts.len() {
                    let p0 = pts[i];
                    let p1 = pts[(i + 1) % pts.len()];
                    a += p0[0] * p1[1] - p1[0] * p0[1];
                }
                areas.push(a * 0.5);
            }
            pts.clear();
        };
        for verb in verbs {
            match *verb {
                PathVerb::Move(p) => {
                    flush(&mut pts, &mut areas);
                    cur = [f64::from(p[0]), f64::from(p[1])];
                    pts.push(cur);
                }
                PathVerb::Line(p) => {
                    cur = [f64::from(p[0]), f64::from(p[1])];
                    pts.push(cur);
                }
                PathVerb::Quad(c, p) => {
                    let p0 = cur;
                    let p1 = [f64::from(c[0]), f64::from(c[1])];
                    let p2 = [f64::from(p[0]), f64::from(p[1])];
                    for s in 1..=8 {
                        let t = f64::from(s) / 8.0;
                        let u = 1.0 - t;
                        pts.push([
                            u * u * p0[0] + 2.0 * u * t * p1[0] + t * t * p2[0],
                            u * u * p0[1] + 2.0 * u * t * p1[1] + t * t * p2[1],
                        ]);
                    }
                    cur = p2;
                }
                PathVerb::Cubic(c1, c2, p) => {
                    let p0 = cur;
                    let p1 = [f64::from(c1[0]), f64::from(c1[1])];
                    let p2 = [f64::from(c2[0]), f64::from(c2[1])];
                    let p3 = [f64::from(p[0]), f64::from(p[1])];
                    for s in 1..=8 {
                        let t = f64::from(s) / 8.0;
                        let u = 1.0 - t;
                        pts.push([
                            u * u * u * p0[0]
                                + 3.0 * u * u * t * p1[0]
                                + 3.0 * u * t * t * p2[0]
                                + t * t * t * p3[0],
                            u * u * u * p0[1]
                                + 3.0 * u * u * t * p1[1]
                                + 3.0 * u * t * t * p2[1]
                                + t * t * t * p3[1],
                        ]);
                    }
                    cur = p3;
                }
                PathVerb::Close => flush(&mut pts, &mut areas),
            }
        }
        flush(&mut pts, &mut areas);
        areas
    }

    #[test]
    fn shape1_trim_path_inverted_start_gt_end_and_full_100_to_0() {
        let tr = base_transform(100.0, 100.0);
        // 1. Non-tapered: start=100, end=0 draws 100%, NOT 0%
        let mut s_full = base_style(MaskShapeKind::Rectangle);
        s_full.trim_start = 100.0;
        s_full.trim_end = 0.0;
        let paint = shape_paint(&s_full, &tr, (200.0, 200.0), 1.0, 1.0);
        match &paint.draws[0].shape {
            TextShape::VectorStroke { dash, .. } => {
                assert!(
                    dash.is_none(),
                    "start=100, end=0 should draw full 100% stroke (dash=None), got {dash:?}"
                );
            }
            other => panic!("expected VectorStroke, got {other:?}"),
        }

        // 2. Non-tapered: start=70, end=30 draws [30%, 70%] = 40% (perimeter=400 -> on=160, offset=-120)
        let mut s_inv = base_style(MaskShapeKind::Rectangle);
        s_inv.trim_start = 70.0;
        s_inv.trim_end = 30.0;
        let paint = shape_paint(&s_inv, &tr, (200.0, 200.0), 1.0, 1.0);
        match &paint.draws[0].shape {
            TextShape::VectorStroke {
                dash: Some(([on, off], offset)),
                ..
            } => {
                assert!((*on - 160.0).abs() < 1.0, "expected on=160 (40%), got {on}");
                assert!(
                    (*off - 240.0).abs() < 1.0,
                    "expected off=240 (60%), got {off}"
                );
                assert!(
                    (*offset - (-120.0)).abs() < 1.0,
                    "expected offset=-120 (30%), got {offset}"
                );
            }
            other => panic!("expected dashed VectorStroke, got {other:?}"),
        }

        // 3. Tapered Bezier path: start=100, end=0 draws 100% (not empty)
        let mut s_taper_full = base_style(horiz_path());
        s_taper_full.taper_start_length = 50.0;
        s_taper_full.taper_start_width = 0.0;
        s_taper_full.trim_start = 100.0;
        s_taper_full.trim_end = 0.0;
        let paint = shape_paint(&s_taper_full, &tr, (200.0, 200.0), 1.0, 1.0);
        assert!(
            !paint.draws.is_empty(),
            "tapered path start=100, end=0 must draw 100%, not empty"
        );

        // 4. Tapered Bezier path: start=70, end=30 draws x in [80, 120] (middle 40% of [50, 150])
        let mut s_taper_inv = s_taper_full.clone();
        s_taper_inv.stroke_cap = StrokeCap::Butt;
        s_taper_inv.trim_start = 70.0;
        s_taper_inv.trim_end = 30.0;
        let paint = shape_paint(&s_taper_inv, &tr, (200.0, 200.0), 1.0, 1.0);
        let TextShape::Fill(verbs) = &paint.draws[0].shape else {
            panic!("expected tapered Fill");
        };
        let xs: Vec<f32> = verbs
            .iter()
            .filter_map(|v| match *v {
                PathVerb::Move(p) | PathVerb::Line(p) => Some(p[0]),
                _ => None,
            })
            .collect();
        let min_x = xs.iter().copied().fold(f32::INFINITY, f32::min);
        let max_x = xs.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        assert!(
            (min_x - 80.0).abs() < 1.5 && (max_x - 120.0).abs() < 1.5,
            "expected tapered [30%, 70%] -> x in [80, 120], got [{min_x}, {max_x}]"
        );

        // 5. Tapered Bezier path: start=0, end=100 still applies trim_offset
        let mut s_taper_off = base_style(horiz_path());
        s_taper_off.path_closed = true;
        s_taper_off.stroke_cap = StrokeCap::Butt;
        s_taper_off.taper_start_length = 40.0;
        s_taper_off.taper_start_width = 0.0;
        s_taper_off.trim_start = 0.0;
        s_taper_off.trim_end = 100.0;
        let p0 = shape_paint(&s_taper_off, &tr, (200.0, 200.0), 1.0, 1.0);
        s_taper_off.trim_offset = 180.0;
        let p180 = shape_paint(&s_taper_off, &tr, (200.0, 200.0), 1.0, 1.0);
        assert_ne!(
            p0.draws[0].shape, p180.draws[0].shape,
            "start=0, end=100 on tapered path must still apply trim_offset"
        );
    }

    #[test]
    fn shape1_exact_perimeter_for_unlocked_800x200_heart() {
        let mut style = base_style(MaskShapeKind::Heart);
        style.aspect_locked = false;
        style.trim_start = 0.0;
        style.trim_end = 50.0;
        let tr = base_transform(800.0, 200.0);
        let paint = shape_paint(&style, &tr, (1000.0, 400.0), 1.0, 1.0);
        let TextShape::VectorStroke {
            dash: Some(([on, off], _)),
            ..
        } = &paint.draws[0].shape
        else {
            panic!("expected dashed VectorStroke");
        };
        let period = on + off;
        // True perimeter of an 800x200 unlocked heart is > 1600 px (heuristic gave 200*3.35 = 670 px)
        assert!(
            period > 1600.0,
            "unlocked 800x200 heart perimeter should be > 1600 px, got {period}"
        );
    }

    #[test]
    fn shape2_tapered_bezier_round_caps_match_ribbon_winding() {
        let mut style = base_style(horiz_path());
        style.stroke_cap = StrokeCap::Round;
        style.taper_start_length = 30.0;
        style.taper_start_width = 40.0;
        style.taper_end_length = 30.0;
        style.taper_end_width = 40.0;
        let tr = base_transform(200.0, 100.0);
        let paint = shape_paint(&style, &tr, (400.0, 200.0), 1.0, 1.0);
        let TextShape::Fill(verbs) = &paint.draws[0].shape else {
            panic!("expected tapered Fill");
        };
        let areas = subpath_signed_areas(verbs);
        assert_eq!(
            areas.len(),
            3,
            "expected ribbon + 2 round caps, got {areas:?}"
        );
        assert!(
            areas.iter().all(|&a| a < 0.0),
            "ribbon and both round caps must share CCW (negative) winding in Y-down, got {areas:?}"
        );
    }

    #[test]
    fn xform3_shape_paint_honors_custom_anchor() {
        let mut style = base_style(MaskShapeKind::Rectangle);
        style.fill_enabled = true;
        style.fill_color = Some([255, 0, 0]);
        style.stroke_enabled = false;
        let mut tr = base_transform(100.0, 40.0);
        tr.rotation = 90.0;
        tr.anchor_x = 0.0;
        tr.anchor_y = 0.0;
        // Box before rotation: left=50, top=80, width=100, height=40.
        // Rotating 90 deg CW around top-left (50, 80) maps:
        // (50, 80) -> (50, 80), (150, 80) -> (50, 180), (150, 120) -> (10, 180), (50, 120) -> (10, 80).
        let paint = shape_paint(&style, &tr, (200.0, 200.0), 1.0, 1.0);
        let TextShape::Fill(verbs) = &paint.draws[0].shape else {
            panic!("expected Fill");
        };
        let xs: Vec<f32> = verbs
            .iter()
            .filter_map(|v| match *v {
                PathVerb::Move(p) | PathVerb::Line(p) => Some(p[0]),
                _ => None,
            })
            .collect();
        let min_x = xs.iter().copied().fold(f32::INFINITY, f32::min);
        let max_x = xs.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        assert!(
            (min_x - 10.0).abs() < 0.5 && (max_x - 50.0).abs() < 0.5,
            "expected x in [10, 50] around top-left anchor, got [{min_x}, {max_x}]"
        );

        // Gradient fill + flip_h: start/end flip horizontally across anchor
        style.fill_gradient = Some(ShapeLinearGradient {
            start_color: [255, 0, 0],
            end_color: [0, 0, 255],
            angle_degrees: 0.0,
        });
        tr.rotation = 0.0;
        tr.anchor_x = 50.0;
        tr.anchor_y = 20.0;
        let normal = shape_paint_with_flip(&style, &tr, (200.0, 200.0), 1.0, 1.0, false, false);
        let flipped = shape_paint_with_flip(&style, &tr, (200.0, 200.0), 1.0, 1.0, true, false);
        let (
            TextShape::LinearGradientFill {
                start: ns, end: ne, ..
            },
            TextShape::LinearGradientFill {
                start: fs, end: fe, ..
            },
        ) = (&normal.draws[0].shape, &flipped.draws[0].shape)
        else {
            panic!("expected LinearGradientFill");
        };
        assert!(
            (fs[0] - ne[0]).abs() < 0.5 && (fe[0] - ns[0]).abs() < 0.5,
            "flip_h should swap horizontal gradient endpoints: normal=({ns:?}..{ne:?}), flipped=({fs:?}..{fe:?})"
        );
    }

    #[test]
    fn gpu_03_shape_modifiers_from_metadata_parses_all_six_kinds() {
        use std::collections::BTreeMap;

        let obj = |pairs: &[(&str, MetadataValue)]| -> MetadataValue {
            let mut m = BTreeMap::new();
            for (k, v) in pairs {
                m.insert((*k).to_owned(), v.clone());
            }
            MetadataValue::Object(m)
        };
        let list = MetadataValue::Array(vec![
            obj(&[
                ("kind", MetadataValue::String("repeater".into())),
                ("copies", MetadataValue::Number(3.0)),
            ]),
            obj(&[("kind", MetadataValue::String("wigglePaths".into()))]),
            obj(&[("kind", MetadataValue::String("zigZag".into()))]),
            obj(&[
                ("kind", MetadataValue::String("roundCorners".into())),
                ("radius", MetadataValue::Number(8.0)),
            ]),
            obj(&[
                ("kind", MetadataValue::String("offsetPaths".into())),
                ("amount", MetadataValue::Number(4.0)),
            ]),
            obj(&[
                ("kind", MetadataValue::String("mergePaths".into())),
                ("mode", MetadataValue::String("subtract".into())),
            ]),
        ]);
        let meta = obj(&[("shapeModifiers", list)]);
        let mods = shape_modifiers_from_metadata(Some(&meta));
        assert_eq!(mods.len(), 6);
        assert!(matches!(mods[0], ShapeModifier::Repeater(ref r) if (r.copies - 3.0).abs() < 1e-6));
        assert!(matches!(mods[1], ShapeModifier::WigglePaths(_)));
        assert!(matches!(mods[2], ShapeModifier::ZigZag(_)));
        assert!(
            matches!(mods[3], ShapeModifier::RoundCorners(ref r) if (r.radius - 8.0).abs() < 1e-6)
        );
        assert!(
            matches!(mods[4], ShapeModifier::OffsetPaths(ref o) if (o.amount - 4.0).abs() < 1e-6)
        );
        assert!(
            matches!(mods[5], ShapeModifier::MergePaths(ref m) if m.mode == MergePathsMode::Subtract)
        );
    }
}
