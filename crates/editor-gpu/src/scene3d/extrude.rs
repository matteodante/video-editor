//! Watertight 3D extrusion of 2D vector shapes and glyph outlines (`PathVerb` / polygon rings):
//! contour cleaning, nesting hierarchy (outer shells + holes), visible-vertex hole bridging,
//! ear-clipping triangulation, front/back caps, miter-safe bevel profiles (`None`, `Angular`,
//! `Concave`, `Convex`), and side walls with outward-facing unit normals and UV coordinates.

use editor_types::scene3d::{ExtrusionBevelStyle, ExtrusionSettings};
use editor_types::text::PathVerb;
use glam::{Vec2, Vec3};
use std::collections::HashMap;
use std::ops::Range;

/// 48-byte GPU PBR vertex shared by extruded 3D text/shapes, glTF 2.0 / GLB models, and lit quads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PbrVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

impl PbrVertex {
    pub const STRIDE: u64 = 48;

    pub const ATTRIBUTES: [wgpu::VertexAttribute; 4] = [
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 0,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 12,
            shader_location: 1,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset: 24,
            shader_location: 2,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 32,
            shader_location: 3,
        },
    ];

    pub fn vertex_buffer_layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: Self::STRIDE,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &Self::ATTRIBUTES,
        }
    }

    pub fn shadow_vertex_buffer_layout() -> wgpu::VertexBufferLayout<'static> {
        static SHADOW_ATTRS: [wgpu::VertexAttribute; 1] = [wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 0,
        }];
        wgpu::VertexBufferLayout {
            array_stride: Self::STRIDE,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &SHADOW_ATTRS,
        }
    }

    pub fn pack_slice(vertices: &[Self]) -> Vec<u8> {
        let mut out = Vec::with_capacity(vertices.len() * Self::STRIDE as usize);
        for v in vertices {
            for f in v.position {
                out.extend_from_slice(&f.to_le_bytes());
            }
            for f in v.normal {
                out.extend_from_slice(&f.to_le_bytes());
            }
            for f in v.uv {
                out.extend_from_slice(&f.to_le_bytes());
            }
            for f in v.color {
                out.extend_from_slice(&f.to_le_bytes());
            }
        }
        out
    }
}

/// Extruded 3D solid mesh grouped into front/back cap, bevel rim, and side wall index ranges
/// so each face group renders with its own [`editor_types::scene3d::ExtrusionMaterial`] while
/// shadow passes draw `0..indices.len()` in one call.
#[derive(Clone, Debug, Default)]
pub struct ExtrudedMesh {
    pub vertices: Vec<PbrVertex>,
    pub indices: Vec<u32>,
    pub front_range: Range<u32>,
    pub bevel_range: Range<u32>,
    pub side_range: Range<u32>,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
}

impl ExtrudedMesh {
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }
}

/// Flattens 2D vector [`PathVerb`] outlines (from `editor-text` / `skrifa` glyphs or shapes)
/// into closed 2D polygon rings using adaptive de Casteljau subdivision.
pub fn flatten_path_verbs(verbs: &[PathVerb], flatness: f32) -> Vec<Vec<[f32; 2]>> {
    let tol = flatness.max(0.05);
    let mut contours: Vec<Vec<[f32; 2]>> = Vec::new();
    let mut current: Vec<[f32; 2]> = Vec::new();
    let mut pen = Vec2::ZERO;
    let mut start = Vec2::ZERO;

    let flush = |cur: &mut Vec<[f32; 2]>, out: &mut Vec<Vec<[f32; 2]>>| {
        if cur.len() >= 3 {
            out.push(std::mem::take(cur));
        } else {
            cur.clear();
        }
    };

    for &verb in verbs {
        match verb {
            PathVerb::Move(p) => {
                flush(&mut current, &mut contours);
                pen = Vec2::from_array(p);
                start = pen;
                current.push(p);
            }
            PathVerb::Line(p) => {
                let target = Vec2::from_array(p);
                if (target - pen).length_squared() > 1e-8 {
                    current.push(p);
                    pen = target;
                }
            }
            PathVerb::Quad(c, p) => {
                let p0 = pen;
                let p1 = Vec2::from_array(c);
                let p2 = Vec2::from_array(p);
                flatten_quad(p0, p1, p2, tol, 0, &mut current);
                pen = p2;
            }
            PathVerb::Cubic(c1, c2, p) => {
                let p0 = pen;
                let p1 = Vec2::from_array(c1);
                let p2 = Vec2::from_array(c2);
                let p3 = Vec2::from_array(p);
                flatten_cubic(p0, p1, p2, p3, tol, 0, &mut current);
                pen = p3;
            }
            PathVerb::Close => {
                if (start - pen).length_squared() > 1e-8 {
                    pen = start;
                }
                flush(&mut current, &mut contours);
            }
        }
    }
    flush(&mut current, &mut contours);
    contours
}

fn flatten_quad(p0: Vec2, p1: Vec2, p2: Vec2, tol: f32, depth: u32, out: &mut Vec<[f32; 2]>) {
    let mid_chord = (p0 + p2) * 0.5;
    let err = (p1 - mid_chord).length();
    if err <= tol || depth >= 10 {
        out.push(p2.to_array());
        return;
    }
    let q0 = (p0 + p1) * 0.5;
    let q1 = (p1 + p2) * 0.5;
    let r = (q0 + q1) * 0.5;
    flatten_quad(p0, q0, r, tol, depth + 1, out);
    flatten_quad(r, q1, p2, tol, depth + 1, out);
}

fn flatten_cubic(
    p0: Vec2,
    p1: Vec2,
    p2: Vec2,
    p3: Vec2,
    tol: f32,
    depth: u32,
    out: &mut Vec<[f32; 2]>,
) {
    let d1 = point_segment_dist(p1, p0, p3);
    let d2 = point_segment_dist(p2, p0, p3);
    if d1.max(d2) <= tol || depth >= 10 {
        out.push(p3.to_array());
        return;
    }
    let q0 = (p0 + p1) * 0.5;
    let q1 = (p1 + p2) * 0.5;
    let q2 = (p2 + p3) * 0.5;
    let r0 = (q0 + q1) * 0.5;
    let r1 = (q1 + q2) * 0.5;
    let s = (r0 + r1) * 0.5;
    flatten_cubic(p0, q0, r0, s, tol, depth + 1, out);
    flatten_cubic(s, r1, q2, p3, tol, depth + 1, out);
}

fn point_segment_dist(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let len_sq = ab.length_squared();
    if len_sq <= 1e-10 {
        return (p - a).length();
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    (p - (a + ab * t)).length()
}

/// Signed shoelace area in composition Y-down 2D coordinates (`+X` right, `+Y` down).
/// Positive area means CW on screen (outward 2D normal along edge `p[i] -> p[i+1]` is `(dy, -dx)`).
fn signed_area(ring: &[Vec2]) -> f64 {
    let n = ring.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0f64;
    for i in 0..n {
        let a = ring[i];
        let b = ring[(i + 1) % n];
        sum += f64::from(a.x) * f64::from(b.y) - f64::from(b.x) * f64::from(a.y);
    }
    0.5 * sum
}

fn clean_ring(raw: &[[f32; 2]]) -> Option<Vec<Vec2>> {
    let mut pts: Vec<Vec2> = Vec::with_capacity(raw.len());
    for &p in raw {
        if !p[0].is_finite() || !p[1].is_finite() {
            continue;
        }
        let v = Vec2::from_array(p);
        if pts
            .last()
            .is_none_or(|prev| (*prev - v).length_squared() > 1e-6)
        {
            pts.push(v);
        }
    }
    while pts.len() >= 2 && (pts[0] - pts[pts.len() - 1]).length_squared() <= 1e-6 {
        pts.pop();
    }
    // Remove collinear consecutive vertices that would cause zero-length edges or degenerate ears.
    let mut changed = true;
    while changed && pts.len() >= 3 {
        changed = false;
        let n = pts.len();
        for i in 0..n {
            let prev = pts[(i + n - 1) % n];
            let cur = pts[i];
            let next = pts[(i + 1) % n];
            let e1 = cur - prev;
            let e2 = next - cur;
            let cross = e1.x * e2.y - e1.y * e2.x;
            let dot = e1.dot(e2);
            if cross.abs() <= 1e-5 * e1.length() * e2.length() && dot >= 0.0 {
                pts.remove(i);
                changed = true;
                break;
            }
        }
    }
    if pts.len() < 3 || signed_area(&pts).abs() < 1e-3 {
        return None;
    }
    Some(pts)
}

fn point_in_ring(p: Vec2, ring: &[Vec2]) -> bool {
    let mut inside = false;
    let n = ring.len();
    for i in 0..n {
        let a = ring[i];
        let b = ring[(i + 1) % n];
        let cond = (a.y > p.y) != (b.y > p.y);
        if cond {
            let x_int = a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y);
            if p.x < x_int {
                inside = !inside;
            }
        }
    }
    inside
}

struct ShellWithHoles {
    outer: Vec<Vec2>,
    holes: Vec<Vec<Vec2>>,
}

/// Groups cleaned contours into outer shells (positive signed area) and their immediate holes
/// (negative signed area) using even-odd containment depth.
fn classify_shells_and_holes(raw_contours: &[Vec<[f32; 2]>]) -> Vec<ShellWithHoles> {
    let cleaned: Vec<Vec<Vec2>> = raw_contours.iter().filter_map(|c| clean_ring(c)).collect();
    if cleaned.is_empty() {
        return Vec::new();
    }

    let areas: Vec<f64> = cleaned.iter().map(|r| signed_area(r).abs()).collect();
    let mut parent: Vec<Option<usize>> = vec![None; cleaned.len()];
    let mut depth: Vec<usize> = vec![0; cleaned.len()];

    for i in 0..cleaned.len() {
        let sample = cleaned[i][0];
        let mut enclosing: Vec<usize> = Vec::new();
        for j in 0..cleaned.len() {
            if i != j && areas[j] > areas[i] && point_in_ring(sample, &cleaned[j]) {
                enclosing.push(j);
            }
        }
        depth[i] = enclosing.len();
        // Immediate parent is the smallest-area enclosing contour.
        parent[i] = enclosing
            .into_iter()
            .min_by(|&a, &b| areas[a].total_cmp(&areas[b]));
    }

    let mut shell_map: HashMap<usize, usize> = HashMap::new();
    let mut shells: Vec<ShellWithHoles> = Vec::new();

    for i in 0..cleaned.len() {
        if depth[i].is_multiple_of(2) {
            let mut outer = cleaned[i].clone();
            if signed_area(&outer) < 0.0 {
                outer.reverse();
            }
            shell_map.insert(i, shells.len());
            shells.push(ShellWithHoles {
                outer,
                holes: Vec::new(),
            });
        }
    }

    for i in 0..cleaned.len() {
        if !depth[i].is_multiple_of(2)
            && let Some(p) = parent[i]
            && let Some(&shell_idx) = shell_map.get(&p)
        {
            let mut hole = cleaned[i].clone();
            if signed_area(&hole) > 0.0 {
                hole.reverse();
            }
            shells[shell_idx].holes.push(hole);
        }
    }

    shells
}

/// Computes an inward-inset copy of `ring` (positive `inset` shrinks outer shells and expands holes,
/// i.e. moves along the inward normal `-n_out` = `(-dy, dx)` for positive-area outer rings and
/// `(+dy, -dx)` for negative-area holes, which is `(-dy, dx)` in BOTH cases because the hole has
/// reversed winding!).
fn inset_ring(ring: &[Vec2], inset: f32) -> Vec<Vec2> {
    if inset.abs() <= 1e-6 || ring.len() < 3 {
        return ring.to_vec();
    }
    let n = ring.len();
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let prev = ring[(i + n - 1) % n];
        let cur = ring[i];
        let next = ring[(i + 1) % n];
        let e1 = (cur - prev).normalize_or_zero();
        let e2 = (next - cur).normalize_or_zero();
        // Outward normal for positive-area Y-down ring is (e.y, -e.x); inward is (-e.y, e.x).
        let n1 = Vec2::new(-e1.y, e1.x);
        let n2 = Vec2::new(-e2.y, e2.x);
        let bis = n1 + n2;
        let bis_len = bis.length();
        let offset = if bis_len > 1e-4 {
            let dir = bis / bis_len;
            let cos_half = dir.dot(n1).max(0.35);
            let miter = (inset / cos_half).min(inset * 2.0);
            dir * miter
        } else {
            n1 * inset
        };
        out.push(cur + offset);
    }
    out
}

/// Returns the largest safe bevel inset in `[0, max_inset]` that keeps all rings simple and
/// non-inverted relative to their original winding.
fn safe_bevel_inset(outer: &[Vec2], holes: &[Vec<Vec2>], requested_inset: f32) -> f32 {
    if requested_inset <= 1e-5 {
        return 0.0;
    }
    let orig_outer_area = signed_area(outer);
    let mut scale = 1.0f32;
    for _ in 0..8 {
        let candidate = requested_inset * scale;
        let test_outer = inset_ring(outer, candidate);
        let outer_ok =
            signed_area(&test_outer) > orig_outer_area * 0.12 && !ring_self_intersects(&test_outer);
        let holes_ok = holes.iter().all(|h| {
            let th = inset_ring(h, candidate);
            signed_area(&th) < -1e-3
                && !ring_self_intersects(&th)
                && th.iter().all(|&p| point_in_ring(p, &test_outer))
        });
        if outer_ok && holes_ok {
            return candidate;
        }
        scale *= 0.5;
    }
    0.0
}

fn ring_self_intersects(ring: &[Vec2]) -> bool {
    let n = ring.len();
    if n < 4 {
        return false;
    }
    for i in 0..n {
        let a1 = ring[i];
        let a2 = ring[(i + 1) % n];
        for j in (i + 2)..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            let b1 = ring[j];
            let b2 = ring[(j + 1) % n];
            if segments_strictly_intersect(a1, a2, b1, b2) {
                return true;
            }
        }
    }
    false
}

fn cross2(a: Vec2, b: Vec2, c: Vec2) -> f32 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

fn segments_strictly_intersect(a1: Vec2, a2: Vec2, b1: Vec2, b2: Vec2) -> bool {
    let d1 = cross2(a1, a2, b1);
    let d2 = cross2(a1, a2, b2);
    let d3 = cross2(b1, b2, a1);
    let d4 = cross2(b1, b2, a2);
    ((d1 > 1e-6 && d2 < -1e-6) || (d1 < -1e-6 && d2 > 1e-6))
        && ((d3 > 1e-6 && d4 < -1e-6) || (d3 < -1e-6 && d4 > 1e-6))
}

fn point_in_triangle_2d(p: Vec2, a: Vec2, b: Vec2, c: Vec2) -> bool {
    // In Y-down positive-area orientation, interior points have cross >= 0 on all 3 edges.
    let c1 = cross2(a, b, p);
    let c2 = cross2(b, c, p);
    let c3 = cross2(c, a, p);
    c1 >= -1e-6 && c2 >= -1e-6 && c3 >= -1e-6
}

/// Bridges all holes into the outer ring using rightmost-hole-vertex horizontal ray visibility,
/// returning a flat list of `(point, vertex_index)` suitable for ear-clipping while preserving
/// exact original vertex indices so bridged edges match oppositely and remain 100% watertight.
fn bridge_holes(outer: &[Vec2], holes: &[Vec<Vec2>]) -> (Vec<Vec2>, Vec<usize>) {
    let mut all_pts: Vec<Vec2> =
        Vec::with_capacity(outer.len() + holes.iter().map(Vec::len).sum::<usize>());
    all_pts.extend_from_slice(outer);

    let mut poly: Vec<usize> = (0..outer.len()).collect();

    // Sort holes by descending maximum X (ties broken by ascending Y) so each bridge only
    // crosses already-bridged outer walls.
    let mut hole_order: Vec<(usize, usize, f32, f32)> = holes
        .iter()
        .enumerate()
        .filter_map(|(hi, h)| {
            let (vi, pt) = h.iter().enumerate().max_by(|a, b| {
                a.1.x
                    .total_cmp(&b.1.x)
                    .then_with(|| b.1.y.total_cmp(&a.1.y))
            })?;
            Some((hi, vi, pt.x, pt.y))
        })
        .collect();
    hole_order.sort_by(|a, b| b.2.total_cmp(&a.2).then_with(|| a.3.total_cmp(&b.3)));

    for (hi, max_vi, _, _) in hole_order {
        let hole = &holes[hi];
        let base_idx = all_pts.len();
        all_pts.extend_from_slice(hole);

        let m = hole[max_vi];
        let bridge_outer_pos = find_visible_outer_vertex(&all_pts, &poly, m);

        // Splice hole into `poly` at `bridge_outer_pos`:
        // `... outer[b] -> hole[max_vi] -> ... -> hole[max_vi] -> outer[b] ...`
        let outer_vid = poly[bridge_outer_pos];
        let hole_len = hole.len();
        let mut insert_seq: Vec<usize> = Vec::with_capacity(hole_len + 2);
        for k in 0..hole_len {
            insert_seq.push(base_idx + (max_vi + k) % hole_len);
        }
        insert_seq.push(base_idx + max_vi);
        insert_seq.push(outer_vid);

        poly.splice((bridge_outer_pos + 1)..(bridge_outer_pos + 1), insert_seq);
    }

    (all_pts, poly)
}

/// Returns true if the ray `v -> target` points strictly into the local interior sector of the
/// polygon at vertex `v` (`prev -> v -> next` in Y-down positive-area orientation).
fn is_in_vertex_cone(prev: Vec2, v: Vec2, next: Vec2, target: Vec2) -> bool {
    let is_convex = cross2(prev, v, next) >= 0.0;
    if is_convex {
        cross2(prev, v, target) >= -1e-5 && cross2(v, next, target) >= -1e-5
    } else {
        !(cross2(next, v, target) > 1e-5 && cross2(v, prev, target) > 1e-5)
    }
}

fn segment_clear_of_poly(all_pts: &[Vec2], poly: &[usize], m: Vec2, target_pos: usize) -> bool {
    let target_vid = poly[target_pos];
    let target = all_pts[target_vid];
    let n = poly.len();
    for i in 0..n {
        let ia = poly[i];
        let ib = poly[(i + 1) % n];
        if ia == target_vid || ib == target_vid {
            continue;
        }
        let a = all_pts[ia];
        let b = all_pts[ib];
        if segments_strictly_intersect(m, target, a, b) {
            return false;
        }
    }
    true
}

fn find_visible_outer_vertex(all_pts: &[Vec2], poly: &[usize], m: Vec2) -> usize {
    let n = poly.len();
    // Cast horizontal ray +X from `m` to find the nearest intersecting edge of `poly`.
    let mut best_x = f32::INFINITY;
    let mut best_edge_start = 0usize;
    let mut hit_vertex: Option<usize> = None;

    for i in 0..n {
        let a = all_pts[poly[i]];
        let b = all_pts[poly[(i + 1) % n]];
        if (a.y - m.y).abs() <= 1e-6 && a.x >= m.x && a.x < best_x {
            let prev = all_pts[poly[(i + n - 1) % n]];
            if is_in_vertex_cone(prev, a, b, m) {
                best_x = a.x;
                hit_vertex = Some(i);
                best_edge_start = i;
                continue;
            }
        }
        let crosses = (a.y <= m.y && b.y > m.y) || (b.y <= m.y && a.y > m.y);
        if !crosses {
            continue;
        }
        let t = (m.y - a.y) / (b.y - a.y);
        let ix = a.x + t * (b.x - a.x);
        if ix >= m.x - 1e-6 && ix < best_x {
            best_x = ix;
            hit_vertex = None;
            best_edge_start = i;
        }
    }

    if let Some(v) = hit_vertex {
        return v;
    }

    let i0 = best_edge_start;
    let i1 = (best_edge_start + 1) % n;
    let a0 = all_pts[poly[i0]];
    let a1 = all_pts[poly[i1]];
    let p_pos = if (a0.x - a1.x).abs() <= 1e-4 {
        if (a0.y - m.y).abs() <= (a1.y - m.y).abs() {
            i0
        } else {
            i1
        }
    } else if a0.x > a1.x {
        i0
    } else {
        i1
    };
    let p = all_pts[poly[p_pos]];
    let i_pt = Vec2::new(best_x, m.y);

    // Search for any reflex/blocking vertex inside triangle (m, i_pt, p); pick minimum angle to +X
    // whose occurrence in `poly` faces `m` and has an unobstructed line of sight.
    let mut chosen = p_pos;
    let mut best_metric = f32::INFINITY;
    for k in 0..n {
        let v = all_pts[poly[k]];
        let prev = all_pts[poly[(k + n - 1) % n]];
        let next = all_pts[poly[(k + 1) % n]];
        if !is_in_vertex_cone(prev, v, next, m) {
            continue;
        }
        if v.x < m.x - 1e-6 {
            continue;
        }
        let is_p = poly[k] == poly[p_pos];
        let in_tri = is_p
            || if cross2(m, i_pt, p) >= 0.0 {
                point_in_triangle_2d(v, m, i_pt, p)
            } else {
                point_in_triangle_2d(v, m, p, i_pt)
            };
        if !in_tri {
            continue;
        }
        if !segment_clear_of_poly(all_pts, poly, m, k) {
            continue;
        }
        let d = v - m;
        let dist = d.length();
        if dist <= 1e-6 {
            continue;
        }
        let tan_abs = d.y.abs() / d.x.max(1e-6);
        let metric = tan_abs + dist * 1e-6;
        if metric < best_metric {
            best_metric = metric;
            chosen = k;
        }
    }

    // Fallback: pick nearest visible vertex in `poly` whose interior cone faces `m`.
    if !segment_clear_of_poly(all_pts, poly, m, chosen) {
        let mut best_dist = f32::INFINITY;
        for k in 0..n {
            let v = all_pts[poly[k]];
            let prev = all_pts[poly[(k + n - 1) % n]];
            let next = all_pts[poly[(k + 1) % n]];
            let d2 = (v - m).length_squared();
            if d2 > 1e-6
                && d2 < best_dist
                && is_in_vertex_cone(prev, v, next, m)
                && segment_clear_of_poly(all_pts, poly, m, k)
            {
                best_dist = d2;
                chosen = k;
            }
        }
    }
    chosen
}

/// Triangulates a bridged polygon (`poly` indexing into `pts`, Y-down positive-area orientation)
/// into CCW triangles `(a, b, c)` where `cross2(pts[a], pts[b], pts[c]) >= 0`.
fn ear_clip(pts: &[Vec2], mut poly: Vec<usize>) -> Vec<[usize; 3]> {
    let mut tris = Vec::with_capacity(poly.len().saturating_sub(2));
    let mut guard = poly.len() * poly.len() + 64;

    while poly.len() > 3 && guard > 0 {
        guard -= 1;
        let n = poly.len();
        let mut clipped = false;

        // First drop zero-area/backtrack spikes created by degenerate vertices.
        for i in 0..n {
            let prev = poly[(i + n - 1) % n];
            let cur = poly[i];
            let next = poly[(i + 1) % n];
            if prev == next || cur == prev || cur == next {
                poly.remove(i);
                clipped = true;
                break;
            }
        }
        if clipped {
            continue;
        }

        // Standard strict ear search.
        for i in 0..n {
            let ia = poly[(i + n - 1) % n];
            let ib = poly[i];
            let ic = poly[(i + 1) % n];
            let (a, b, c) = (pts[ia], pts[ib], pts[ic]);
            let area2 = cross2(a, b, c);
            if area2 <= 1e-6 {
                continue;
            }
            let mut has_interior = false;
            for &iv in &poly {
                if iv == ia || iv == ib || iv == ic {
                    continue;
                }
                let p = pts[iv];
                // Skip vertices coincident with triangle corners (from hole bridges).
                if (p - a).length_squared() <= 1e-8
                    || (p - b).length_squared() <= 1e-8
                    || (p - c).length_squared() <= 1e-8
                {
                    continue;
                }
                if point_in_triangle_2d(p, a, b, c) {
                    has_interior = true;
                    break;
                }
            }
            if !has_interior {
                tris.push([ia, ib, ic]);
                poly.remove(i);
                clipped = true;
                break;
            }
        }

        // Relaxed fallback for nearly-collinear vertices so the loop always terminates cleanly.
        if !clipped {
            let mut best_i = None;
            let mut best_area = -f32::INFINITY;
            for i in 0..n {
                let ia = poly[(i + n - 1) % n];
                let ib = poly[i];
                let ic = poly[(i + 1) % n];
                let area2 = cross2(pts[ia], pts[ib], pts[ic]);
                if area2 > best_area {
                    best_area = area2;
                    best_i = Some(i);
                }
            }
            if let Some(i) = best_i {
                let ia = poly[(i + n - 1) % n];
                let ib = poly[i];
                let ic = poly[(i + 1) % n];
                if best_area > 1e-7 {
                    tris.push([ia, ib, ic]);
                }
                poly.remove(i);
            } else {
                break;
            }
        }
    }

    if poly.len() == 3 {
        let (ia, ib, ic) = (poly[0], poly[1], poly[2]);
        if cross2(pts[ia], pts[ib], pts[ic]).abs() > 1e-7 {
            if cross2(pts[ia], pts[ib], pts[ic]) > 0.0 {
                tris.push([ia, ib, ic]);
            } else {
                tris.push([ia, ic, ib]);
            }
        }
    }

    tris
}

/// Builds the `(inset_fraction, z_offset)` profile stations from front face (`z = z_front`)
/// to back face (`z = z_back`).
fn build_profile_stations(
    depth: f32,
    bevel_style: ExtrusionBevelStyle,
    bevel_depth: f32,
    bevel_segments: u32,
) -> Vec<(f32, f32, bool)> {
    // Returns `(radial_inset_factor in [0, 1], z_pos, is_bevel_segment_after_this_station)`
    let half_d = (depth * 0.5).max(0.05);
    let z_front = -half_d;
    let z_back = half_d;

    if bevel_style == ExtrusionBevelStyle::None || bevel_depth <= 1e-4 {
        return vec![(0.0, z_front, false), (0.0, z_back, false)];
    }

    let bz = bevel_depth.min(half_d * 0.45);
    let segs = match bevel_style {
        ExtrusionBevelStyle::Angular => 1usize,
        ExtrusionBevelStyle::Concave | ExtrusionBevelStyle::Convex => {
            (bevel_segments as usize).clamp(2, 16)
        }
        ExtrusionBevelStyle::None => 0,
    };

    let sample_curve = |t: f32| -> (f32, f32) {
        // t=0 -> front cap edge (full inset = 1.0, z_step = 0.0)
        // t=1 -> side wall edge (zero inset = 0.0, z_step = 1.0)
        match bevel_style {
            ExtrusionBevelStyle::Angular => (1.0 - t, t),
            ExtrusionBevelStyle::Convex => {
                let theta = t * std::f32::consts::FRAC_PI_2;
                (1.0 - theta.sin(), 1.0 - theta.cos())
            }
            ExtrusionBevelStyle::Concave => {
                let theta = t * std::f32::consts::FRAC_PI_2;
                (theta.cos(), theta.sin())
            }
            ExtrusionBevelStyle::None => (0.0, t),
        }
    };

    let mut stations = Vec::with_capacity(segs * 2 + 2);
    // Front bevel: t = 0..=1
    for s in 0..=segs {
        let t = s as f32 / segs as f32;
        let (inset_f, z_f) = sample_curve(t);
        let is_bevel = s < segs;
        stations.push((inset_f, z_front + bz * z_f, is_bevel));
    }
    // Back bevel: mirrored from side wall (t=1) back to back cap (t=0)
    for s in 0..=segs {
        let t = 1.0 - (s as f32 / segs as f32);
        let (inset_f, z_f) = sample_curve(t);
        let is_bevel = s < segs;
        stations.push((inset_f, z_back - bz * z_f, is_bevel));
    }
    stations
}

/// Extrudes closed 2D contours (centered around `center_2d`, typically `(width/2, height/2)` so the
/// mesh sits at local 3D origin `(0, 0, 0)`) into a watertight [`ExtrudedMesh`].
pub fn extrude_contours(
    raw_contours: &[Vec<[f32; 2]>],
    center_2d: [f32; 2],
    settings: &ExtrusionSettings,
) -> ExtrudedMesh {
    let centered: Vec<Vec<[f32; 2]>> = raw_contours
        .iter()
        .map(|ring| {
            ring.iter()
                .map(|p| [p[0] - center_2d[0], p[1] - center_2d[1]])
                .collect()
        })
        .collect();

    let shells = classify_shells_and_holes(&centered);
    if shells.is_empty() {
        return ExtrudedMesh::default();
    }

    let depth = (settings.depth as f32).max(0.5);
    let requested_bevel = if settings.bevel_style == ExtrusionBevelStyle::None {
        0.0
    } else {
        (settings.bevel_depth as f32).max(0.0)
    };

    // Compute overall 2D bounding box for normalized planar UV mapping.
    let mut min_xy = Vec2::splat(f32::INFINITY);
    let mut max_xy = Vec2::splat(f32::NEG_INFINITY);
    for shell in &shells {
        for &p in &shell.outer {
            min_xy = min_xy.min(p);
            max_xy = max_xy.max(p);
        }
    }
    let span_xy = (max_xy - min_xy).max(Vec2::splat(1e-4));
    let uv_of =
        |p: Vec2| -> [f32; 2] { [(p.x - min_xy.x) / span_xy.x, (p.y - min_xy.y) / span_xy.y] };

    let mut vertices: Vec<PbrVertex> = Vec::new();
    let mut front_indices: Vec<u32> = Vec::new();
    let mut bevel_indices: Vec<u32> = Vec::new();
    let mut side_indices: Vec<u32> = Vec::new();

    for shell in &shells {
        let safe_inset = safe_bevel_inset(&shell.outer, &shell.holes, requested_bevel);
        let eff_style = if safe_inset > 1e-4 {
            settings.bevel_style
        } else {
            ExtrusionBevelStyle::None
        };
        let stations =
            build_profile_stations(depth, eff_style, safe_inset, settings.bevel_segments);

        let cap_inset = stations.first().map_or(0.0, |s| s.0) * safe_inset;
        let z_front = stations.first().map_or(-depth * 0.5, |s| s.1);
        let z_back = stations.last().map_or(depth * 0.5, |s| s.1);

        let cap_outer = inset_ring(&shell.outer, cap_inset);
        let cap_holes: Vec<Vec<Vec2>> = shell
            .holes
            .iter()
            .map(|h| inset_ring(h, cap_inset))
            .collect();

        // 1. Triangulate cap polygon (with bridged holes).
        let (cap_pts, bridged) = bridge_holes(&cap_outer, &cap_holes);
        let cap_tris = ear_clip(&cap_pts, bridged);
        if cap_tris.is_empty() {
            continue;
        }

        // Front cap (z = z_front, outward normal = (0, 0, -1), reversed winding (a, c, b)).
        let front_base = vertices.len() as u32;
        for &p in &cap_pts {
            vertices.push(PbrVertex {
                position: [p.x, p.y, z_front],
                normal: [0.0, 0.0, -1.0],
                uv: uv_of(p),
                color: [1.0, 1.0, 1.0, 1.0],
            });
        }
        for &[ia, ib, ic] in &cap_tris {
            front_indices.push(front_base + ia as u32);
            front_indices.push(front_base + ic as u32);
            front_indices.push(front_base + ib as u32);
        }

        // Back cap (z = z_back, outward normal = (0, 0, +1), forward winding (a, b, c)).
        let back_base = vertices.len() as u32;
        for &p in &cap_pts {
            vertices.push(PbrVertex {
                position: [p.x, p.y, z_back],
                normal: [0.0, 0.0, 1.0],
                uv: uv_of(p),
                color: [1.0, 1.0, 1.0, 1.0],
            });
        }
        for &[ia, ib, ic] in &cap_tris {
            front_indices.push(back_base + ia as u32);
            front_indices.push(back_base + ib as u32);
            front_indices.push(back_base + ic as u32);
        }

        // 2. Extrude side + bevel rings for the outer shell AND every inner hole.
        let all_rings: Vec<&[Vec2]> = std::iter::once(shell.outer.as_slice())
            .chain(shell.holes.iter().map(Vec::as_slice))
            .collect();

        for ring in all_rings {
            let n = ring.len();
            // Precompute all station rings along the profile.
            let ring_levels: Vec<(Vec<Vec2>, f32)> = stations
                .iter()
                .map(|&(inset_f, z, _)| (inset_ring(ring, inset_f * safe_inset), z))
                .collect();

            // Compute perimeter for V/U tiling along the extruded wall.
            let mut cum_u = vec![0.0f32; n + 1];
            for i in 0..n {
                let len = (ring[(i + 1) % n] - ring[i]).length();
                cum_u[i + 1] = cum_u[i] + len;
            }
            let total_perim = cum_u[n].max(1.0);

            for st in 0..(stations.len() - 1) {
                let (ref r0, z0) = ring_levels[st];
                let (ref r1, z1) = ring_levels[st + 1];
                let is_bevel = stations[st].2;
                let target_indices = if is_bevel {
                    &mut bevel_indices
                } else {
                    &mut side_indices
                };
                let v0_coord = (z0 - z_front) / depth.max(1e-4);
                let v1_coord = (z1 - z_front) / depth.max(1e-4);

                for i in 0..n {
                    let j = (i + 1) % n;
                    let a0 = Vec3::new(r0[i].x, r0[i].y, z0);
                    let a1 = Vec3::new(r0[j].x, r0[j].y, z0);
                    let b1 = Vec3::new(r1[j].x, r1[j].y, z1);
                    let b0 = Vec3::new(r1[i].x, r1[i].y, z1);

                    // Skip zero-thickness degenerate bands while keeping the strip connected.
                    let e_h = a1 - a0;
                    let e_v = b0 - a0;
                    let face_n = e_h.cross(e_v);
                    if face_n.length_squared() <= 1e-12 {
                        continue;
                    }
                    let normal = face_n.normalize().to_array();
                    let u0 = cum_u[i] / total_perim;
                    let u1 = cum_u[i + 1] / total_perim;

                    let base = vertices.len() as u32;
                    vertices.push(PbrVertex {
                        position: a0.to_array(),
                        normal,
                        uv: [u0, v0_coord],
                        color: [1.0, 1.0, 1.0, 1.0],
                    });
                    vertices.push(PbrVertex {
                        position: a1.to_array(),
                        normal,
                        uv: [u1, v0_coord],
                        color: [1.0, 1.0, 1.0, 1.0],
                    });
                    vertices.push(PbrVertex {
                        position: b1.to_array(),
                        normal,
                        uv: [u1, v1_coord],
                        color: [1.0, 1.0, 1.0, 1.0],
                    });
                    vertices.push(PbrVertex {
                        position: b0.to_array(),
                        normal,
                        uv: [u0, v1_coord],
                        color: [1.0, 1.0, 1.0, 1.0],
                    });

                    // Two triangles with outward normal `(a1 - a0) x (b1 - a0)` matching cap boundary edges.
                    target_indices.push(base);
                    target_indices.push(base + 1);
                    target_indices.push(base + 2);
                    target_indices.push(base);
                    target_indices.push(base + 2);
                    target_indices.push(base + 3);
                }
            }
        }
    }

    let front_start = 0u32;
    let front_end = front_indices.len() as u32;
    let bevel_start = front_end;
    let bevel_end = bevel_start + bevel_indices.len() as u32;
    let side_start = bevel_end;
    let side_end = side_start + side_indices.len() as u32;

    let mut indices = Vec::with_capacity(side_end as usize);
    indices.extend(front_indices);
    indices.extend(bevel_indices);
    indices.extend(side_indices);

    let (bounds_min, bounds_max) = compute_bounds(&vertices);

    ExtrudedMesh {
        vertices,
        indices,
        front_range: front_start..front_end,
        bevel_range: bevel_start..bevel_end,
        side_range: side_start..side_end,
        bounds_min,
        bounds_max,
    }
}

/// Computes the axis-aligned bounding box of a vertex slice.
pub fn compute_bounds(vertices: &[PbrVertex]) -> ([f32; 3], [f32; 3]) {
    if vertices.is_empty() {
        return ([0.0; 3], [0.0; 3]);
    }
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    for v in vertices {
        let p = Vec3::from_array(v.position);
        lo = lo.min(p);
        hi = hi.max(p);
    }
    (lo.to_array(), hi.to_array())
}

/// Verifies that a triangle mesh is strictly watertight (every geometric edge shared by exactly
/// 2 triangles with opposite directed half-edges, zero NaN/non-finite attributes, unit normals,
/// and zero degenerate triangles).
pub fn verify_watertight(vertices: &[PbrVertex], indices: &[u32]) -> Result<(), String> {
    if indices.is_empty() || !indices.len().is_multiple_of(3) {
        return Err(format!(
            "invalid index count {}: must be non-empty multiple of 3",
            indices.len()
        ));
    }

    // Validate vertex attributes and weld positions at 1e-3 quantization for manifold edge checking.
    let mut pos_to_id: HashMap<(i64, i64, i64), u32> = HashMap::new();
    let mut welded_ids: Vec<u32> = Vec::with_capacity(vertices.len());
    let mut next_id = 0u32;

    for (vi, v) in vertices.iter().enumerate() {
        if !v.position.iter().all(|x| x.is_finite())
            || !v.normal.iter().all(|x| x.is_finite())
            || !v.uv.iter().all(|x| x.is_finite())
            || !v.color.iter().all(|x| x.is_finite())
        {
            return Err(format!("vertex {vi} contains non-finite value: {v:?}"));
        }
        let n_len = Vec3::from_array(v.normal).length();
        if (n_len - 1.0).abs() > 1e-2 {
            return Err(format!(
                "vertex {vi} normal {:?} is not unit length (len={n_len})",
                v.normal
            ));
        }
        let key = (
            (f64::from(v.position[0]) * 1000.0).round() as i64,
            (f64::from(v.position[1]) * 1000.0).round() as i64,
            (f64::from(v.position[2]) * 1000.0).round() as i64,
        );
        let wid = *pos_to_id.entry(key).or_insert_with(|| {
            let id = next_id;
            next_id += 1;
            id
        });
        welded_ids.push(wid);
    }

    let mut half_edges: HashMap<(u32, u32), usize> = HashMap::new();
    for (ti, tri) in indices.as_chunks::<3>().0.iter().enumerate() {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if i0 >= vertices.len() || i1 >= vertices.len() || i2 >= vertices.len() {
            return Err(format!("triangle {ti} index out of bounds: {tri:?}"));
        }
        let p0 = Vec3::from_array(vertices[i0].position);
        let p1 = Vec3::from_array(vertices[i1].position);
        let p2 = Vec3::from_array(vertices[i2].position);
        let area2 = (p1 - p0).cross(p2 - p0).length();
        if !area2.is_finite() || area2 <= 1e-8 {
            return Err(format!(
                "triangle {ti} is degenerate (area2={area2}): {p0:?}, {p1:?}, {p2:?}"
            ));
        }
        let (w0, w1, w2) = (welded_ids[i0], welded_ids[i1], welded_ids[i2]);
        if w0 == w1 || w1 == w2 || w2 == w0 {
            return Err(format!(
                "triangle {ti} collapses welded vertices ({w0}, {w1}, {w2})"
            ));
        }
        for edge in [(w0, w1), (w1, w2), (w2, w0)] {
            *half_edges.entry(edge).or_insert(0) += 1;
        }
    }

    for (&(a, b), &count) in &half_edges {
        if count != 1 {
            return Err(format!(
                "non-manifold directed half-edge ({a} -> {b}) appears {count} times (expected 1)"
            ));
        }
        let opp = half_edges.get(&(b, a)).copied().unwrap_or(0);
        if opp != 1 {
            return Err(format!(
                "open or mismatched winding on edge ({a} -> {b}): opposite ({b} -> {a}) count={opp}"
            ));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect_ring(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<[f32; 2]> {
        vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
    }

    #[test]
    fn extruded_rectangle_is_watertight_across_all_bevel_styles() {
        let contours = vec![rect_ring(0.0, 0.0, 200.0, 100.0)];
        for style in ExtrusionBevelStyle::ALL {
            let settings = ExtrusionSettings {
                depth: 48.0,
                bevel_style: style,
                bevel_depth: 6.0,
                bevel_segments: 4,
                ..ExtrusionSettings::default()
            };
            let mesh = extrude_contours(&contours, [100.0, 50.0], &settings);
            assert!(
                !mesh.is_empty(),
                "extruded rectangle should produce triangles for {style:?}"
            );
            verify_watertight(&mesh.vertices, &mesh.indices)
                .unwrap_or_else(|e| panic!("bevel {style:?} not watertight: {e}"));
            if style != ExtrusionBevelStyle::None {
                assert!(
                    !mesh.bevel_range.is_empty(),
                    "bevel {style:?} must emit bevel submesh triangles"
                );
            }
        }
    }

    #[test]
    fn extruded_glyph_with_single_and_double_holes_is_watertight() {
        // Letter 'O' (outer square with inner square hole).
        let letter_o = vec![
            rect_ring(0.0, 0.0, 120.0, 140.0),
            rect_ring(30.0, 30.0, 90.0, 110.0),
        ];
        for style in ExtrusionBevelStyle::ALL {
            let settings = ExtrusionSettings {
                depth: 36.0,
                bevel_style: style,
                bevel_depth: 4.0,
                bevel_segments: 3,
                ..ExtrusionSettings::default()
            };
            let mesh = extrude_contours(&letter_o, [60.0, 70.0], &settings);
            verify_watertight(&mesh.vertices, &mesh.indices)
                .unwrap_or_else(|e| panic!("letter O with {style:?} not watertight: {e}"));
        }

        // Letter 'B' (outer contour with TWO separate interior holes).
        let letter_b = vec![
            rect_ring(0.0, 0.0, 120.0, 160.0),
            rect_ring(25.0, 20.0, 95.0, 65.0),
            rect_ring(25.0, 95.0, 95.0, 140.0),
        ];
        let mesh_b = extrude_contours(
            &letter_b,
            [60.0, 80.0],
            &ExtrusionSettings {
                depth: 30.0,
                bevel_style: ExtrusionBevelStyle::Convex,
                bevel_depth: 3.0,
                bevel_segments: 4,
                ..ExtrusionSettings::default()
            },
        );
        verify_watertight(&mesh_b.vertices, &mesh_b.indices)
            .expect("double-hole letter B must be strictly watertight");
    }

    #[test]
    fn extruded_concave_l_shape_and_curved_path_verbs_are_watertight() {
        // Concave L-shape.
        let l_shape = vec![vec![
            [0.0, 0.0],
            [40.0, 0.0],
            [40.0, 100.0],
            [110.0, 100.0],
            [110.0, 140.0],
            [0.0, 140.0],
        ]];
        let mesh_l = extrude_contours(
            &l_shape,
            [55.0, 70.0],
            &ExtrusionSettings {
                depth: 40.0,
                bevel_style: ExtrusionBevelStyle::Concave,
                bevel_depth: 4.0,
                bevel_segments: 4,
                ..ExtrusionSettings::default()
            },
        );
        verify_watertight(&mesh_l.vertices, &mesh_l.indices)
            .expect("concave L-shape must be watertight");

        // Curved glyph-like PathVerb loop (Move + Cubic + Quad + Close).
        let verbs = vec![
            PathVerb::Move([50.0, 0.0]),
            PathVerb::Cubic([100.0, 0.0], [100.0, 100.0], [50.0, 100.0]),
            PathVerb::Quad([0.0, 100.0], [0.0, 50.0]),
            PathVerb::Quad([0.0, 0.0], [50.0, 0.0]),
            PathVerb::Close,
        ];
        let flattened = flatten_path_verbs(&verbs, 0.5);
        assert_eq!(flattened.len(), 1);
        let mesh_curved = extrude_contours(
            &flattened,
            [50.0, 50.0],
            &ExtrusionSettings {
                depth: 32.0,
                bevel_style: ExtrusionBevelStyle::Angular,
                bevel_depth: 3.0,
                bevel_segments: 1,
                ..ExtrusionSettings::default()
            },
        );
        verify_watertight(&mesh_curved.vertices, &mesh_curved.indices)
            .expect("curved PathVerb contour must be watertight");
    }
}
