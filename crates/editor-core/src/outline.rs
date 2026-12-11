use crate::project::{MaskShapeKind, MaskVertex, TriangleDirection};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Svg {
    Move(f64, f64),
    Line(f64, f64),
    Quad(f64, f64, f64, f64),
    Cubic(f64, f64, f64, f64, f64, f64),
    Arc(f64, f64, f64, bool, bool, f64, f64),
    Close,
}

impl Svg {
    fn map(self, f: impl Fn(f64, f64) -> (f64, f64)) -> Svg {
        match self {
            Svg::Move(x, y) => {
                let (x, y) = f(x, y);
                Svg::Move(x, y)
            }
            Svg::Line(x, y) => {
                let (x, y) = f(x, y);
                Svg::Line(x, y)
            }
            Svg::Quad(x1, y1, x, y) => {
                let ((x1, y1), (x, y)) = (f(x1, y1), f(x, y));
                Svg::Quad(x1, y1, x, y)
            }
            Svg::Cubic(x1, y1, x2, y2, x, y) => {
                let ((x1, y1), (x2, y2), (x, y)) = (f(x1, y1), f(x2, y2), f(x, y));
                Svg::Cubic(x1, y1, x2, y2, x, y)
            }
            Svg::Arc(rx, ry, turn, large, sweep, x, y) => {
                let (x, y) = f(x, y);
                Svg::Arc(rx, ry, turn, large, sweep, x, y)
            }
            Svg::Close => Svg::Close,
        }
    }
}

struct Shape {
    path: Vec<Svg>,
    width: f64,
    height: f64,
}

fn rect(width: f64, height: f64, corner_radius: f64) -> Shape {
    let r = corner_radius.min(width / 2.0).min(height / 2.0);
    let path = if r > 0.0 {
        let arc = |x, y| Svg::Arc(r, r, 0.0, false, true, x, y);
        vec![
            Svg::Move(r, 0.0),
            Svg::Line(width - r, 0.0),
            arc(width, r),
            Svg::Line(width, height - r),
            arc(width - r, height),
            Svg::Line(r, height),
            arc(0.0, height - r),
            Svg::Line(0.0, r),
            arc(r, 0.0),
            Svg::Close,
        ]
    } else {
        vec![
            Svg::Move(0.0, 0.0),
            Svg::Line(width, 0.0),
            Svg::Line(width, height),
            Svg::Line(0.0, height),
            Svg::Close,
        ]
    };
    Shape {
        path,
        width,
        height,
    }
}

fn ellipse(rx: f64, ry: f64) -> Shape {
    let arc = |x, y| Svg::Arc(rx, ry, 0.0, true, true, x, y);
    Shape {
        path: vec![
            Svg::Move(rx, 0.0),
            arc(rx, ry * 2.0),
            arc(rx, 0.0),
            Svg::Close,
        ],
        width: rx * 2.0,
        height: ry * 2.0,
    }
}

fn polygon_path(points: &[(f64, f64)], radius: f64) -> Vec<Svg> {
    if points.len() < 3 {
        return Vec::new();
    }
    if radius <= 0.0 {
        let mut path = vec![Svg::Move(points[0].0, points[0].1)];
        path.extend(points[1..].iter().map(|&(x, y)| Svg::Line(x, y)));
        path.push(Svg::Close);
        return path;
    }
    let n = points.len();
    let mut path = Vec::with_capacity(2 * n + 1);
    for i in 0..n {
        let cur = points[i];
        let prev = points[(i + n - 1) % n];
        let next = points[(i + 1) % n];
        let (dx1, dy1) = (prev.0 - cur.0, prev.1 - cur.1);
        let len1 = (dx1 * dx1 + dy1 * dy1).sqrt();
        let (dx2, dy2) = (next.0 - cur.0, next.1 - cur.1);
        let len2 = (dx2 * dx2 + dy2 * dy2).sqrt();
        let r = radius.min(len1.min(len2) / 2.0);
        let start = if len1 > 0.0 {
            (cur.0 + (dx1 / len1) * r, cur.1 + (dy1 / len1) * r)
        } else {
            cur
        };
        let end = if len2 > 0.0 {
            (cur.0 + (dx2 / len2) * r, cur.1 + (dy2 / len2) * r)
        } else {
            cur
        };
        path.push(if i == 0 {
            Svg::Move(start.0, start.1)
        } else {
            Svg::Line(start.0, start.1)
        });
        path.push(Svg::Quad(cur.0, cur.1, end.0, end.1));
    }
    path.push(Svg::Close);
    path
}

fn triangle(length: f64, direction: TriangleDirection, corner_radius: f64) -> Shape {
    let h = length * 3f64.sqrt() / 2.0;
    let (width, height, points) = match direction {
        TriangleDirection::Up => (length, h, [(length / 2.0, 0.0), (length, h), (0.0, h)]),
        TriangleDirection::Down => (length, h, [(0.0, 0.0), (length, 0.0), (length / 2.0, h)]),
        TriangleDirection::Left => (h, length, [(h, 0.0), (h, length), (0.0, length / 2.0)]),
        TriangleDirection::Right => (h, length, [(0.0, 0.0), (h, length / 2.0), (0.0, length)]),
    };
    Shape {
        path: polygon_path(&points, corner_radius),
        width,
        height,
    }
}

fn indices(count: f64) -> impl Iterator<Item = f64> {
    (0..).map(f64::from).take_while(move |&i| i < count)
}

fn star(points: f64, outer: f64, inner: f64, corner_radius: f64) -> Shape {
    let step = std::f64::consts::PI / points;
    let vertices: Vec<_> = indices(points * 2.0)
        .map(|i| {
            let radius = if i % 2.0 == 0.0 { outer } else { inner };
            let angle = i * step - std::f64::consts::PI / 2.0;
            (outer + radius * angle.cos(), outer + radius * angle.sin())
        })
        .collect();
    Shape {
        path: polygon_path(&vertices, corner_radius),
        width: outer * 2.0,
        height: outer * 2.0,
    }
}

fn regular_polygon(points: f64, radius: f64, corner_radius: f64) -> Shape {
    let step = std::f64::consts::PI * 2.0 / points;
    let vertices: Vec<_> = indices(points)
        .map(|i| {
            let angle = i * step - std::f64::consts::PI / 2.0;
            (radius + radius * angle.cos(), radius + radius * angle.sin())
        })
        .collect();
    Shape {
        path: polygon_path(&vertices, corner_radius),
        width: radius * 2.0,
        height: radius * 2.0,
    }
}

fn heart(height: f64) -> Shape {
    let width = height * 1.1;
    let bottom_x = (23.0 / 110.0) * width;
    let bottom_y = (69.0 / 100.0) * height;
    let bottom_left_y = (60.0 / 100.0) * height;
    let top_left = (13.0 / 100.0) * height;
    let top_width = (29.0 / 110.0) * width;
    let top_right_x = (15.0 / 110.0) * width;
    let inner_x = (5.0 / 110.0) * width;
    let inner_y = (7.0 / 100.0) * height;
    let depth = (17.0 / 100.0) * height;
    let path = vec![
        Svg::Move(width / 2.0, height),
        Svg::Cubic(
            width / 2.0 - bottom_x,
            bottom_y,
            0.0,
            bottom_left_y,
            0.0,
            height / 4.0,
        ),
        Svg::Cubic(
            0.0,
            top_left,
            width / 4.0 - top_width / 2.0,
            0.0,
            width / 4.0,
            0.0,
        ),
        Svg::Cubic(
            width / 4.0 + top_width / 2.0,
            0.0,
            width / 2.0 - inner_x,
            inner_y,
            width / 2.0,
            depth,
        ),
        Svg::Cubic(
            width / 2.0 + inner_x,
            inner_y,
            width / 2.0 + top_right_x,
            0.0,
            (width / 4.0) * 3.0,
            0.0,
        ),
        Svg::Cubic(
            (width / 4.0) * 3.0 + top_width / 2.0,
            0.0,
            width,
            top_left,
            width,
            height / 4.0,
        ),
        Svg::Cubic(
            width,
            bottom_left_y,
            width / 2.0 + bottom_x,
            bottom_y,
            width / 2.0,
            height,
        ),
        Svg::Close,
    ];
    Shape {
        path,
        width,
        height,
    }
}

fn bezier(vertices: &[MaskVertex], width: f64, height: f64, closed: bool) -> Vec<Svg> {
    let Some(first) = vertices.first() else {
        return Vec::new();
    };
    let at = |v: &MaskVertex| (v.position[0] * width, v.position[1] * height);
    let handle = |v: &MaskVertex, h: [f64; 2]| {
        (
            (v.position[0] + h[0]) * width,
            (v.position[1] + h[1]) * height,
        )
    };
    let (x, y) = at(first);
    let mut path = vec![Svg::Move(x, y)];
    let segs = if closed {
        vertices.len()
    } else {
        vertices.len().saturating_sub(1)
    };
    for k in 0..segs {
        let current = &vertices[k];
        let next = &vertices[(k + 1) % vertices.len()];
        let (x, y) = at(next);
        if current.out_handle == [0.0, 0.0] && next.in_handle == [0.0, 0.0] {
            path.push(Svg::Line(x, y));
            continue;
        }
        let (x1, y1) = handle(current, current.out_handle);
        let (x2, y2) = handle(next, next.in_handle);
        path.push(Svg::Cubic(x1, y1, x2, y2, x, y));
    }
    if closed {
        path.push(Svg::Close);
    }
    path
}

pub struct ShapeBox<'a> {
    pub shape: &'a MaskShapeKind,
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
    pub rotation: f64,
    pub corner_radius: f64,
    pub aspect_locked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeTransform {
    pub anchor_x: f64,
    pub anchor_y: f64,
    pub flip_h: bool,
    pub flip_v: bool,
}

impl ShapeTransform {
    pub fn centered(width: f64, height: f64) -> Self {
        Self {
            anchor_x: width / 2.0,
            anchor_y: height / 2.0,
            flip_h: false,
            flip_v: false,
        }
    }
}

fn svg_path_with_transform(b: &ShapeBox, closed: bool, transform: ShapeTransform) -> Vec<Svg> {
    let base = b.width.min(b.height);
    let r = b.corner_radius;
    let (shape, fills) = match b.shape {
        MaskShapeKind::Rectangle => (rect(b.width, b.height, r), true),
        MaskShapeKind::Ellipse => (ellipse(b.width / 2.0, b.height / 2.0), true),
        MaskShapeKind::Circle => (ellipse(base / 2.0, base / 2.0), false),
        MaskShapeKind::Triangle(direction) => (triangle(base, *direction, r), false),
        MaskShapeKind::Star {
            points,
            inner_radius,
        } => (
            star(*points, base / 2.0, base / 2.0 * inner_radius, r),
            false,
        ),
        MaskShapeKind::Polygon { points } => (regular_polygon(*points, base / 2.0, r), false),
        MaskShapeKind::Heart => (heart(base / 1.1), false),
        MaskShapeKind::Path(vertices) => (
            Shape {
                path: bezier(vertices, b.width, b.height, closed),
                width: b.width,
                height: b.height,
            },
            true,
        ),
    };
    let (left, top) = (b.left, b.top);
    let mut path: Vec<Svg> = if fills {
        shape
            .path
            .into_iter()
            .map(|c| c.map(|x, y| (x + left, y + top)))
            .collect()
    } else if b.aspect_locked {
        let ox = (b.width - shape.width) / 2.0;
        let oy = (b.height - shape.height) / 2.0;
        shape
            .path
            .into_iter()
            .map(|c| c.map(|x, y| (x + left + ox, y + top + oy)))
            .collect()
    } else {
        if shape.width <= 0.0 || shape.height <= 0.0 {
            return Vec::new();
        }
        let (sx, sy) = (b.width / shape.width, b.height / shape.height);
        shape
            .path
            .into_iter()
            .map(|c| match c.map(|x, y| (x * sx + left, y * sy + top)) {
                Svg::Arc(rx, ry, turn, large, sweep, x, y) => {
                    Svg::Arc(rx * sx, ry * sy, turn, large, sweep, x, y)
                }
                other => other,
            })
            .collect()
    };
    if b.rotation != 0.0 || transform.flip_h || transform.flip_v {
        let (cx, cy) = (left + transform.anchor_x, top + transform.anchor_y);
        let (sx, sy) = (
            if transform.flip_h { -1.0 } else { 1.0 },
            if transform.flip_v { -1.0 } else { 1.0 },
        );
        let reflected = transform.flip_h != transform.flip_v;
        let (sin, cos) = b.rotation.to_radians().sin_cos();
        let xform = |x: f64, y: f64| {
            let (dx, dy) = ((x - cx) * sx, (y - cy) * sy);
            (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos)
        };
        path = path
            .into_iter()
            .map(|c| match c.map(xform) {
                Svg::Arc(rx, ry, axis, large, sweep, x, y) => {
                    let flipped_axis = if reflected { -axis } else { axis };
                    Svg::Arc(
                        rx,
                        ry,
                        (flipped_axis + b.rotation) % 360.0,
                        large,
                        if reflected { !sweep } else { sweep },
                        x,
                        y,
                    )
                }
                other => other,
            })
            .collect();
    }
    path
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verb {
    Move([f32; 2]),
    Line([f32; 2]),
    Quad([f32; 2], [f32; 2]),
    Conic([f32; 2], [f32; 2], f32),
    Cubic([f32; 2], [f32; 2], [f32; 2]),
    Close,
}

fn snap(v: f32) -> f32 {
    if v.abs() <= 1.0 / 4096.0 { 0.0 } else { v }
}

fn sin_cos(degrees: f32) -> (f32, f32) {
    let radians = degrees * (std::f32::consts::PI / 180.0);
    (snap(radians.sin()), snap(radians.cos()))
}

#[allow(clippy::too_many_arguments)]
fn arc_to(
    from: [f32; 2],
    rx: f32,
    ry: f32,
    angle: f32,
    large: bool,
    sweep: bool,
    x: f32,
    y: f32,
) -> Vec<Verb> {
    if rx == 0.0 || ry == 0.0 || from == [x, y] {
        return vec![Verb::Line([x, y])];
    }
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    let mid = [(from[0] - x) * 0.5, (from[1] - y) * 0.5];
    let (s, c) = sin_cos(-angle);
    let tm = [c * mid[0] - s * mid[1], s * mid[0] + c * mid[1]];
    let scale = tm[0] * tm[0] / (rx * rx) + tm[1] * tm[1] / (ry * ry);
    if scale > 1.0 {
        let s = scale.sqrt();
        rx *= s;
        ry *= s;
    }
    let (irx, iry) = (1.0 / rx, 1.0 / ry);
    let m = [irx * c, irx * -s, iry * s, iry * c];
    let unit = |p: [f32; 2]| [m[0] * p[0] + m[1] * p[1], m[2] * p[0] + m[3] * p[1]];
    let (mut u0, mut u1) = (unit(from), unit([x, y]));
    let mut delta = [u1[0] - u0[0], u1[1] - u0[1]];
    let d = delta[0] * delta[0] + delta[1] * delta[1];
    let mut factor = (1.0 / d - 0.25).max(0.0).sqrt();
    if !sweep != large {
        factor = -factor;
    }
    delta = [delta[0] * factor, delta[1] * factor];
    let mut centre = [(u0[0] + u1[0]) * 0.5, (u0[1] + u1[1]) * 0.5];
    centre = [centre[0] - delta[1], centre[1] + delta[0]];
    u0 = [u0[0] - centre[0], u0[1] - centre[1]];
    u1 = [u1[0] - centre[0], u1[1] - centre[1]];
    let theta1 = u0[1].atan2(u0[0]);
    let theta2 = u1[1].atan2(u1[0]);
    let two_pi = std::f32::consts::PI * 2.0;
    let mut arc = theta2 - theta1;
    if arc < 0.0 && sweep {
        arc += two_pi;
    } else if arc > 0.0 && !sweep {
        arc -= two_pi;
    }
    if arc.abs() < std::f32::consts::PI / (1000.0 * 1000.0) {
        return vec![Verb::Line([x, y])];
    }
    let (s, c) = sin_cos(angle);
    let m = [c * rx, -s * ry, s * rx, c * ry];
    let back = |p: [f32; 2]| [m[0] * p[0] + m[1] * p[1], m[2] * p[0] + m[3] * p[1]];
    let segments = (arc / (two_pi / 3.0)).abs().ceil() as u32;
    let width = arc / segments as f32;
    let t = (0.5 * width).tan();
    if !t.is_finite() {
        return Vec::new();
    }
    let w = (0.5 + width.cos() * 0.5).sqrt();
    let whole = |v: f32| v == v.floor();
    let integers = (std::f32::consts::FRAC_PI_2 - width.abs()).abs() <= 1.0 / 4096.0
        && whole(rx)
        && whole(ry)
        && whole(x)
        && whole(y);
    let mut out = Vec::with_capacity(segments as usize);
    let mut start = theta1;
    for _ in 0..segments {
        let end = start + width;
        let (sin_end, cos_end) = (snap(end.sin()), snap(end.cos()));
        let p1 = [cos_end + centre[0], sin_end + centre[1]];
        let p0 = [p1[0] + t * sin_end, p1[1] - t * cos_end];
        let (mut q0, mut q1) = (back(p0), back(p1));
        if integers {
            q0 = q0.map(f32::round);
            q1 = q1.map(f32::round);
        }
        out.push(Verb::Conic(q0, q1, w));
        start = end;
    }
    if let Some(Verb::Conic(_, end, _)) = out.last_mut() {
        *end = [x, y];
    }
    out
}

pub fn mask_path(b: &ShapeBox) -> Vec<Verb> {
    mask_path_with_transform(b, ShapeTransform::centered(b.width, b.height))
}

pub fn mask_path_with_transform(b: &ShapeBox, transform: ShapeTransform) -> Vec<Verb> {
    verbs_with_transform(b, true, transform)
}

fn verbs_with_transform(b: &ShapeBox, closed: bool, transform: ShapeTransform) -> Vec<Verb> {
    let f = |v: f64| v as f32;
    let mut out = Vec::new();
    let mut last = [0.0f32; 2];
    let mut start = [0.0f32; 2];
    for command in svg_path_with_transform(b, closed, transform) {
        match command {
            Svg::Move(x, y) => {
                last = [f(x), f(y)];
                start = last;
                out.push(Verb::Move(last));
            }
            Svg::Line(x, y) => {
                last = [f(x), f(y)];
                out.push(Verb::Line(last));
            }
            Svg::Quad(x1, y1, x, y) => {
                last = [f(x), f(y)];
                out.push(Verb::Quad([f(x1), f(y1)], last));
            }
            Svg::Cubic(x1, y1, x2, y2, x, y) => {
                last = [f(x), f(y)];
                out.push(Verb::Cubic([f(x1), f(y1)], [f(x2), f(y2)], last));
            }
            Svg::Arc(rx, ry, angle, large, sweep, x, y) => {
                out.extend(arc_to(
                    last,
                    f(rx),
                    f(ry),
                    f(angle),
                    large,
                    sweep,
                    f(x),
                    f(y),
                ));
                last = [f(x), f(y)];
            }
            Svg::Close => {
                last = start;
                out.push(Verb::Close);
            }
        }
    }
    out
}

fn conic_to_quads(
    p0: [f32; 2],
    p1: [f32; 2],
    p2: [f32; 2],
    w: f32,
    depth: u32,
    out: &mut Vec<editor_types::text::PathVerb>,
) {
    if depth == 0 || (w - 1.0).abs() < 1e-5 {
        out.push(editor_types::text::PathVerb::Quad(p1, p2));
        return;
    }
    let inv = 1.0 / (1.0 + w);
    let q0 = [(p0[0] + w * p1[0]) * inv, (p0[1] + w * p1[1]) * inv];
    let q1 = [(p2[0] + w * p1[0]) * inv, (p2[1] + w * p1[1]) * inv];
    let mid = [(q0[0] + q1[0]) * 0.5, (q0[1] + q1[1]) * 0.5];
    let next_w = ((1.0 + w) * 0.5).sqrt();
    conic_to_quads(p0, q0, mid, next_w, depth - 1, out);
    conic_to_quads(mid, q1, p2, next_w, depth - 1, out);
}

pub fn shape_verbs(b: &ShapeBox, closed: bool) -> Vec<editor_types::text::PathVerb> {
    shape_verbs_with_transform(b, closed, ShapeTransform::centered(b.width, b.height))
}

pub fn shape_verbs_with_transform(
    b: &ShapeBox,
    closed: bool,
    transform: ShapeTransform,
) -> Vec<editor_types::text::PathVerb> {
    use editor_types::text::PathVerb;
    let mut out = Vec::new();
    let mut last = [0.0f32; 2];
    let mut start = [0.0f32; 2];
    for verb in verbs_with_transform(b, closed, transform) {
        match verb {
            Verb::Move(p) => {
                last = p;
                start = p;
                out.push(PathVerb::Move(p));
            }
            Verb::Line(p) => {
                last = p;
                out.push(PathVerb::Line(p));
            }
            Verb::Quad(c, p) => {
                last = p;
                out.push(PathVerb::Quad(c, p));
            }
            Verb::Cubic(c1, c2, p) => {
                last = p;
                out.push(PathVerb::Cubic(c1, c2, p));
            }
            Verb::Conic(c, p, w) => {
                conic_to_quads(last, c, p, w, 3, &mut out);
                last = p;
            }
            Verb::Close => {
                last = start;
                out.push(PathVerb::Close);
            }
        }
    }
    out
}

/// Generate separate `PathVerb` lists for multiple shapes sharing a transform (e.g. operands
/// feeding a Merge Paths boolean operator).
pub fn multi_shape_verbs_with_transform(
    boxes: &[(&ShapeBox<'_>, bool)],
    transform: ShapeTransform,
) -> Vec<Vec<editor_types::text::PathVerb>> {
    boxes
        .iter()
        .map(|(b, closed)| shape_verbs_with_transform(b, *closed, transform))
        .filter(|verbs| !verbs.is_empty())
        .collect()
}

pub fn as_rect(path: &[Verb]) -> Option<[f32; 4]> {
    let mut points = Vec::new();
    for (k, verb) in path.iter().enumerate() {
        match *verb {
            Verb::Move(p) if k == 0 => points.push(p),
            Verb::Line(p) if k > 0 => points.push(p),
            Verb::Close if k + 1 == path.len() => {}
            _ => return None,
        }
    }
    if points.last() == points.first() {
        points.pop();
    }
    points.dedup();
    let mut changed = true;
    while changed && points.len() > 4 {
        changed = false;
        for k in 0..points.len() {
            let n = points.len();
            let (a, b, c) = (points[(k + n - 1) % n], points[k], points[(k + 1) % n]);
            if (a[0] == b[0] && b[0] == c[0]) || (a[1] == b[1] && b[1] == c[1]) {
                points.remove(k);
                changed = true;
                break;
            }
        }
    }
    if points.len() != 4 {
        return None;
    }
    let axis = |a: [f32; 2], b: [f32; 2]| (a[0] == b[0]) != (a[1] == b[1]);
    if !(0..4).all(|k| axis(points[k], points[(k + 1) % 4])) {
        return None;
    }
    let horizontal = |k: usize| points[k][1] == points[(k + 1) % 4][1];
    if horizontal(0) == horizontal(1)
        || horizontal(1) == horizontal(2)
        || horizontal(2) == horizontal(3)
    {
        return None;
    }
    let xs = points.iter().map(|p| p[0]);
    let ys = points.iter().map(|p| p[1]);
    Some([
        xs.clone().fold(f32::MAX, f32::min),
        ys.clone().fold(f32::MAX, f32::min),
        xs.fold(f32::MIN, f32::max),
        ys.fold(f32::MIN, f32::max),
    ])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tessellation {
    Standard,
    Fixed(u32),
}

const MAX_CHORDS: f64 = 1024.0;

fn wang_quad(p: [[f64; 2]; 3]) -> f64 {
    let v = [
        p[0][0] - 2.0 * p[1][0] + p[2][0],
        p[0][1] - 2.0 * p[1][1] + p[2][1],
    ];
    (v[0].hypot(v[1])).sqrt()
}

fn wang_cubic(p: [[f64; 2]; 4]) -> f64 {
    let v = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (a[0] - 2.0 * b[0] + c[0]).hypot(a[1] - 2.0 * b[1] + c[1])
    };
    (3.0 * v(p[0], p[1], p[2]).max(v(p[1], p[2], p[3]))).sqrt()
}

fn wang_conic(p: [[f64; 2]; 3], w: f64) -> f64 {
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for q in p {
        lo = [lo[0].min(q[0]), lo[1].min(q[1])];
        hi = [hi[0].max(q[0]), hi[1].max(q[1])];
    }
    let centre = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    let rel = p.map(|q| [q[0] - centre[0], q[1] - centre[1]]);
    let max_len = rel.iter().map(|q| q[0].hypot(q[1])).fold(0.0, f64::max);
    let dp = [
        -2.0 * w * rel[1][0] + rel[0][0] + rel[2][0],
        -2.0 * w * rel[1][1] + rel[0][1] + rel[2][1],
    ];
    let numer = dp[0].hypot(dp[1]) * 4.0 + (max_len * 4.0 - 1.0).max(0.0) * (2.0 - 2.0 * w).abs();
    (numer / (4.0 * w.min(1.0))).sqrt()
}

#[derive(Clone, Copy, Debug)]
enum Curve {
    Quad([[f64; 2]; 3]),
    Conic([[f64; 2]; 3], f64),
    Cubic([[f64; 2]; 4]),
}

impl Curve {
    fn wang(&self) -> f64 {
        match *self {
            Curve::Quad(p) => wang_quad(p),
            Curve::Conic(p, w) => wang_conic(p, w),
            Curve::Cubic(p) => wang_cubic(p),
        }
    }

    fn at(&self, t: f64) -> [f64; 2] {
        let u = 1.0 - t;
        match *self {
            Curve::Quad(p) => {
                let (a, b, c) = (u * u, 2.0 * u * t, t * t);
                [0, 1].map(|k| a * p[0][k] + b * p[1][k] + c * p[2][k])
            }
            Curve::Conic(p, w) => {
                let (a, b, c) = (u * u, 2.0 * w * u * t, t * t);
                let d = a + b + c;
                [0, 1].map(|k| (a * p[0][k] + b * p[1][k] + c * p[2][k]) / d)
            }
            Curve::Cubic(p) => {
                let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                [0, 1].map(|k| a * p[0][k] + b * p[1][k] + c * p[2][k] + d * p[3][k])
            }
        }
    }
}

fn tessellate(curve: Curve, tessellation: Tessellation, out: &mut Vec<[f32; 2]>) {
    let n = match tessellation {
        Tessellation::Fixed(n) => n,
        Tessellation::Standard => (curve.wang() * 2.0).ceil().clamp(1.0, MAX_CHORDS) as u32,
    };
    out.extend((1..=n).map(|k| curve.at(f64::from(k) / f64::from(n)).map(|v| v as f32)));
}

pub fn flatten(path: &[Verb], tessellation: Tessellation) -> Vec<Vec<[f32; 2]>> {
    let d = |p: [f32; 2]| [f64::from(p[0]), f64::from(p[1])];
    let mut contours = Vec::new();
    let mut contour: Vec<[f32; 2]> = Vec::new();
    let mut last = [0.0f32; 2];
    let mut start = [0.0f32; 2];
    for verb in path {
        match *verb {
            Verb::Move(p) => {
                if contour.len() > 1 {
                    contours.push(std::mem::take(&mut contour));
                }
                contour.clear();
                contour.push(p);
                (last, start) = (p, p);
            }
            Verb::Line(p) => {
                contour.push(p);
                last = p;
            }
            Verb::Quad(p1, p2) => {
                tessellate(
                    Curve::Quad([d(last), d(p1), d(p2)]),
                    tessellation,
                    &mut contour,
                );
                last = p2;
            }
            Verb::Conic(p1, p2, w) => {
                tessellate(
                    Curve::Conic([d(last), d(p1), d(p2)], f64::from(w)),
                    tessellation,
                    &mut contour,
                );
                last = p2;
            }
            Verb::Cubic(p1, p2, p3) => {
                tessellate(
                    Curve::Cubic([d(last), d(p1), d(p2), d(p3)]),
                    tessellation,
                    &mut contour,
                );
                last = p3;
            }
            Verb::Close => last = start,
        }
    }
    if contour.len() > 1 {
        contours.push(contour);
    }
    for c in &mut contours {
        if c.len() > 1 && c.first() == c.last() {
            c.pop();
        }
    }
    contours.retain(|c| c.len() > 1);
    contours
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(shape: &MaskShapeKind, rotation: f64) -> ShapeBox<'_> {
        ShapeBox {
            shape,
            left: 160.0 + 0.3 - 60.0,
            top: 90.0 + 0.2 - 50.0,
            width: 120.0,
            height: 100.0,
            rotation,
            corner_radius: 0.0,
            aspect_locked: true,
        }
    }

    #[test]
    fn rectangles_are_found_where_skia_finds_them() {
        let rect = MaskShapeKind::Rectangle;
        assert_eq!(
            as_rect(&mask_path(&boxed(&rect, 0.0))),
            Some([100.3, 40.2, 220.3, 140.2])
        );
        assert!(as_rect(&mask_path(&boxed(&rect, 90.0))).is_some());
        assert!(as_rect(&mask_path(&boxed(&rect, 10.0))).is_none());
        let square = MaskShapeKind::Polygon { points: 4.0 };
        assert!(as_rect(&mask_path(&boxed(&square, 45.0))).is_some());
        assert!(as_rect(&mask_path(&boxed(&square, 0.0))).is_none());
        let mut b = boxed(&rect, 0.0);
        b.corner_radius = 12.0;
        assert!(as_rect(&mask_path(&b)).is_none());
    }

    #[test]
    fn arcs_become_conics_as_skia_builds_them() {
        let circle = MaskShapeKind::Circle;
        let path = mask_path(&boxed(&circle, 0.0));
        let conics: Vec<_> = path
            .iter()
            .filter_map(|v| match v {
                Verb::Conic(p1, p2, w) => Some((*p1, *p2, *w)),
                _ => None,
            })
            .collect();
        let model = [
            ([210.317_28, 40.182_728], [210.317_28, 90.2], 0.706_984_7),
            ([210.317_28, 140.217_27], [160.3, 140.2], 0.706_984_7),
            ([110.282_745, 140.217_25], [110.282_745, 90.2], 0.706_984_7),
            ([110.282_745, 40.182_73], [160.3, 40.2], 0.706_984_7),
        ];
        assert_eq!(conics.len(), 4);
        for ((p1, p2, w), (m1, m2, mw)) in conics.iter().zip(model) {
            let near =
                |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 2e-5 && (a[1] - b[1]).abs() < 2e-5;
            assert!(
                near(*p1, m1) && near(*p2, m2) && (w - mw).abs() < 1e-6,
                "{conics:?}"
            );
        }
    }

    #[test]
    fn a_circle_s_chords_stay_within_a_sixteenth_of_a_pixel() {
        for side in [20.0, 100.0, 400.0, 1200.0, 4000.0] {
            let circle = MaskShapeKind::Circle;
            let b = ShapeBox {
                shape: &circle,
                left: 0.3,
                top: 0.2,
                width: side,
                height: side,
                rotation: 0.0,
                corner_radius: 0.0,
                aspect_locked: true,
            };
            let ring = &flatten(&mask_path(&b), Tessellation::Standard)[0];
            let (cx, cy, r) = (0.3 + side / 2.0, 0.2 + side / 2.0, side / 2.0);
            let mut worst = 0.0f64;
            for (i, p) in ring.iter().enumerate() {
                let q = ring[(i + 1) % ring.len()];
                let m = [
                    (f64::from(p[0]) + f64::from(q[0])) / 2.0,
                    (f64::from(p[1]) + f64::from(q[1])) / 2.0,
                ];
                worst = worst.max(r - (m[0] - cx).hypot(m[1] - cy));
            }
            assert!(worst < 1.0 / 16.0 + side * 1e-6, "side {side}: {worst}");
        }
    }

    #[test]
    fn empty_and_flat_paths_cover_nothing() {
        let none = MaskShapeKind::Path(Vec::new());
        assert!(flatten(&mask_path(&boxed(&none, 0.0)), Tessellation::Standard).is_empty());
        let few = MaskShapeKind::Polygon { points: 2.0 };
        assert!(mask_path(&boxed(&few, 0.0)).is_empty());
    }

    #[test]
    fn xform3_zero_dimension_never_produces_nan() {
        let shapes = [
            MaskShapeKind::Rectangle,
            MaskShapeKind::Circle,
            MaskShapeKind::Ellipse,
            MaskShapeKind::Triangle(TriangleDirection::Up),
            MaskShapeKind::Star {
                points: 5.0,
                inner_radius: 0.5,
            },
            MaskShapeKind::Polygon { points: 6.0 },
            MaskShapeKind::Heart,
        ];
        for shape in &shapes {
            for aspect_locked in [false, true] {
                for (w, h) in [(0.0, 100.0), (100.0, 0.0), (0.0, 0.0)] {
                    let b = ShapeBox {
                        shape,
                        left: 10.0,
                        top: 20.0,
                        width: w,
                        height: h,
                        rotation: 30.0,
                        corner_radius: 12.0,
                        aspect_locked,
                    };
                    for v in mask_path(&b) {
                        let finite = match v {
                            Verb::Move(p) | Verb::Line(p) => p[0].is_finite() && p[1].is_finite(),
                            Verb::Quad(a, b) => {
                                a[0].is_finite()
                                    && a[1].is_finite()
                                    && b[0].is_finite()
                                    && b[1].is_finite()
                            }
                            Verb::Conic(a, b, w) => {
                                a[0].is_finite()
                                    && a[1].is_finite()
                                    && b[0].is_finite()
                                    && b[1].is_finite()
                                    && w.is_finite()
                            }
                            Verb::Cubic(a, b, c) => {
                                a[0].is_finite()
                                    && a[1].is_finite()
                                    && b[0].is_finite()
                                    && b[1].is_finite()
                                    && c[0].is_finite()
                                    && c[1].is_finite()
                            }
                            Verb::Close => true,
                        };
                        assert!(
                            finite,
                            "non-finite verb {v:?} for {shape:?} ({w}x{h}, locked={aspect_locked})"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn xform3_mask_path_with_transform_honors_anchor_and_flip() {
        let rect = MaskShapeKind::Rectangle;
        let b = ShapeBox {
            shape: &rect,
            left: 50.0,
            top: 80.0,
            width: 100.0,
            height: 40.0,
            rotation: 90.0,
            corner_radius: 0.0,
            aspect_locked: false,
        };
        let path = mask_path_with_transform(
            &b,
            ShapeTransform {
                anchor_x: 0.0,
                anchor_y: 0.0,
                flip_h: false,
                flip_v: false,
            },
        );
        assert_eq!(as_rect(&path), Some([10.0, 80.0, 50.0, 180.0]));

        // Flipping a rounded rect horizontally must flip arc sweep so corners stay convex inside the box
        let mut rbox = b;
        rbox.rotation = 0.0;
        rbox.corner_radius = 10.0;
        let flipped = mask_path_with_transform(
            &rbox,
            ShapeTransform {
                anchor_x: 50.0,
                anchor_y: 20.0,
                flip_h: true,
                flip_v: false,
            },
        );
        let ring = &flatten(&flipped, Tessellation::Standard)[0];
        for p in ring {
            assert!(
                p[0] >= 49.9 && p[0] <= 150.1 && p[1] >= 79.9 && p[1] <= 120.1,
                "flipped rounded rect point out of bounds: {p:?}"
            );
        }
        // Corner midpoint at (50+10*(1-cos45), 80+10*(1-sin45)) ~ (52.93, 82.93) should be outside inward concave arc
        assert!(
            ring.iter().any(|p| p[0] < 54.0 && p[1] < 84.0),
            "flipped rounded rect top-left corner must bow outward"
        );
    }
}
