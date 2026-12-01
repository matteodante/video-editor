//! Drawn vector shapes (`type: 'shape'`, `isMask: false`, M6): ports 0.1.11's `canvas-shapes.ts`,
//! `linear-gradient.ts`, `taper-path.ts`, `taper-outline.ts`, and `animated-shape-item.ts` into
//! `editor_types::text::TextPaint` for `vello_gpu` rasterization.

use crate::keyframes::{ItemKeyframes, PathVertexComponent, Property, interpolate};
use crate::outline::{self, ShapeBox};
use crate::project::{MaskShapeKind, MaskVertex, TriangleDirection};
use crate::transforms::ResolvedTransform;
use editor_types::text::{PathVerb, StrokeCap, StrokeJoin, TextDraw, TextPaint, TextShape};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// Linear gradient fill for a drawn vector shape (`resolveShapeLinearGradient`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeLinearGradient {
    pub start_color: [u8; 3],
    pub end_color: [u8; 3],
    pub angle_degrees: f64,
}

/// Complete style and geometry of a drawn vector shape (`ShapeItem` with `isMask: false`).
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

/// Resolve animated shape properties (`trimPath*`, `taper*`, `pathVertex:*`, and `livePreview.pathVertices`).
pub fn animated_shape(
    style: &ShapeStyle,
    keyframes: Option<&ItemKeyframes>,
    relative_frame: f64,
) -> ShapeStyle {
    let mut out = style.clone();
    if let Some(k) = keyframes {
        let eval = |p: Property, base: f64| {
            let lane = k.lane(p);
            if lane.is_empty() {
                base
            } else {
                interpolate(lane, relative_frame, base)
            }
        };
        out.trim_start = eval(Property::TrimPathStart, out.trim_start);
        out.trim_end = eval(Property::TrimPathEnd, out.trim_end);
        out.trim_offset = eval(Property::TrimPathOffset, out.trim_offset);
        out.taper_start_width = eval(Property::TaperStartWidth, out.taper_start_width);
        out.taper_end_width = eval(Property::TaperEndWidth, out.taper_end_width);
        out.taper_start_length = eval(Property::TaperStartLength, out.taper_start_length);
        out.taper_end_length = eval(Property::TaperEndLength, out.taper_end_length);
    }
    if let Some(live) = &style.live_path_vertices {
        out.shape = MaskShapeKind::Path(live.clone());
    } else if let (MaskShapeKind::Path(base), Some(k)) = (&style.shape, keyframes)
        && !k.path_vertices.is_empty()
    {
        let mut verts = base.clone();
        for (idx, v) in verts.iter_mut().enumerate() {
            for comp in [
                PathVertexComponent::PositionX,
                PathVertexComponent::PositionY,
                PathVertexComponent::InX,
                PathVertexComponent::InY,
                PathVertexComponent::OutX,
                PathVertexComponent::OutY,
            ] {
                let lane = k.path_vertex_lane(idx, comp);
                if lane.is_empty() {
                    continue;
                }
                let slot = match comp {
                    PathVertexComponent::PositionX => &mut v.position[0],
                    PathVertexComponent::PositionY => &mut v.position[1],
                    PathVertexComponent::InX => &mut v.in_handle[0],
                    PathVertexComponent::InY => &mut v.in_handle[1],
                    PathVertexComponent::OutX => &mut v.out_handle[0],
                    PathVertexComponent::OutY => &mut v.out_handle[1],
                };
                *slot = interpolate(lane, relative_frame, *slot);
            }
        }
        out.shape = MaskShapeKind::Path(verts);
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

fn estimate_shape_perimeter(style: &ShapeStyle, width: f64, height: f64, corner_r: f64) -> f64 {
    let w = width.max(0.0);
    let h = height.max(0.0);
    match &style.shape {
        MaskShapeKind::Path(verts) => flatten_bezier_path(verts, w, h, style.path_closed).1,
        MaskShapeKind::Rectangle => {
            let r = corner_r.min(w / 2.0).min(h / 2.0);
            2.0 * (w + h - 4.0 * r) + 2.0 * PI * r
        }
        MaskShapeKind::Circle | MaskShapeKind::Ellipse => {
            let locked = w.min(h);
            let rx = if matches!(style.shape, MaskShapeKind::Circle) && style.aspect_locked {
                locked / 2.0
            } else {
                w / 2.0
            };
            let ry = if matches!(style.shape, MaskShapeKind::Circle) && style.aspect_locked {
                locked / 2.0
            } else {
                h / 2.0
            };
            PI * (3.0 * (rx + ry) - ((3.0 * rx + ry) * (rx + 3.0 * ry)).max(0.0).sqrt())
        }
        MaskShapeKind::Heart => w.min(h) * 3.35,
        MaskShapeKind::Triangle(dir) => {
            if style.aspect_locked {
                w.min(h) * 3.0
            } else if matches!(dir, TriangleDirection::Left | TriangleDirection::Right) {
                h + 2.0 * w.hypot(h / 2.0)
            } else {
                w + 2.0 * (w / 2.0).hypot(h)
            }
        }
        MaskShapeKind::Star {
            points,
            inner_radius,
        } => {
            let count = (points.round() as usize).max(3) * 2;
            let (pw, ph) = if style.aspect_locked {
                let s = w.min(h);
                (s, s)
            } else {
                (w, h)
            };
            let verts: Vec<(f64, f64)> = (0..count)
                .map(|i| {
                    let a = (i as f64 / count as f64) * TAU - FRAC_PI_2;
                    let r = if i % 2 == 1 { *inner_radius } else { 1.0 };
                    (a.cos() * (pw / 2.0) * r, a.sin() * (ph / 2.0) * r)
                })
                .collect();
            (0..count)
                .map(|i| {
                    let a = verts[i];
                    let b = verts[(i + 1) % count];
                    (b.0 - a.0).hypot(b.1 - a.1)
                })
                .sum()
        }
        MaskShapeKind::Polygon { points } => {
            let count = (points.round() as usize).max(3);
            let (pw, ph) = if style.aspect_locked {
                let s = w.min(h);
                (s, s)
            } else {
                (w, h)
            };
            let verts: Vec<(f64, f64)> = (0..count)
                .map(|i| {
                    let a = (i as f64 / count as f64) * TAU - FRAC_PI_2;
                    (a.cos() * (pw / 2.0), a.sin() * (ph / 2.0))
                })
                .collect();
            (0..count)
                .map(|i| {
                    let a = verts[i];
                    let b = verts[(i + 1) % count];
                    (b.0 - a.0).hypot(b.1 - a.1)
                })
                .sum()
        }
    }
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
    // 4-cubic circle approximation (kappa = 0.5522847498)
    let k = r * 0.552_284_749_8;
    let p = |x: f64, y: f64| [x as f32, y as f32];
    out.push(PathVerb::Move(p(cx + r, cy)));
    out.push(PathVerb::Cubic(
        p(cx + r, cy + k),
        p(cx + k, cy + r),
        p(cx, cy + r),
    ));
    out.push(PathVerb::Cubic(
        p(cx - k, cy + r),
        p(cx - r, cy + k),
        p(cx - r, cy),
    ));
    out.push(PathVerb::Cubic(
        p(cx - r, cy - k),
        p(cx - k, cy - r),
        p(cx, cy - r),
    ));
    out.push(PathVerb::Cubic(
        p(cx + k, cy - r),
        p(cx + r, cy - k),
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
) -> Option<Vec<PathVerb>> {
    let (mut pts, total_len) =
        flatten_bezier_path(vertices, resolved.width, resolved.height, style.path_closed);
    if pts.len() < 2 || total_len <= 0.0 || stroke_width <= 0.0 {
        return None;
    }
    let cx = canvas.0 / 2.0 + resolved.x;
    let cy = canvas.1 / 2.0 + resolved.y;
    let left = cx - resolved.width / 2.0;
    let top = cy - resolved.height / 2.0;
    let (sin, cos) = resolved.rotation.to_radians().sin_cos();
    for p in &mut pts {
        let dx = left + p.x - cx;
        let dy = top + p.y - cy;
        p.x = cx + dx * cos - dy * sin;
        p.y = cy + dx * sin + dy * cos;
    }

    let start = (style.trim_start / 100.0).clamp(0.0, 1.0);
    let end = (style.trim_end / 100.0).clamp(0.0, 1.0);
    let ranges: Vec<(f64, f64, f64)> = if start == 0.0 && end == 1.0 {
        vec![(0.0, 1.0, 0.0)]
    } else {
        let offset = style.trim_offset / 360.0;
        let len = wrap01(end - start);
        if len <= 0.0 {
            return None;
        }
        let s = wrap01(start + offset);
        if style.path_closed || s + len <= 1.0 {
            vec![(s, len, 0.0)]
        } else {
            let first = 1.0 - s;
            let second = len - first;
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

/// Build the `TextPaint` draws for a vector shape layer at `resolved` (already scaled to `canvas`).
pub fn shape_paint(
    style: &ShapeStyle,
    resolved: &ResolvedTransform,
    canvas: (f64, f64),
    scale_uniform: f64,
    opacity: f64,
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
    let closed = !matches!(style.shape, MaskShapeKind::Path(_)) || style.path_closed;
    let verbs = outline::shape_verbs(&shape_box, closed);
    if verbs.is_empty() {
        return TextPaint { draws };
    }

    // 1. Fill (skipped for open custom paths, matching `canvas-shapes.ts`)
    let fill_enabled = !(matches!(style.shape, MaskShapeKind::Path(_)) && !style.path_closed)
        && style.fill_enabled;
    if fill_enabled {
        if let Some(grad) = style.fill_gradient {
            let rad = grad.angle_degrees.to_radians();
            let (sin_g, cos_g) = rad.sin_cos();
            let extent = 0.5 / cos_g.abs().max(sin_g.abs()).max(1e-6);
            let u_start = (0.5 - cos_g * extent, 0.5 - sin_g * extent);
            let u_end = (0.5 + cos_g * extent, 0.5 + sin_g * extent);
            let cx = canvas.0 / 2.0 + resolved.x;
            let cy = canvas.1 / 2.0 + resolved.y;
            let (sin_r, cos_r) = resolved.rotation.to_radians().sin_cos();
            let map_pt = |(ux, uy): (f64, f64)| -> [f32; 2] {
                let x = left + ux * resolved.width;
                let y = top + uy * resolved.height;
                let dx = x - cx;
                let dy = y - cy;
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

    // 2. Stroke (solid, trimmed, or tapered)
    if style.stroke_enabled
        && stroke_width > 0.0
        && let Some(rgb) = style.stroke_color
    {
        let c = colour(rgb, opacity);
        if has_active_taper(style) {
            if let MaskShapeKind::Path(verts) = &style.shape {
                if let Some(taper_verbs) =
                    build_tapered_path_verbs(verts, style, resolved, canvas, stroke_width)
                {
                    draws.push(TextDraw {
                        shape: TextShape::Fill(taper_verbs),
                        color: c,
                        shadow: None,
                    });
                }
            } else {
                let perimeter =
                    estimate_shape_perimeter(style, resolved.width, resolved.height, corner_radius);
                let start = style.trim_start.clamp(0.0, 100.0);
                let end = style.trim_end.clamp(0.0, 100.0);
                let full = start == 0.0 && end == 100.0;
                let visible = if full {
                    100.0
                } else {
                    (((end - start) % 100.0) + 100.0) % 100.0
                };
                if perimeter > 0.0 && visible > 0.0 {
                    let count = 48usize;
                    let offset_pct = (style.trim_offset / 360.0) * 100.0;
                    let seg_len = visible / count as f64;
                    let overlap = (seg_len * 0.2).min(0.08);
                    for i in 0..count {
                        let prog = (i as f64 + 0.5) / count as f64;
                        let off = start + offset_pct + i as f64 * seg_len;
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
            let start = style.trim_start.clamp(0.0, 100.0);
            let end = style.trim_end.clamp(0.0, 100.0);
            let dash = if start == 0.0 && end == 100.0 {
                None
            } else {
                let perimeter =
                    estimate_shape_perimeter(style, resolved.width, resolved.height, corner_radius);
                if perimeter > 0.0 {
                    let vis = (((end - start) % 100.0) + 100.0) % 100.0;
                    let on = (vis / 100.0) * perimeter;
                    let off = ((100.0 - vis) / 100.0) * perimeter;
                    let dash_offset =
                        -((start / 100.0) * perimeter + (style.trim_offset / 360.0) * perimeter);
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

    TextPaint { draws }
}
