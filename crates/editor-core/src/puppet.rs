//! Puppet Pin mesh triangulation, ARAP 2D skinning, Mesh Warp, Bezier Warp, and Liquify models.
//!
//! Pure CPU geometry and linear-algebra solvers with zero external non-permissive dependencies
//! and strict NaN/Inf guards. Consumed by `editor-gpu` warp renderers and `editor-engine`'s
//! `render_graph::warp` pass.

use editor_types::property::PropertyValue;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};

// ---------------------------------------------------------------------------
// Puppet Mesh & Constrained Alpha-Silhouette Delaunay Triangulation
// ---------------------------------------------------------------------------

/// Configuration for extracting a 2D triangle mesh from a layer's alpha silhouette.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PuppetMeshConfig {
    /// Morphological outward expansion in pixels applied to the alpha silhouette before meshing.
    pub expansion_px: f32,
    /// Mesh resolution density (`2..=64`): higher values produce finer triangles.
    pub density: u32,
    /// Alpha threshold in `[0.0, 1.0]` classifying foreground silhouette pixels.
    pub alpha_threshold: f32,
}

impl Default for PuppetMeshConfig {
    fn default() -> Self {
        Self {
            expansion_px: 2.0,
            density: 12,
            alpha_threshold: 0.1,
        }
    }
}

/// One vertex of a rest-pose Puppet triangle mesh.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PuppetVertex {
    /// Rest-pose coordinates in layer pixel space `[0, width] x [0, height]`.
    pub rest_pos: [f32; 2],
    /// Normalized texture coordinates in `[0, 1] x [0, 1]`.
    pub uv: [f32; 2],
    /// True if this vertex lies on the extracted alpha-silhouette boundary.
    pub is_boundary: bool,
}

/// Watertight, counter-clockwise 2D triangle mesh covering an alpha silhouette.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PuppetMesh {
    pub width: u32,
    pub height: u32,
    pub vertices: Vec<PuppetVertex>,
    pub triangles: Vec<[u32; 3]>,
}

impl PuppetMesh {
    /// Constructs a regular triangulated grid mesh (`cols * rows * 2` triangles) over `width x height`.
    pub fn from_grid(width: u32, height: u32, cols: u32, rows: u32) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        let c = cols.max(1);
        let r = rows.max(1);
        let mut vertices = Vec::with_capacity(((c + 1) * (r + 1)) as usize);
        for row in 0..=r {
            let v = (row as f32) / (r as f32);
            let y = v * (h as f32);
            for col in 0..=c {
                let u = (col as f32) / (c as f32);
                let x = u * (w as f32);
                let is_boundary = row == 0 || row == r || col == 0 || col == c;
                vertices.push(PuppetVertex {
                    rest_pos: [x, y],
                    uv: [u, v],
                    is_boundary,
                });
            }
        }
        let stride = c + 1;
        let mut triangles = Vec::with_capacity((c * r * 2) as usize);
        for row in 0..r {
            for col in 0..c {
                let i00 = row * stride + col;
                let i10 = i00 + 1;
                let i01 = i00 + stride;
                let i11 = i01 + 1;
                // CCW in screen/math coordinates (signed_area2 > 0)
                triangles.push([i00, i10, i11]);
                triangles.push([i00, i11, i01]);
            }
        }
        Self {
            width: w,
            height: h,
            vertices,
            triangles,
        }
    }

    /// Twice the signed area of triangle `tri` in rest coordinates (`> 0` for CCW).
    pub fn triangle_signed_area2(&self, tri: [u32; 3]) -> f64 {
        let (Some(a), Some(b), Some(c)) = (
            self.vertices.get(tri[0] as usize),
            self.vertices.get(tri[1] as usize),
            self.vertices.get(tri[2] as usize),
        ) else {
            return 0.0;
        };
        orient2d(
            [f64::from(a.rest_pos[0]), f64::from(a.rest_pos[1])],
            [f64::from(b.rest_pos[0]), f64::from(b.rest_pos[1])],
            [f64::from(c.rest_pos[0]), f64::from(c.rest_pos[1])],
        )
    }

    /// Verifies that every triangle has strictly positive area, indices are in bounds,
    /// and every undirected edge is shared by 1 (boundary) or 2 (interior, opposite orientation) triangles.
    pub fn is_watertight_manifold(&self) -> bool {
        if self.vertices.is_empty() || self.triangles.is_empty() {
            return false;
        }
        let n = self.vertices.len();
        let mut directed: HashMap<(u32, u32), usize> = HashMap::new();
        let mut undirected: HashMap<(u32, u32), usize> = HashMap::new();
        for &tri in &self.triangles {
            if tri[0] as usize >= n || tri[1] as usize >= n || tri[2] as usize >= n {
                return false;
            }
            if tri[0] == tri[1] || tri[1] == tri[2] || tri[2] == tri[0] {
                return false;
            }
            if self.triangle_signed_area2(tri) <= 1e-9 {
                return false;
            }
            let edges = [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])];
            for (u, v) in edges {
                let d = directed.entry((u, v)).or_insert(0);
                *d += 1;
                if *d > 1 {
                    return false;
                }
                let key = if u < v { (u, v) } else { (v, u) };
                let c = undirected.entry(key).or_insert(0);
                *c += 1;
                if *c > 2 {
                    return false;
                }
            }
        }
        // Every edge shared by 2 triangles must appear once in each direction.
        for (&(u, v), &count) in &undirected {
            if count == 2
                && (directed.get(&(u, v)).copied().unwrap_or(0) != 1
                    || directed.get(&(v, u)).copied().unwrap_or(0) != 1)
            {
                return false;
            }
        }
        true
    }

    /// Axis-aligned bounding box `([min_x, min_y], [max_x, max_y])` in rest pixel coordinates.
    pub fn bounds(&self) -> ([f32; 2], [f32; 2]) {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for v in &self.vertices {
            min_x = min_x.min(v.rest_pos[0]);
            min_y = min_y.min(v.rest_pos[1]);
            max_x = max_x.max(v.rest_pos[0]);
            max_y = max_y.max(v.rest_pos[1]);
        }
        if !min_x.is_finite() {
            return ([0.0, 0.0], [0.0, 0.0]);
        }
        ([min_x, min_y], [max_x, max_y])
    }
}

/// Extracts an alpha-silhouette boundary and builds a watertight constrained Delaunay triangle mesh
/// from an RGBA8 pixel buffer (`4 * width * height` bytes).
pub fn triangulate_rgba_silhouette(
    rgba: &[u8],
    width: u32,
    height: u32,
    config: &PuppetMeshConfig,
) -> Result<PuppetMesh, String> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "rgba buffer dimensions overflow".to_string())?;
    if rgba.len() < expected {
        return Err(format!(
            "rgba buffer too small: got {}, expected at least {expected}",
            rgba.len()
        ));
    }
    let alpha: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .take((width as usize) * (height as usize))
        .map(|px| px[3])
        .collect();
    triangulate_alpha_silhouette(&alpha, width, height, config)
}

/// Extracts an alpha-silhouette boundary and builds a watertight constrained Delaunay triangle mesh
/// from a single-channel alpha buffer (`width * height` bytes).
pub fn triangulate_alpha_silhouette(
    alpha: &[u8],
    width: u32,
    height: u32,
    config: &PuppetMeshConfig,
) -> Result<PuppetMesh, String> {
    if width == 0 || height == 0 {
        return Err("alpha silhouette dimensions must be non-zero".to_string());
    }
    let total = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| "alpha silhouette dimensions overflow".to_string())?;
    if alpha.len() < total {
        return Err(format!(
            "alpha buffer too small: got {}, expected at least {total}",
            alpha.len()
        ));
    }

    let threshold = (config.alpha_threshold.clamp(0.0, 1.0) * 255.0).round() as u8;
    let threshold = threshold.max(1);
    let mut mask = vec![false; total];
    let mut opaque_count = 0usize;
    for (dst, &a) in mask.iter_mut().zip(alpha.iter().take(total)) {
        if a >= threshold {
            *dst = true;
            opaque_count += 1;
        }
    }
    if opaque_count == 0 {
        return Err("alpha silhouette has no foreground pixels".to_string());
    }

    let expansion = if config.expansion_px.is_finite() {
        config.expansion_px.max(0.0)
    } else {
        0.0
    };
    let dilated = if expansion > 0.0 {
        dilate_mask_euclidean(&mask, width as usize, height as usize, f64::from(expansion))
    } else {
        mask
    };

    let w = width as usize;
    let h = height as usize;
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (w, h, 0usize, 0usize);
    for y in 0..h {
        for x in 0..w {
            if dilated[y * w + x] {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }

    let span = ((max_x - min_x + 1).max(max_y - min_y + 1)) as f64;
    let density = f64::from(config.density.clamp(2, 64));
    let step = (span / density).clamp(3.0, span.max(3.0));

    let raw_loops = extract_marching_squares_loops(&dilated, w, h);
    if raw_loops.is_empty() {
        return Err("failed to extract silhouette contour".to_string());
    }

    let mut loops: Vec<Vec<[f64; 2]>> = Vec::new();
    let max_perim = raw_loops
        .iter()
        .map(|l| loop_perimeter(l))
        .fold(0.0_f64, f64::max);
    for raw in &raw_loops {
        let perim = loop_perimeter(raw);
        if perim < step * 2.0 && perim < max_perim * 0.5 {
            continue;
        }
        let resampled = resample_closed_loop(raw, step, w as f64, h as f64);
        if resampled.len() >= 3 {
            loops.push(resampled);
        }
    }
    if loops.is_empty()
        && let Some(best) = raw_loops
            .iter()
            .max_by(|a, b| loop_perimeter(a).total_cmp(&loop_perimeter(b)))
    {
        let resampled = resample_closed_loop(best, (step * 0.5).max(1.5), w as f64, h as f64);
        if resampled.len() >= 3 {
            loops.push(resampled);
        }
    }
    if loops.is_empty() {
        return Err("silhouette contour collapsed during resampling".to_string());
    }

    // Collect boundary vertices and constrained boundary edges.
    let mut points: Vec<[f64; 2]> = Vec::new();
    let mut is_boundary: Vec<bool> = Vec::new();
    let mut constrained_edges: Vec<(usize, usize)> = Vec::new();
    for contour in &loops {
        let base = points.len();
        for &pt in contour {
            points.push(pt);
            is_boundary.push(true);
        }
        let len = contour.len();
        for i in 0..len {
            constrained_edges.push((base + i, base + (i + 1) % len));
        }
    }

    // Generate hexagonal-lattice interior Steiner points well separated from boundary segments.
    let min_clear_sq = (step * 0.48) * (step * 0.48);
    let dy = step * 0.866_025_403_784_438_6;
    let y0 = (min_y as f64) + dy * 0.5;
    let y1 = (max_y as f64) + 0.5;
    let x0 = (min_x as f64) + step * 0.5;
    let x1 = (max_x as f64) + 0.5;

    let mut row_idx = 0usize;
    let mut y = y0;
    while y < y1 {
        let x_offset = if row_idx % 2 == 1 { step * 0.5 } else { 0.0 };
        let mut x = x0 + x_offset;
        while x < x1 {
            let p = [x, y];
            if point_in_loops(p, &loops)
                && !near_any_constrained_edge(p, &points, &constrained_edges, min_clear_sq)
            {
                points.push(p);
                is_boundary.push(false);
            }
            x += step;
        }
        y += dy;
        row_idx += 1;
    }

    // Bowyer-Watson Delaunay triangulation.
    let mut tris = bowyer_watson_triangulate(&points);
    if tris.is_empty() {
        return Err("Delaunay triangulation produced zero triangles".to_string());
    }

    // Enforce constrained silhouette edges via convex diagonal flips.
    enforce_constrained_edges(&points, &mut tris, &constrained_edges);

    // Filter triangles to keep only those strictly inside the silhouette contours and CCW.
    let mut kept: Vec<[usize; 3]> = Vec::with_capacity(tris.len());
    for tri in tris {
        let mut t = tri;
        let area2 = orient2d(points[t[0]], points[t[1]], points[t[2]]);
        if area2.abs() <= 1e-6 {
            continue;
        }
        if area2 < 0.0 {
            t.swap(1, 2);
        }
        let centroid = [
            (points[t[0]][0] + points[t[1]][0] + points[t[2]][0]) / 3.0,
            (points[t[0]][1] + points[t[1]][1] + points[t[2]][1]) / 3.0,
        ];
        if point_in_loops(centroid, &loops) {
            kept.push(t);
        }
    }

    if kept.is_empty() {
        return Err("no triangles survived silhouette containment filter".to_string());
    }

    // Remove any non-manifold pinch triangles if present (defensive cleanup).
    prune_non_manifold_triangles(&mut kept);

    // Compact vertex list to referenced vertices only.
    let mut remap: HashMap<usize, u32> = HashMap::new();
    let mut out_vertices = Vec::new();
    let mut out_triangles = Vec::with_capacity(kept.len());
    let inv_w = 1.0 / (width as f64);
    let inv_h = 1.0 / (height as f64);
    for tri in kept {
        let mut out_tri = [0u32; 3];
        for (slot, &old_idx) in out_tri.iter_mut().zip(tri.iter()) {
            let new_idx = *remap.entry(old_idx).or_insert_with(|| {
                let idx = out_vertices.len() as u32;
                let p = points[old_idx];
                out_vertices.push(PuppetVertex {
                    rest_pos: [p[0] as f32, p[1] as f32],
                    uv: [
                        (p[0] * inv_w).clamp(0.0, 1.0) as f32,
                        (p[1] * inv_h).clamp(0.0, 1.0) as f32,
                    ],
                    is_boundary: is_boundary[old_idx],
                });
                idx
            });
            *slot = new_idx;
        }
        out_triangles.push(out_tri);
    }

    Ok(PuppetMesh {
        width,
        height,
        vertices: out_vertices,
        triangles: out_triangles,
    })
}

/// Exact O(W*H) Euclidean morphological dilation using separable 1D squared distance transforms
/// (Felzenszwalb-Huttenlocher algorithm).
fn dilate_mask_euclidean(mask: &[bool], w: usize, h: usize, radius: f64) -> Vec<bool> {
    const INF: f64 = 1e20;
    let r2 = radius * radius;
    let mut grid = vec![INF; w * h];
    for (dst, &fg) in grid.iter_mut().zip(mask.iter()) {
        if fg {
            *dst = 0.0;
        }
    }

    let max_dim = w.max(h);
    let mut f = vec![0.0_f64; max_dim];
    let mut v = vec![0usize; max_dim];
    let mut z = vec![0.0_f64; max_dim + 1];

    // Pass 1: along rows
    for y in 0..h {
        let row = y * w;
        f[..w].copy_from_slice(&grid[row..row + w]);
        edt_1d(&f[..w], &mut grid[row..row + w], &mut v, &mut z);
    }

    // Pass 2: along columns
    let mut out_col = vec![0.0_f64; h];
    for x in 0..w {
        for y in 0..h {
            f[y] = grid[y * w + x];
        }
        edt_1d(&f[..h], &mut out_col, &mut v, &mut z);
        for y in 0..h {
            grid[y * w + x] = out_col[y];
        }
    }

    grid.into_iter().map(|d2| d2 <= r2 + 1e-9).collect()
}

fn edt_1d(f: &[f64], out: &mut [f64], v: &mut [usize], z: &mut [f64]) {
    let n = f.len();
    if n == 0 {
        return;
    }
    let mut k = 0usize;
    v[0] = 0;
    z[0] = f64::NEG_INFINITY;
    z[1] = f64::INFINITY;
    for q in 1..n {
        let fq = f[q];
        let qf = q as f64;
        loop {
            let vk = v[k];
            let vkf = vk as f64;
            let s = ((fq + qf * qf) - (f[vk] + vkf * vkf)) / (2.0 * (qf - vkf));
            if s <= z[k] {
                if k == 0 {
                    v[0] = q;
                    z[1] = f64::INFINITY;
                    break;
                }
                k -= 1;
            } else {
                k += 1;
                v[k] = q;
                z[k] = s;
                z[k + 1] = f64::INFINITY;
                break;
            }
        }
    }
    let mut k = 0usize;
    for (q, dst) in out.iter_mut().enumerate().take(n) {
        let qf = q as f64;
        while z[k + 1] < qf {
            k += 1;
        }
        let d = qf - (v[k] as f64);
        *dst = d * d + f[v[k]];
    }
}

/// Extracts closed marching-squares contour loops from a binary mask using a 1-pixel zero border.
fn extract_marching_squares_loops(mask: &[bool], w: usize, h: usize) -> Vec<Vec<[f64; 2]>> {
    // Grid of sample points at pixel centers (x + 0.5, y + 0.5), padded by 1 ring of false samples.
    // Index (gx, gy) corresponds to world position (gx as f64 - 0.5, gy as f64 - 0.5).
    let gw = w + 2;
    let gh = h + 2;
    let sample = |gx: usize, gy: usize| -> bool {
        if gx == 0 || gy == 0 || gx > w || gy > h {
            false
        } else {
            mask[(gy - 1) * w + (gx - 1)]
        }
    };

    // Quantized edge midpoint keys (2*x, 2*y) in padded grid coordinates so lookups are exact integers.
    type Key = (i32, i32);
    let mut next_map: HashMap<Key, Vec<Key>> = HashMap::new();

    for gy in 0..(gh - 1) {
        for gx in 0..(gw - 1) {
            let tl = sample(gx, gy);
            let tr = sample(gx + 1, gy);
            let br = sample(gx + 1, gy + 1);
            let bl = sample(gx, gy + 1);
            let code =
                (u8::from(tl) << 3) | (u8::from(tr) << 2) | (u8::from(br) << 1) | u8::from(bl);
            if code == 0 || code == 15 {
                continue;
            }
            let x2 = (gx as i32) * 2;
            let y2 = (gy as i32) * 2;
            let top = (x2 + 1, y2);
            let right = (x2 + 2, y2 + 1);
            let bottom = (x2 + 1, y2 + 2);
            let left = (x2, y2 + 1);

            // Directed edges keep foreground on the right (consistent loop chaining).
            let mut add = |a: Key, b: Key| {
                next_map.entry(a).or_default().push(b);
            };
            match code {
                1 => add(bottom, left),
                2 => add(right, bottom),
                3 => add(right, left),
                4 => add(top, right),
                5 => {
                    // Saddle: keep foreground separated consistently
                    add(top, right);
                    add(bottom, left);
                }
                6 => add(top, bottom),
                7 => add(top, left),
                8 => add(left, top),
                9 => add(bottom, top),
                10 => {
                    add(left, top);
                    add(right, bottom);
                }
                11 => add(right, top),
                12 => add(left, right),
                13 => add(bottom, right),
                14 => add(left, bottom),
                _ => {}
            }
        }
    }

    let mut loops: Vec<Vec<[f64; 2]>> = Vec::new();
    let mut keys: Vec<Key> = next_map.keys().copied().collect();
    keys.sort_unstable();

    for start in keys {
        loop {
            let next_opt = next_map.get_mut(&start).and_then(Vec::pop);
            let Some(mut curr) = next_opt else {
                break;
            };
            let mut chain = vec![start];
            let mut safety = 0usize;
            let max_steps = (gw + gh) * 8 + 64;
            while curr != start && safety < max_steps {
                chain.push(curr);
                safety += 1;
                let step_next = next_map.get_mut(&curr).and_then(Vec::pop);
                match step_next {
                    Some(n) => curr = n,
                    None => break,
                }
            }
            if curr == start && chain.len() >= 3 {
                let poly: Vec<[f64; 2]> = chain
                    .into_iter()
                    .map(|(kx, ky)| {
                        let px = (f64::from(kx) * 0.5 - 0.5).clamp(0.0, w as f64);
                        let py = (f64::from(ky) * 0.5 - 0.5).clamp(0.0, h as f64);
                        [px, py]
                    })
                    .collect();
                loops.push(poly);
            }
        }
    }
    loops
}

fn loop_perimeter(pts: &[[f64; 2]]) -> f64 {
    if pts.len() < 2 {
        return 0.0;
    }
    let mut total = 0.0;
    for i in 0..pts.len() {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        total += (b[0] - a[0]).hypot(b[1] - a[1]);
    }
    total
}

fn resample_closed_loop(pts: &[[f64; 2]], step: f64, max_w: f64, max_h: f64) -> Vec<[f64; 2]> {
    let perim = loop_perimeter(pts);
    if perim < 1e-6 || pts.len() < 3 {
        return Vec::new();
    }
    let count = ((perim / step.max(1.0)).round() as usize).max(4);
    let ds = perim / (count as f64);

    let mut cum = Vec::with_capacity(pts.len() + 1);
    cum.push(0.0);
    for i in 0..pts.len() {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        let seg = (b[0] - a[0]).hypot(b[1] - a[1]);
        cum.push(cum[i] + seg);
    }

    let mut out = Vec::with_capacity(count);
    let mut seg_idx = 0usize;
    for k in 0..count {
        let target = (k as f64) * ds;
        while seg_idx + 1 < pts.len() && cum[seg_idx + 1] < target {
            seg_idx += 1;
        }
        let s0 = cum[seg_idx];
        let s1 = cum[seg_idx + 1];
        let t = if s1 > s0 + 1e-12 {
            ((target - s0) / (s1 - s0)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let a = pts[seg_idx];
        let b = pts[(seg_idx + 1) % pts.len()];
        let x = (a[0] + (b[0] - a[0]) * t).clamp(0.0, max_w);
        let y = (a[1] + (b[1] - a[1]) * t).clamp(0.0, max_h);
        if out
            .last()
            .is_none_or(|prev: &[f64; 2]| (prev[0] - x).hypot(prev[1] - y) > 1e-4)
        {
            out.push([x, y]);
        }
    }
    if out.len() >= 2 {
        let first = out[0];
        if out
            .last()
            .is_some_and(|last| (last[0] - first[0]).hypot(last[1] - first[1]) <= 1e-4)
        {
            out.pop();
        }
    }
    out
}

fn point_in_loops(p: [f64; 2], loops: &[Vec<[f64; 2]>]) -> bool {
    let mut inside = false;
    let (px, py) = (p[0], p[1]);
    for poly in loops {
        let n = poly.len();
        if n < 3 {
            continue;
        }
        let mut j = n - 1;
        for i in 0..n {
            let (xi, yi) = (poly[i][0], poly[i][1]);
            let (xj, yj) = (poly[j][0], poly[j][1]);
            let crosses = (yi > py) != (yj > py);
            if crosses {
                let x_intersect = (xj - xi) * (py - yi) / (yj - yi) + xi;
                if px < x_intersect {
                    inside = !inside;
                }
            }
            j = i;
        }
    }
    inside
}

fn point_segment_dist_sq(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let vx = b[0] - a[0];
    let vy = b[1] - a[1];
    let len2 = vx * vx + vy * vy;
    if len2 <= 1e-12 {
        let dx = p[0] - a[0];
        let dy = p[1] - a[1];
        return dx * dx + dy * dy;
    }
    let t = (((p[0] - a[0]) * vx + (p[1] - a[1]) * vy) / len2).clamp(0.0, 1.0);
    let proj_x = a[0] + t * vx;
    let proj_y = a[1] + t * vy;
    let dx = p[0] - proj_x;
    let dy = p[1] - proj_y;
    dx * dx + dy * dy
}

fn near_any_constrained_edge(
    p: [f64; 2],
    pts: &[[f64; 2]],
    edges: &[(usize, usize)],
    min_dist_sq: f64,
) -> bool {
    for &(u, v) in edges {
        if point_segment_dist_sq(p, pts[u], pts[v]) < min_dist_sq {
            return true;
        }
    }
    false
}

/// Twice signed area of `(a, b, c)` (`> 0` for counter-clockwise).
#[inline]
fn orient2d(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// Returns true if `d` lies strictly inside (or within epsilon of) the circumcircle of CCW triangle `(a, b, c)`.
fn in_circumcircle(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let ax = a[0] - d[0];
    let ay = a[1] - d[1];
    let bx = b[0] - d[0];
    let by = b[1] - d[1];
    let cx = c[0] - d[0];
    let cy = c[1] - d[1];

    let a2 = ax * ax + ay * ay;
    let b2 = bx * bx + by * by;
    let c2 = cx * cx + cy * cy;

    let det = a2 * (bx * cy - by * cx) - b2 * (ax * cy - ay * cx) + c2 * (ax * by - ay * bx);
    det > 1e-9
}

/// Bowyer-Watson Delaunay triangulation returning CCW triangles referencing `points`.
fn bowyer_watson_triangulate(points: &[[f64; 2]]) -> Vec<[usize; 3]> {
    let n = points.len();
    if n < 3 {
        return Vec::new();
    }

    let (mut min_x, mut min_y, mut max_x, mut max_y) = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    for p in points {
        min_x = min_x.min(p[0]);
        min_y = min_y.min(p[1]);
        max_x = max_x.max(p[0]);
        max_y = max_y.max(p[1]);
    }
    let dx = (max_x - min_x).max(1.0);
    let dy = (max_y - min_y).max(1.0);
    let delta = dx.max(dy) * 16.0;
    let mid_x = 0.5 * (min_x + max_x);
    let mid_y = 0.5 * (min_y + max_y);

    let mut all_pts = Vec::with_capacity(n + 3);
    all_pts.extend_from_slice(points);
    // Super-triangle vertices in CCW order
    let s0 = n;
    let s1 = n + 1;
    let s2 = n + 2;
    all_pts.push([mid_x - 2.0 * delta, mid_y - delta]);
    all_pts.push([mid_x + 2.0 * delta, mid_y - delta]);
    all_pts.push([mid_x, mid_y + 2.0 * delta]);

    let mut tris: Vec<[usize; 3]> = vec![[s0, s1, s2]];

    for p_idx in 0..n {
        let p = all_pts[p_idx];
        let mut bad_indices = Vec::new();
        for (ti, &t) in tris.iter().enumerate() {
            if in_circumcircle(all_pts[t[0]], all_pts[t[1]], all_pts[t[2]], p) {
                bad_indices.push(ti);
            }
        }
        if bad_indices.is_empty() {
            continue;
        }

        let mut edge_counts: HashMap<(usize, usize), usize> = HashMap::new();
        let mut directed_edges: Vec<(usize, usize)> = Vec::with_capacity(bad_indices.len() * 3);
        for &ti in &bad_indices {
            let t = tris[ti];
            let edges = [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])];
            for (u, v) in edges {
                let key = if u < v { (u, v) } else { (v, u) };
                *edge_counts.entry(key).or_insert(0) += 1;
                directed_edges.push((u, v));
            }
        }

        let bad_set: HashSet<usize> = bad_indices.into_iter().collect();
        let mut next_tris = Vec::with_capacity(tris.len() + 4);
        for (ti, t) in tris.into_iter().enumerate() {
            if !bad_set.contains(&ti) {
                next_tris.push(t);
            }
        }

        for (u, v) in directed_edges {
            let key = if u < v { (u, v) } else { (v, u) };
            if edge_counts.get(&key).copied().unwrap_or(0) == 1 {
                let mut nt = [u, v, p_idx];
                let a2 = orient2d(all_pts[nt[0]], all_pts[nt[1]], all_pts[nt[2]]);
                if a2 < 0.0 {
                    nt.swap(1, 2);
                }
                if a2.abs() > 1e-12 {
                    next_tris.push(nt);
                }
            }
        }
        tris = next_tris;
    }

    // Drop any triangle touching super-triangle vertices.
    tris.retain(|t| t[0] < n && t[1] < n && t[2] < n);
    tris
}

fn segments_properly_intersect(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let o1 = orient2d(a, b, c);
    let o2 = orient2d(a, b, d);
    let o3 = orient2d(c, d, a);
    let o4 = orient2d(c, d, b);
    const EPS: f64 = 1e-9;
    ((o1 > EPS && o2 < -EPS) || (o1 < -EPS && o2 > EPS))
        && ((o3 > EPS && o4 < -EPS) || (o3 < -EPS && o4 > EPS))
}

fn enforce_constrained_edges(
    points: &[[f64; 2]],
    tris: &mut [[usize; 3]],
    constrained: &[(usize, usize)],
) {
    let has_edge = |tris: &[[usize; 3]], u: usize, v: usize| -> bool {
        tris.iter().any(|t| {
            let es = [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])];
            es.iter()
                .any(|&(a, b)| (a == u && b == v) || (a == v && b == u))
        })
    };

    for &(ca, cb) in constrained {
        if has_edge(tris, ca, cb) {
            continue;
        }
        for _pass in 0..32 {
            if has_edge(tris, ca, cb) {
                break;
            }
            let mut flipped_any = false;
            // Build edge -> incident triangle indices map
            let mut edge_tris: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
            for (ti, t) in tris.iter().enumerate() {
                for &(u, v) in &[(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    let key = if u < v { (u, v) } else { (v, u) };
                    edge_tris.entry(key).or_default().push(ti);
                }
            }
            for ((u, v), inc) in edge_tris {
                if inc.len() != 2 {
                    continue;
                }
                if u == ca || u == cb || v == ca || v == cb {
                    continue;
                }
                if !segments_properly_intersect(points[ca], points[cb], points[u], points[v]) {
                    continue;
                }
                let t0 = tris[inc[0]];
                let t1 = tris[inc[1]];
                let Some(opp0) = t0.iter().copied().find(|&x| x != u && x != v) else {
                    continue;
                };
                let Some(opp1) = t1.iter().copied().find(|&x| x != u && x != v) else {
                    continue;
                };
                if opp0 == opp1 {
                    continue;
                }
                // Check strict convexity of quad (opp0, u, opp1, v)
                let a1 = orient2d(points[opp0], points[opp1], points[u]);
                let a2 = orient2d(points[opp0], points[opp1], points[v]);
                let b1 = orient2d(points[u], points[v], points[opp0]);
                let b2 = orient2d(points[u], points[v], points[opp1]);
                if a1 * a2 < -1e-9 && b1 * b2 < -1e-9 {
                    let mut nt0 = [opp0, opp1, u];
                    if orient2d(points[nt0[0]], points[nt0[1]], points[nt0[2]]) < 0.0 {
                        nt0.swap(1, 2);
                    }
                    let mut nt1 = [opp0, opp1, v];
                    if orient2d(points[nt1[0]], points[nt1[1]], points[nt1[2]]) < 0.0 {
                        nt1.swap(1, 2);
                    }
                    if orient2d(points[nt0[0]], points[nt0[1]], points[nt0[2]]) > 1e-9
                        && orient2d(points[nt1[0]], points[nt1[1]], points[nt1[2]]) > 1e-9
                    {
                        tris[inc[0]] = nt0;
                        tris[inc[1]] = nt1;
                        flipped_any = true;
                        break;
                    }
                }
            }
            if !flipped_any {
                break;
            }
        }
    }
}

fn prune_non_manifold_triangles(tris: &mut Vec<[usize; 3]>) {
    let mut edge_count: HashMap<(usize, usize), usize> = HashMap::new();
    for t in tris.iter() {
        for &(u, v) in &[(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let key = if u < v { (u, v) } else { (v, u) };
            *edge_count.entry(key).or_insert(0) += 1;
        }
    }
    if edge_count.values().all(|&c| c <= 2) {
        return;
    }
    let mut keep = Vec::with_capacity(tris.len());
    let mut used: HashMap<(usize, usize), usize> = HashMap::new();
    for &t in tris.iter() {
        let edges = [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])];
        let ok = edges.iter().all(|&(u, v)| {
            let key = if u < v { (u, v) } else { (v, u) };
            used.get(&key).copied().unwrap_or(0) < 2
        });
        if ok {
            for &(u, v) in &edges {
                let key = if u < v { (u, v) } else { (v, u) };
                *used.entry(key).or_insert(0) += 1;
            }
            keep.push(t);
        }
    }
    *tris = keep;
}

// ---------------------------------------------------------------------------
// Puppet Pins (Unified 2.1 Keyframeable Properties) & ARAP 2D Solver
// ---------------------------------------------------------------------------

/// The four After Effects-compatible Puppet pin kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PuppetPinKind {
    /// Controls XY deformation position.
    Position,
    /// Controls local rotation (degrees) and scale without pinning translation.
    Bend,
    /// Increases local triangle stiffness around `rest_pos` to resist bending.
    Starch,
    /// Controls front/back Z-depth ordering when deformed limbs overlap.
    Overlap,
}

/// One Puppet pin stored with unified keyframeable parameters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PuppetPin {
    pub id: String,
    pub name: String,
    pub kind: PuppetPinKind,
    /// Pin anchor location in rest-pose layer pixel space.
    pub rest_pos: [f32; 2],
    /// Target deformed position (used by [`PuppetPinKind::Position`]).
    pub target_pos: [f32; 2],
    /// Local rotation in degrees (used by [`PuppetPinKind::Bend`]).
    pub rotation_deg: f32,
    /// Local uniform scale multiplier (used by [`PuppetPinKind::Bend`], default `1.0`).
    pub scale: f32,
    /// Additional triangle stiffness multiplier (used by [`PuppetPinKind::Starch`], `>= 0.0`).
    pub starch_amount: f32,
    /// Influence radius in pixels for [`PuppetPinKind::Starch`].
    pub starch_extent: f32,
    /// Signed front/back Z-depth (positive = in front, negative = behind; [`PuppetPinKind::Overlap`]).
    pub overlap_depth: f32,
    /// Influence radius in pixels for [`PuppetPinKind::Overlap`].
    pub overlap_extent: f32,
}

impl PuppetPin {
    pub fn position(id: impl Into<String>, rest_pos: [f32; 2], target_pos: [f32; 2]) -> Self {
        let id = id.into();
        Self {
            name: id.clone(),
            id,
            kind: PuppetPinKind::Position,
            rest_pos,
            target_pos,
            rotation_deg: 0.0,
            scale: 1.0,
            starch_amount: 0.0,
            starch_extent: 60.0,
            overlap_depth: 0.0,
            overlap_extent: 80.0,
        }
    }

    pub fn bend(id: impl Into<String>, rest_pos: [f32; 2], rotation_deg: f32, scale: f32) -> Self {
        let id = id.into();
        Self {
            name: id.clone(),
            id,
            kind: PuppetPinKind::Bend,
            rest_pos,
            target_pos: rest_pos,
            rotation_deg,
            scale,
            starch_amount: 0.0,
            starch_extent: 60.0,
            overlap_depth: 0.0,
            overlap_extent: 80.0,
        }
    }

    pub fn starch(
        id: impl Into<String>,
        rest_pos: [f32; 2],
        starch_amount: f32,
        starch_extent: f32,
    ) -> Self {
        let id = id.into();
        Self {
            name: id.clone(),
            id,
            kind: PuppetPinKind::Starch,
            rest_pos,
            target_pos: rest_pos,
            rotation_deg: 0.0,
            scale: 1.0,
            starch_amount,
            starch_extent,
            overlap_depth: 0.0,
            overlap_extent: 80.0,
        }
    }

    pub fn overlap(
        id: impl Into<String>,
        rest_pos: [f32; 2],
        overlap_depth: f32,
        overlap_extent: f32,
    ) -> Self {
        let id = id.into();
        Self {
            name: id.clone(),
            id,
            kind: PuppetPinKind::Overlap,
            rest_pos,
            target_pos: rest_pos,
            rotation_deg: 0.0,
            scale: 1.0,
            starch_amount: 0.0,
            starch_extent: 60.0,
            overlap_depth,
            overlap_extent,
        }
    }

    /// Exports this pin's keyframeable properties as unified `2.1` `(key, PropertyValue)` pairs.
    pub fn to_unified_properties(&self) -> Vec<(String, PropertyValue)> {
        match self.kind {
            PuppetPinKind::Position => vec![(
                format!("puppet:{}:position", self.id),
                PropertyValue::Vec2([f64::from(self.target_pos[0]), f64::from(self.target_pos[1])]),
            )],
            PuppetPinKind::Bend => vec![
                (
                    format!("puppet:{}:rotation", self.id),
                    PropertyValue::Scalar(f64::from(self.rotation_deg)),
                ),
                (
                    format!("puppet:{}:scale", self.id),
                    PropertyValue::Scalar(f64::from(self.scale)),
                ),
            ],
            PuppetPinKind::Starch => vec![
                (
                    format!("puppet:{}:amount", self.id),
                    PropertyValue::Scalar(f64::from(self.starch_amount)),
                ),
                (
                    format!("puppet:{}:extent", self.id),
                    PropertyValue::Scalar(f64::from(self.starch_extent)),
                ),
            ],
            PuppetPinKind::Overlap => vec![
                (
                    format!("puppet:{}:inFront", self.id),
                    PropertyValue::Scalar(f64::from(self.overlap_depth)),
                ),
                (
                    format!("puppet:{}:extent", self.id),
                    PropertyValue::Scalar(f64::from(self.overlap_extent)),
                ),
            ],
        }
    }

    /// Applies evaluated unified `2.1` property overrides (`puppet:<id>:<field>`) onto a clone of this pin.
    pub fn with_evaluated_properties(&self, values: &HashMap<String, PropertyValue>) -> Self {
        let mut out = self.clone();
        if let Some(PropertyValue::Vec2([x, y])) =
            values.get(&format!("puppet:{}:position", self.id))
            && x.is_finite()
            && y.is_finite()
        {
            out.target_pos = [*x as f32, *y as f32];
        }
        if let Some(PropertyValue::Scalar(v)) = values.get(&format!("puppet:{}:rotation", self.id))
            && v.is_finite()
        {
            out.rotation_deg = *v as f32;
        }
        if let Some(PropertyValue::Scalar(v)) = values.get(&format!("puppet:{}:scale", self.id))
            && v.is_finite()
        {
            out.scale = (*v as f32).clamp(0.05, 10.0);
        }
        if let Some(PropertyValue::Scalar(v)) = values.get(&format!("puppet:{}:amount", self.id))
            && v.is_finite()
        {
            out.starch_amount = (*v as f32).max(0.0);
        }
        if let Some(PropertyValue::Scalar(v)) = values.get(&format!("puppet:{}:extent", self.id))
            && v.is_finite()
        {
            match out.kind {
                PuppetPinKind::Starch => out.starch_extent = (*v as f32).max(1.0),
                PuppetPinKind::Overlap => out.overlap_extent = (*v as f32).max(1.0),
                _ => {}
            }
        }
        if let Some(PropertyValue::Scalar(v)) = values.get(&format!("puppet:{}:inFront", self.id))
            && v.is_finite()
        {
            out.overlap_depth = *v as f32;
        }
        out
    }
}

/// One vertex of a deformed Puppet mesh ready for GPU rendering.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PuppetDeformedVertex {
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    /// Smoothly interpolated overlap Z-depth (positive = foreground, negative = background).
    pub overlap_z: f32,
}

/// Output of the ARAP 2D skinning solver.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PuppetDeformedMesh {
    pub width: u32,
    pub height: u32,
    pub vertices: Vec<PuppetDeformedVertex>,
    pub triangles: Vec<[u32; 3]>,
    pub iterations_run: u32,
    pub converged: bool,
}

#[derive(Clone, Copy, Debug)]
struct PinBinding {
    tri_verts: [usize; 3],
    bary: [f64; 3],
}

#[derive(Clone, Debug, PartialEq)]
struct SolverTopologyKey {
    pin_kinds: Vec<PuppetPinKind>,
    rest_bits: Vec<[u32; 2]>,
    starch_bits: Vec<[u32; 2]>,
}

impl SolverTopologyKey {
    fn from_pins(pins: &[PuppetPin]) -> Self {
        Self {
            pin_kinds: pins.iter().map(|p| p.kind).collect(),
            rest_bits: pins
                .iter()
                .map(|p| [p.rest_pos[0].to_bits(), p.rest_pos[1].to_bits()])
                .collect(),
            starch_bits: pins
                .iter()
                .filter(|p| p.kind == PuppetPinKind::Starch)
                .map(|p| [p.starch_amount.to_bits(), p.starch_extent.to_bits()])
                .collect(),
        }
    }
}

/// Sparse symmetric CSR matrix for ARAP global system & PCG fallback.
#[derive(Clone, Debug)]
struct CsrMatrix {
    n: usize,
    row_ptr: Vec<usize>,
    col_idx: Vec<usize>,
    values: Vec<f64>,
    diag_inv: Vec<f64>,
}

impl CsrMatrix {
    fn from_entries(n: usize, rows: &[HashMap<usize, f64>]) -> Self {
        let mut row_ptr = Vec::with_capacity(n + 1);
        let mut col_idx = Vec::new();
        let mut values = Vec::new();
        let mut diag_inv = vec![1.0; n];
        row_ptr.push(0);
        for (i, map) in rows.iter().enumerate() {
            let mut entries: Vec<(usize, f64)> = map.iter().map(|(&j, &v)| (j, v)).collect();
            entries.sort_unstable_by_key(|&(j, _)| j);
            for (j, v) in entries {
                if i == j {
                    diag_inv[i] = if v.abs() > 1e-12 { 1.0 / v } else { 1.0 };
                }
                col_idx.push(j);
                values.push(v);
            }
            row_ptr.push(col_idx.len());
        }
        Self {
            n,
            row_ptr,
            col_idx,
            values,
            diag_inv,
        }
    }

    fn mul_vec(&self, x: &[f64], y: &mut [f64]) {
        for i in 0..self.n {
            let mut sum = 0.0;
            for k in self.row_ptr[i]..self.row_ptr[i + 1] {
                sum += self.values[k] * x[self.col_idx[k]];
            }
            y[i] = sum;
        }
    }

    fn solve_pcg(&self, b: &[f64], x: &mut [f64], max_iters: usize, tol: f64) {
        let n = self.n;
        let mut r = vec![0.0; n];
        let mut z = vec![0.0; n];
        let mut p = vec![0.0; n];
        let mut ap = vec![0.0; n];

        self.mul_vec(x, &mut ap);
        let mut b_norm2 = 0.0;
        let mut r_norm2 = 0.0;
        let mut rz = 0.0;
        for i in 0..n {
            r[i] = b[i] - ap[i];
            z[i] = self.diag_inv[i] * r[i];
            p[i] = z[i];
            b_norm2 += b[i] * b[i];
            r_norm2 += r[i] * r[i];
            rz += r[i] * z[i];
        }
        let tol2 = tol * tol * b_norm2.max(1.0);
        if r_norm2 <= tol2 {
            return;
        }
        for _ in 0..max_iters {
            self.mul_vec(&p, &mut ap);
            let mut pap = 0.0;
            for i in 0..n {
                pap += p[i] * ap[i];
            }
            if !pap.is_finite() || pap <= 1e-18 {
                break;
            }
            let alpha = rz / pap;
            if !alpha.is_finite() {
                break;
            }
            let mut new_rz = 0.0;
            let mut new_r2 = 0.0;
            for i in 0..n {
                x[i] += alpha * p[i];
                r[i] -= alpha * ap[i];
                z[i] = self.diag_inv[i] * r[i];
                new_r2 += r[i] * r[i];
                new_rz += r[i] * z[i];
            }
            if new_r2 <= tol2 {
                break;
            }
            let beta = if rz.abs() > 1e-30 { new_rz / rz } else { 0.0 };
            if !beta.is_finite() {
                break;
            }
            for i in 0..n {
                p[i] = z[i] + beta * p[i];
            }
            rz = new_rz;
        }
    }
}

/// Pre-factored RCM-reordered skyline `L D L^T` direct solver for SPD mesh systems.
#[derive(Clone, Debug)]
struct SkylineLdlt {
    n: usize,
    perm: Vec<usize>,
    first_col: Vec<usize>,
    row_offset: Vec<usize>,
    /// Lower-triangular skyline values: off-diagonals store `L_{ij}` (`j < i`), diagonal stores `D_i`.
    data: Vec<f64>,
}

impl SkylineLdlt {
    const MAX_SKYLINE_ENTRIES: usize = 600_000;

    fn factorize(n: usize, rows: &[HashMap<usize, f64>]) -> Option<Self> {
        if n == 0 {
            return None;
        }
        let perm = reverse_cuthill_mckee(n, rows);
        let mut inv_perm = vec![0usize; n];
        for (new_i, &old_i) in perm.iter().enumerate() {
            inv_perm[old_i] = new_i;
        }

        let mut first_col = vec![0usize; n];
        for new_i in 0..n {
            let old_i = perm[new_i];
            let mut min_j = new_i;
            for &old_j in rows[old_i].keys() {
                let new_j = inv_perm[old_j];
                if new_j < min_j {
                    min_j = new_j;
                }
            }
            first_col[new_i] = min_j;
        }

        let mut row_offset = Vec::with_capacity(n + 1);
        let mut total = 0usize;
        for (new_i, &fc) in first_col.iter().enumerate().take(n) {
            row_offset.push(total);
            total = total.saturating_add(new_i - fc + 1);
            if total > Self::MAX_SKYLINE_ENTRIES {
                return None;
            }
        }
        row_offset.push(total);

        let mut data = vec![0.0_f64; total];
        for new_i in 0..n {
            let old_i = perm[new_i];
            let base = row_offset[new_i];
            let fc = first_col[new_i];
            for (&old_j, &val) in &rows[old_i] {
                let new_j = inv_perm[old_j];
                if new_j <= new_i && new_j >= fc {
                    data[base + (new_j - fc)] = val;
                }
            }
        }

        // In-place skyline L D L^T factorization.
        for i in 0..n {
            let fc_i = first_col[i];
            let base_i = row_offset[i];
            for j in fc_i..i {
                let fc_j = first_col[j];
                let base_j = row_offset[j];
                let k_start = fc_i.max(fc_j);
                let mut sum = data[base_i + (j - fc_i)];
                for k in k_start..j {
                    let l_ik = data[base_i + (k - fc_i)];
                    let l_jk = data[base_j + (k - fc_j)];
                    let d_k = data[row_offset[k] + (k - first_col[k])];
                    sum -= l_ik * l_jk * d_k;
                }
                let d_j = data[base_j + (j - fc_j)];
                data[base_i + (j - fc_i)] = if d_j.abs() > 1e-14 { sum / d_j } else { 0.0 };
            }
            let mut diag = data[base_i + (i - fc_i)];
            for k in fc_i..i {
                let l_ik = data[base_i + (k - fc_i)];
                let d_k = data[row_offset[k] + (k - first_col[k])];
                diag -= l_ik * l_ik * d_k;
            }
            data[base_i + (i - fc_i)] = if diag.is_finite() && diag > 1e-12 {
                diag
            } else {
                1e-12
            };
        }

        Some(Self {
            n,
            perm,
            first_col,
            row_offset,
            data,
        })
    }

    fn solve(&self, b: &[f64], x: &mut [f64]) {
        let n = self.n;
        let mut y = vec![0.0_f64; n];
        // Forward substitution: L y = P b
        for i in 0..n {
            let mut sum = b[self.perm[i]];
            let fc = self.first_col[i];
            let base = self.row_offset[i];
            for j in fc..i {
                sum -= self.data[base + (j - fc)] * y[j];
            }
            y[i] = sum;
        }
        // Diagonal scaling: D z = y
        for (i, yi) in y.iter_mut().enumerate().take(n) {
            let d_i = self.data[self.row_offset[i] + (i - self.first_col[i])];
            *yi /= d_i;
        }
        // Back substitution: L^T z_perm = z
        for i in (0..n).rev() {
            let zi = y[i];
            let fc = self.first_col[i];
            let base = self.row_offset[i];
            for j in fc..i {
                y[j] -= self.data[base + (j - fc)] * zi;
            }
        }
        for i in 0..n {
            x[self.perm[i]] = y[i];
        }
    }
}

fn reverse_cuthill_mckee(n: usize, rows: &[HashMap<usize, f64>]) -> Vec<usize> {
    let mut adj: Vec<Vec<usize>> = (0..n)
        .map(|i| {
            let mut nbrs: Vec<usize> = rows[i].keys().copied().filter(|&j| j != i).collect();
            nbrs.sort_unstable();
            nbrs
        })
        .collect();
    let deg: Vec<usize> = adj.iter().map(Vec::len).collect();
    for nbrs in &mut adj {
        nbrs.sort_unstable_by_key(|&j| (deg[j], j));
    }

    let mut visited = vec![false; n];
    let mut order = Vec::with_capacity(n);
    let mut queue = VecDeque::new();

    for start in 0..n {
        if visited[start] {
            continue;
        }
        // Pick minimum-degree unvisited node for component start.
        let mut seed = start;
        for cand in start..n {
            if !visited[cand] && deg[cand] < deg[seed] {
                seed = cand;
            }
        }
        visited[seed] = true;
        queue.push_back(seed);
        while let Some(u) = queue.pop_front() {
            order.push(u);
            for &v in &adj[u] {
                if !visited[v] {
                    visited[v] = true;
                    queue.push_back(v);
                }
            }
        }
    }
    order.reverse();
    order
}

/// Pre-factored cotangent-weighted As-Rigid-As-Possible (ARAP) 2D mesh skinning solver.
///
/// Reuses the RCM-ordered `L D L^T` Cholesky factorization across animation frames whenever
/// only pin targets, bend angles/scales, or overlap depths change.
pub struct PuppetArapSolver {
    mesh: PuppetMesh,
    /// Per-vertex symmetric neighbor list `(neighbor_idx, cotangent_weight)` (already multiplied by starch).
    neighbors: Vec<Vec<(usize, f64)>>,
    bindings: Vec<PinBinding>,
    topology_key: SolverTopologyKey,
    has_position_pin: bool,
    csr: CsrMatrix,
    ldlt: Option<SkylineLdlt>,
}

const POSITION_PENALTY: f64 = 1.0e4;
const BEND_EDGE_PENALTY: f64 = 2.5e2;
const WEAK_ANCHOR_PENALTY: f64 = 1.0e-3;
const DIAGONAL_REGULARIZATION: f64 = 1.0e-5;

impl PuppetArapSolver {
    /// Builds and pre-factors the ARAP system for `mesh` and `pins`.
    pub fn new(mesh: PuppetMesh, pins: &[PuppetPin]) -> Self {
        let mut solver = Self {
            mesh,
            neighbors: Vec::new(),
            bindings: Vec::new(),
            topology_key: SolverTopologyKey {
                pin_kinds: Vec::new(),
                rest_bits: Vec::new(),
                starch_bits: Vec::new(),
            },
            has_position_pin: false,
            csr: CsrMatrix {
                n: 0,
                row_ptr: vec![0],
                col_idx: Vec::new(),
                values: Vec::new(),
                diag_inv: Vec::new(),
            },
            ldlt: None,
        };
        solver.rebuild_factorization(pins);
        solver
    }

    pub fn mesh(&self) -> &PuppetMesh {
        &self.mesh
    }

    fn rebuild_factorization(&mut self, pins: &[PuppetPin]) {
        let n = self.mesh.vertices.len();
        self.topology_key = SolverTopologyKey::from_pins(pins);
        self.bindings = pins
            .iter()
            .map(|pin| bind_pin_to_mesh(&self.mesh, pin.rest_pos))
            .collect();
        self.has_position_pin = pins.iter().any(|p| p.kind == PuppetPinKind::Position);

        let starch_pins: Vec<&PuppetPin> = pins
            .iter()
            .filter(|p| p.kind == PuppetPinKind::Starch && p.starch_amount > 0.0)
            .collect();

        // Accumulate cotangent edge weights weighted by local Starch stiffness.
        let mut edge_weights: HashMap<(usize, usize), f64> = HashMap::new();
        for &tri in &self.mesh.triangles {
            let idx = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
            let p0 = [
                f64::from(self.mesh.vertices[idx[0]].rest_pos[0]),
                f64::from(self.mesh.vertices[idx[0]].rest_pos[1]),
            ];
            let p1 = [
                f64::from(self.mesh.vertices[idx[1]].rest_pos[0]),
                f64::from(self.mesh.vertices[idx[1]].rest_pos[1]),
            ];
            let p2 = [
                f64::from(self.mesh.vertices[idx[2]].rest_pos[0]),
                f64::from(self.mesh.vertices[idx[2]].rest_pos[1]),
            ];
            let centroid = [(p0[0] + p1[0] + p2[0]) / 3.0, (p0[1] + p1[1] + p2[1]) / 3.0];

            let mut stiffness = 1.0_f64;
            for sp in &starch_pins {
                let extent = f64::from(sp.starch_extent.max(1.0));
                let dist = (centroid[0] - f64::from(sp.rest_pos[0]))
                    .hypot(centroid[1] - f64::from(sp.rest_pos[1]));
                let w = smooth_radial_falloff(dist / extent);
                if w > 0.0 {
                    let amount = f64::from(sp.starch_amount.clamp(0.0, 100.0));
                    stiffness += amount * 10.0 * w;
                }
            }

            let cot0 = clamped_cotangent(p0, p1, p2); // opposite edge (1, 2)
            let cot1 = clamped_cotangent(p1, p2, p0); // opposite edge (2, 0)
            let cot2 = clamped_cotangent(p2, p0, p1); // opposite edge (0, 1)

            for (u, v, c) in [
                (idx[1], idx[2], cot0),
                (idx[2], idx[0], cot1),
                (idx[0], idx[1], cot2),
            ] {
                let key = if u < v { (u, v) } else { (v, u) };
                *edge_weights.entry(key).or_insert(0.0) += 0.5 * stiffness * c;
            }
        }

        let mut neighbors: Vec<Vec<(usize, f64)>> = vec![Vec::new(); n];
        let mut rows: Vec<HashMap<usize, f64>> = vec![HashMap::new(); n];

        for ((u, v), w) in edge_weights {
            let w = w.max(1e-4);
            neighbors[u].push((v, w));
            neighbors[v].push((u, w));
            *rows[u].entry(u).or_insert(0.0) += w;
            *rows[v].entry(v).or_insert(0.0) += w;
            *rows[u].entry(v).or_insert(0.0) -= w;
            *rows[v].entry(u).or_insert(0.0) -= w;
        }
        for nbrs in &mut neighbors {
            nbrs.sort_unstable_by_key(|&(j, _)| j);
        }

        // Add soft barycentric constraints for Position pins and edge constraints for Bend pins.
        for (pin, binding) in pins.iter().zip(self.bindings.iter()) {
            match pin.kind {
                PuppetPinKind::Position => {
                    for a in 0..3 {
                        let va = binding.tri_verts[a];
                        let wa = binding.bary[a];
                        for b in 0..3 {
                            let vb = binding.tri_verts[b];
                            let wb = binding.bary[b];
                            *rows[va].entry(vb).or_insert(0.0) += POSITION_PENALTY * wa * wb;
                        }
                    }
                }
                PuppetPinKind::Bend => {
                    let tv = binding.tri_verts;
                    for &(u, v) in &[(tv[0], tv[1]), (tv[1], tv[2]), (tv[2], tv[0])] {
                        *rows[u].entry(u).or_insert(0.0) += BEND_EDGE_PENALTY;
                        *rows[v].entry(v).or_insert(0.0) += BEND_EDGE_PENALTY;
                        *rows[u].entry(v).or_insert(0.0) -= BEND_EDGE_PENALTY;
                        *rows[v].entry(u).or_insert(0.0) -= BEND_EDGE_PENALTY;
                    }
                    if !self.has_position_pin {
                        // Weakly anchor bend pin centroid when no Position pins exist.
                        for a in 0..3 {
                            let va = tv[a];
                            let wa = binding.bary[a];
                            for b in 0..3 {
                                let vb = tv[b];
                                let wb = binding.bary[b];
                                *rows[va].entry(vb).or_insert(0.0) +=
                                    POSITION_PENALTY * 0.05 * wa * wb;
                            }
                        }
                    }
                }
                PuppetPinKind::Starch | PuppetPinKind::Overlap => {}
            }
        }

        // Diagonal Tikhonov regularization guarantees strict SPD even with 0 pins or coinciding pins.
        let reg = if self.has_position_pin {
            DIAGONAL_REGULARIZATION
        } else {
            WEAK_ANCHOR_PENALTY
        };
        for (i, row) in rows.iter_mut().enumerate().take(n) {
            *row.entry(i).or_insert(0.0) += reg;
        }

        self.neighbors = neighbors;
        self.csr = CsrMatrix::from_entries(n, &rows);
        self.ldlt = SkylineLdlt::factorize(n, &rows);
    }

    /// Runs local-global ARAP iterations and computes smooth per-vertex overlap Z-depths.
    /// Guaranteed finite output (zero NaN/Inf) under arbitrary or extreme pin configurations.
    pub fn solve(&mut self, pins: &[PuppetPin], max_iterations: u32) -> PuppetDeformedMesh {
        let n = self.mesh.vertices.len();
        if n == 0 {
            return PuppetDeformedMesh {
                width: self.mesh.width,
                height: self.mesh.height,
                vertices: Vec::new(),
                triangles: Vec::new(),
                iterations_run: 0,
                converged: true,
            };
        }

        let key = SolverTopologyKey::from_pins(pins);
        if key != self.topology_key {
            self.rebuild_factorization(pins);
        }

        let rest_x: Vec<f64> = self
            .mesh
            .vertices
            .iter()
            .map(|v| f64::from(v.rest_pos[0]))
            .collect();
        let rest_y: Vec<f64> = self
            .mesh
            .vertices
            .iter()
            .map(|v| f64::from(v.rest_pos[1]))
            .collect();

        // Sanitize pin targets & compute initial translation guess from average Position displacement.
        let mut avg_dx = 0.0_f64;
        let mut avg_dy = 0.0_f64;
        let mut pos_count = 0usize;
        for pin in pins {
            if pin.kind == PuppetPinKind::Position {
                let tx = sanitize_f64(f64::from(pin.target_pos[0]), f64::from(pin.rest_pos[0]));
                let ty = sanitize_f64(f64::from(pin.target_pos[1]), f64::from(pin.rest_pos[1]));
                avg_dx += tx - f64::from(pin.rest_pos[0]);
                avg_dy += ty - f64::from(pin.rest_pos[1]);
                pos_count += 1;
            }
        }
        if pos_count > 0 {
            avg_dx /= pos_count as f64;
            avg_dy /= pos_count as f64;
        }

        let mut px: Vec<f64> = rest_x.iter().map(|&x| x + avg_dx).collect();
        let mut py: Vec<f64> = rest_y.iter().map(|&y| y + avg_dy).collect();

        // Precompute static RHS contributions from Position pins, Bend pins, and regularization.
        let mut pin_rhs_x = vec![0.0_f64; n];
        let mut pin_rhs_y = vec![0.0_f64; n];
        let reg = if self.has_position_pin {
            DIAGONAL_REGULARIZATION
        } else {
            WEAK_ANCHOR_PENALTY
        };
        for i in 0..n {
            pin_rhs_x[i] = reg * (rest_x[i] + avg_dx);
            pin_rhs_y[i] = reg * (rest_y[i] + avg_dy);
        }

        for (pin, binding) in pins.iter().zip(self.bindings.iter()) {
            match pin.kind {
                PuppetPinKind::Position => {
                    let tx = sanitize_f64(f64::from(pin.target_pos[0]), f64::from(pin.rest_pos[0]));
                    let ty = sanitize_f64(f64::from(pin.target_pos[1]), f64::from(pin.rest_pos[1]));
                    for a in 0..3 {
                        let va = binding.tri_verts[a];
                        let wa = binding.bary[a];
                        pin_rhs_x[va] += POSITION_PENALTY * wa * tx;
                        pin_rhs_y[va] += POSITION_PENALTY * wa * ty;
                    }
                }
                PuppetPinKind::Bend => {
                    let angle = sanitize_f64(f64::from(pin.rotation_deg), 0.0).to_radians();
                    let scale = sanitize_f64(f64::from(pin.scale), 1.0).clamp(0.05, 10.0);
                    let c = angle.cos() * scale;
                    let s = angle.sin() * scale;
                    let tv = binding.tri_verts;
                    for &(u, v) in &[(tv[0], tv[1]), (tv[1], tv[2]), (tv[2], tv[0])] {
                        let qx = rest_x[u] - rest_x[v];
                        let qy = rest_y[u] - rest_y[v];
                        let rqx = c * qx - s * qy;
                        let rqy = s * qx + c * qy;
                        pin_rhs_x[u] += BEND_EDGE_PENALTY * rqx;
                        pin_rhs_y[u] += BEND_EDGE_PENALTY * rqy;
                        pin_rhs_x[v] -= BEND_EDGE_PENALTY * rqx;
                        pin_rhs_y[v] -= BEND_EDGE_PENALTY * rqy;
                    }
                    if !self.has_position_pin {
                        let rx = f64::from(pin.rest_pos[0]);
                        let ry = f64::from(pin.rest_pos[1]);
                        for a in 0..3 {
                            let va = tv[a];
                            let wa = binding.bary[a];
                            pin_rhs_x[va] += POSITION_PENALTY * 0.05 * wa * rx;
                            pin_rhs_y[va] += POSITION_PENALTY * 0.05 * wa * ry;
                        }
                    }
                }
                PuppetPinKind::Starch | PuppetPinKind::Overlap => {}
            }
        }

        // Local per-vertex 2D rotations (cos_i, sin_i) initialized to identity.
        let mut rot_cos = vec![1.0_f64; n];
        let mut rot_sin = vec![0.0_f64; n];
        let mut rhs_x = vec![0.0_f64; n];
        let mut rhs_y = vec![0.0_f64; n];
        let mut next_x = px.clone();
        let mut next_y = py.clone();

        let iters = max_iterations.clamp(1, 64);
        let mut iterations_run = 0u32;
        let mut converged = false;

        for iter in 0..iters {
            // Global step: assemble RHS from current rotations and solve A * p = rhs.
            rhs_x.copy_from_slice(&pin_rhs_x);
            rhs_y.copy_from_slice(&pin_rhs_y);
            for i in 0..n {
                let ci = rot_cos[i];
                let si = rot_sin[i];
                let qix = rest_x[i];
                let qiy = rest_y[i];
                for &(j, w) in &self.neighbors[i] {
                    let c_avg = 0.5 * (ci + rot_cos[j]);
                    let s_avg = 0.5 * (si + rot_sin[j]);
                    let dq_x = qix - rest_x[j];
                    let dq_y = qiy - rest_y[j];
                    let r_dq_x = c_avg * dq_x - s_avg * dq_y;
                    let r_dq_y = s_avg * dq_x + c_avg * dq_y;
                    rhs_x[i] += w * r_dq_x;
                    rhs_y[i] += w * r_dq_y;
                }
            }

            if let Some(ref ldlt) = self.ldlt {
                ldlt.solve(&rhs_x, &mut next_x);
                ldlt.solve(&rhs_y, &mut next_y);
            } else {
                next_x.copy_from_slice(&px);
                next_y.copy_from_slice(&py);
                self.csr.solve_pcg(&rhs_x, &mut next_x, 120, 1e-6);
                self.csr.solve_pcg(&rhs_y, &mut next_y, 120, 1e-6);
            }

            let mut max_delta = 0.0_f64;
            for i in 0..n {
                let nx = sanitize_f64(next_x[i], rest_x[i]);
                let ny = sanitize_f64(next_y[i], rest_y[i]);
                let d = (nx - px[i]).hypot(ny - py[i]);
                if d > max_delta {
                    max_delta = d;
                }
                px[i] = nx;
                py[i] = ny;
            }
            iterations_run = iter + 1;

            // Local step: closed-form SO(2) polar decomposition per vertex (zero reflections, zero NaN).
            for i in 0..n {
                let mut m00 = 0.0_f64;
                let mut m01 = 0.0_f64;
                let mut m10 = 0.0_f64;
                let mut m11 = 0.0_f64;
                let qix = rest_x[i];
                let qiy = rest_y[i];
                let pix = px[i];
                let piy = py[i];
                for &(j, w) in &self.neighbors[i] {
                    let dq_x = qix - rest_x[j];
                    let dq_y = qiy - rest_y[j];
                    let dp_x = pix - px[j];
                    let dp_y = piy - py[j];
                    m00 += w * dp_x * dq_x;
                    m01 += w * dp_x * dq_y;
                    m10 += w * dp_y * dq_x;
                    m11 += w * dp_y * dq_y;
                }
                let cos_num = m00 + m11;
                let sin_num = m10 - m01;
                let norm = cos_num.hypot(sin_num);
                if norm > 1e-12 && norm.is_finite() {
                    rot_cos[i] = cos_num / norm;
                    rot_sin[i] = sin_num / norm;
                } else {
                    rot_cos[i] = 1.0;
                    rot_sin[i] = 0.0;
                }
            }

            if iter > 0 && max_delta < 1e-3 {
                converged = true;
                break;
            }
        }

        // Compute smooth per-vertex Overlap Z-depth field from all Overlap pins.
        let overlap_pins: Vec<&PuppetPin> = pins
            .iter()
            .filter(|p| p.kind == PuppetPinKind::Overlap)
            .collect();

        let vertices: Vec<PuppetDeformedVertex> = (0..n)
            .map(|i| {
                let mut z_num = 0.0_f64;
                let mut z_w_sum = 0.0_f64;
                let rx = rest_x[i];
                let ry = rest_y[i];
                for op in &overlap_pins {
                    let extent = f64::from(op.overlap_extent.max(1.0));
                    let depth = sanitize_f64(f64::from(op.overlap_depth), 0.0);
                    let dist =
                        (rx - f64::from(op.rest_pos[0])).hypot(ry - f64::from(op.rest_pos[1]));
                    let w = smooth_radial_falloff(dist / extent);
                    if w > 0.0 {
                        z_num += w * depth;
                        z_w_sum += w;
                    }
                }
                let overlap_z = if z_w_sum > 1.0 {
                    z_num / z_w_sum
                } else {
                    z_num
                };
                PuppetDeformedVertex {
                    pos: [px[i] as f32, py[i] as f32],
                    uv: self.mesh.vertices[i].uv,
                    overlap_z: sanitize_f64(overlap_z, 0.0) as f32,
                }
            })
            .collect();

        PuppetDeformedMesh {
            width: self.mesh.width,
            height: self.mesh.height,
            vertices,
            triangles: self.mesh.triangles.clone(),
            iterations_run,
            converged,
        }
    }
}

/// Convenience one-shot ARAP solve for callers that do not cache a [`PuppetArapSolver`].
pub fn solve_puppet_arap(
    mesh: &PuppetMesh,
    pins: &[PuppetPin],
    max_iterations: u32,
) -> PuppetDeformedMesh {
    let mut solver = PuppetArapSolver::new(mesh.clone(), pins);
    solver.solve(pins, max_iterations)
}

#[inline]
fn sanitize_f64(v: f64, fallback: f64) -> f64 {
    if v.is_finite() { v } else { fallback }
}

/// C2 smooth radial falloff in `[0, 1]` for normalized radius `r >= 0` (`1` at `r=0`, `0` for `r>=1`).
#[inline]
fn smooth_radial_falloff(r: f64) -> f64 {
    if !r.is_finite() || r >= 1.0 {
        return 0.0;
    }
    let t = (1.0 - r.max(0.0)).clamp(0.0, 1.0);
    // Wendland C2: (1 - r)^4 * (4r + 1)
    let t2 = t * t;
    t2 * t2 * (4.0 * r.max(0.0) + 1.0)
}

/// Clamped cotangent of angle at `v_apex` between `(v_a - v_apex)` and `(v_b - v_apex)`.
fn clamped_cotangent(v_apex: [f64; 2], v_a: [f64; 2], v_b: [f64; 2]) -> f64 {
    let ux = v_a[0] - v_apex[0];
    let uy = v_a[1] - v_apex[1];
    let vx = v_b[0] - v_apex[0];
    let vy = v_b[1] - v_apex[1];
    let dot = ux * vx + uy * vy;
    let cross = (ux * vy - uy * vx).abs();
    if cross <= 1e-12 {
        return 1.0e-3;
    }
    (dot / cross).clamp(1.0e-3, 1.0e3)
}

fn bind_pin_to_mesh(mesh: &PuppetMesh, pos: [f32; 2]) -> PinBinding {
    let px = sanitize_f64(f64::from(pos[0]), 0.0);
    let py = sanitize_f64(f64::from(pos[1]), 0.0);
    let p = [px, py];

    let mut best_tri = [0usize; 3];
    let mut best_bary = [1.0, 0.0, 0.0];
    let mut best_dist_sq = f64::INFINITY;

    for &tri in &mesh.triangles {
        let idx = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
        let a = [
            f64::from(mesh.vertices[idx[0]].rest_pos[0]),
            f64::from(mesh.vertices[idx[0]].rest_pos[1]),
        ];
        let b = [
            f64::from(mesh.vertices[idx[1]].rest_pos[0]),
            f64::from(mesh.vertices[idx[1]].rest_pos[1]),
        ];
        let c = [
            f64::from(mesh.vertices[idx[2]].rest_pos[0]),
            f64::from(mesh.vertices[idx[2]].rest_pos[1]),
        ];
        let area = orient2d(a, b, c);
        if area.abs() <= 1e-12 {
            continue;
        }
        let w0 = orient2d(b, c, p) / area;
        let w1 = orient2d(c, a, p) / area;
        let w2 = 1.0 - w0 - w1;
        if w0 >= -1e-6 && w1 >= -1e-6 && w2 >= -1e-6 {
            let s0 = w0.max(0.0);
            let s1 = w1.max(0.0);
            let s2 = w2.max(0.0);
            let sum = (s0 + s1 + s2).max(1e-12);
            return PinBinding {
                tri_verts: idx,
                bary: [s0 / sum, s1 / sum, s2 / sum],
            };
        }
        // Fallback: closest point on triangle (using clamped barycentrics)
        let s0 = w0.clamp(0.0, 1.0);
        let s1 = w1.clamp(0.0, 1.0);
        let s2 = w2.clamp(0.0, 1.0);
        let sum = s0 + s1 + s2;
        let (bw0, bw1, bw2) = if sum > 1e-12 {
            (s0 / sum, s1 / sum, s2 / sum)
        } else {
            (1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0)
        };
        let qx = bw0 * a[0] + bw1 * b[0] + bw2 * c[0];
        let qy = bw0 * a[1] + bw1 * b[1] + bw2 * c[1];
        let d2 = (px - qx) * (px - qx) + (py - qy) * (py - qy);
        if d2 < best_dist_sq {
            best_dist_sq = d2;
            best_tri = idx;
            best_bary = [bw0, bw1, bw2];
        }
    }

    PinBinding {
        tri_verts: best_tri,
        bary: best_bary,
    }
}

// ---------------------------------------------------------------------------
// Mesh Warp (Bicubic Coons / Catmull-Rom Control Grid) & 12-Point Bezier Warp
// ---------------------------------------------------------------------------

/// One control vertex in a [`MeshWarpGrid`] with four directional cubic Bezier tangent offsets.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshWarpControlPoint {
    /// Control vertex position in normalized `[0, 1]` layer space.
    pub position: [f32; 2],
    /// Relative tangent handle toward `(row, col + 1)`.
    pub tangent_right: [f32; 2],
    /// Relative tangent handle toward `(row, col - 1)`.
    pub tangent_left: [f32; 2],
    /// Relative tangent handle toward `(row + 1, col)`.
    pub tangent_down: [f32; 2],
    /// Relative tangent handle toward `(row - 1, col)`.
    pub tangent_up: [f32; 2],
}

/// One vertex of a tessellated warp mesh mapping source UV to destination UV (`[0, 1] x [0, 1]`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WarpMeshVertex {
    pub dst_pos: [f32; 2],
    pub src_uv: [f32; 2],
}

/// CPU-tessellated triangle mesh produced by [`MeshWarpGrid`] or [`BezierWarpSpec`].
#[derive(Clone, Debug, PartialEq)]
pub struct TessellatedWarpMesh {
    pub vertices: Vec<WarpMeshVertex>,
    pub indices: Vec<u32>,
}

/// Configurable `rows x cols` bicubic Coons/Catmull-Rom patch control mesh.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshWarpGrid {
    pub rows: u32,
    pub cols: u32,
    /// Row-major array of `(rows + 1) * (cols + 1)` control points.
    pub points: Vec<MeshWarpControlPoint>,
}

impl MeshWarpGrid {
    /// Creates an exact identity `rows x cols` bicubic mesh whose surface evaluates to `(u, v)`.
    pub fn identity(rows: u32, cols: u32) -> Self {
        let r = rows.clamp(1, 32);
        let c = cols.clamp(1, 32);
        let du = 1.0 / (c as f32);
        let dv = 1.0 / (r as f32);
        let mut points = Vec::with_capacity(((r + 1) * (c + 1)) as usize);
        for row in 0..=r {
            let v = (row as f32) * dv;
            for col in 0..=c {
                let u = (col as f32) * du;
                points.push(MeshWarpControlPoint {
                    position: [u, v],
                    tangent_right: [du / 3.0, 0.0],
                    tangent_left: [-du / 3.0, 0.0],
                    tangent_down: [0.0, dv / 3.0],
                    tangent_up: [0.0, -dv / 3.0],
                });
            }
        }
        Self {
            rows: r,
            cols: c,
            points,
        }
    }

    #[inline]
    pub fn point(&self, row: u32, col: u32) -> Option<&MeshWarpControlPoint> {
        let stride = self.cols + 1;
        self.points.get((row * stride + col) as usize)
    }

    #[inline]
    pub fn point_mut(&mut self, row: u32, col: u32) -> Option<&mut MeshWarpControlPoint> {
        let stride = self.cols + 1;
        self.points.get_mut((row * stride + col) as usize)
    }

    /// Recomputes smooth Catmull-Rom tangents across all control points from their positions.
    pub fn recompute_catmull_rom_tangents(&mut self) {
        let r = self.rows;
        let c = self.cols;
        let stride = (c + 1) as usize;
        if self.points.len() != ((r + 1) as usize) * stride {
            return;
        }
        let positions: Vec<[f32; 2]> = self.points.iter().map(|p| p.position).collect();
        let pos = |row: u32, col: u32| positions[(row as usize) * stride + (col as usize)];

        for row in 0..=r {
            for col in 0..=c {
                let p = pos(row, col);
                let prev_x = if col > 0 { pos(row, col - 1) } else { p };
                let next_x = if col < c { pos(row, col + 1) } else { p };
                let prev_y = if row > 0 { pos(row - 1, col) } else { p };
                let next_y = if row < r { pos(row + 1, col) } else { p };

                let tx = if col == 0 {
                    [(next_x[0] - p[0]) / 3.0, (next_x[1] - p[1]) / 3.0]
                } else if col == c {
                    [(p[0] - prev_x[0]) / 3.0, (p[1] - prev_x[1]) / 3.0]
                } else {
                    [(next_x[0] - prev_x[0]) / 6.0, (next_x[1] - prev_x[1]) / 6.0]
                };
                let ty = if row == 0 {
                    [(next_y[0] - p[0]) / 3.0, (next_y[1] - p[1]) / 3.0]
                } else if row == r {
                    [(p[0] - prev_y[0]) / 3.0, (p[1] - prev_y[1]) / 3.0]
                } else {
                    [(next_y[0] - prev_y[0]) / 6.0, (next_y[1] - prev_y[1]) / 6.0]
                };

                let idx = (row as usize) * stride + (col as usize);
                self.points[idx].tangent_right = tx;
                self.points[idx].tangent_left = [-tx[0], -tx[1]];
                self.points[idx].tangent_down = ty;
                self.points[idx].tangent_up = [-ty[0], -ty[1]];
            }
        }
    }

    /// Returns `true` when every control point and active interior tangent matches the exact identity grid within `1e-5`.
    pub fn is_identity(&self) -> bool {
        let id = Self::identity(self.rows, self.cols);
        if self.points.len() != id.points.len() {
            return false;
        }
        let close =
            |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() <= 1e-5 && (a[1] - b[1]).abs() <= 1e-5;
        let stride = (self.cols + 1) as usize;
        for row in 0..=self.rows {
            for col in 0..=self.cols {
                let idx = (row as usize) * stride + (col as usize);
                let a = &self.points[idx];
                let b = &id.points[idx];
                if !close(a.position, b.position) {
                    return false;
                }
                if col < self.cols && !close(a.tangent_right, b.tangent_right) {
                    return false;
                }
                if col > 0 && !close(a.tangent_left, b.tangent_left) {
                    return false;
                }
                if row < self.rows && !close(a.tangent_down, b.tangent_down) {
                    return false;
                }
                if row > 0 && !close(a.tangent_up, b.tangent_up) {
                    return false;
                }
            }
        }
        true
    }

    /// Evaluates the bicubic Coons patch surface at normalized coordinates `(u, v)` in `[0, 1]^2`.
    pub fn evaluate(&self, u: f32, v: f32) -> [f32; 2] {
        let r = self.rows.max(1);
        let c = self.cols.max(1);
        if self.points.len() != ((r + 1) * (c + 1)) as usize {
            return [u, v];
        }
        let uc = u.clamp(0.0, 1.0);
        let vc = v.clamp(0.0, 1.0);
        let gx = uc * (c as f32);
        let gy = vc * (r as f32);
        let col = (gx.floor() as u32).min(c - 1);
        let row = (gy.floor() as u32).min(r - 1);
        let s = (gx - (col as f32)).clamp(0.0, 1.0);
        let t = (gy - (row as f32)).clamp(0.0, 1.0);

        let (Some(p00), Some(p01), Some(p10), Some(p11)) = (
            self.point(row, col),
            self.point(row, col + 1),
            self.point(row + 1, col),
            self.point(row + 1, col + 1),
        ) else {
            return [u, v];
        };

        let top = eval_cubic_bezier(
            p00.position,
            add2(p00.position, p00.tangent_right),
            add2(p01.position, p01.tangent_left),
            p01.position,
            s,
        );
        let bot = eval_cubic_bezier(
            p10.position,
            add2(p10.position, p10.tangent_right),
            add2(p11.position, p11.tangent_left),
            p11.position,
            s,
        );
        let left = eval_cubic_bezier(
            p00.position,
            add2(p00.position, p00.tangent_down),
            add2(p10.position, p10.tangent_up),
            p10.position,
            t,
        );
        let right = eval_cubic_bezier(
            p01.position,
            add2(p01.position, p01.tangent_down),
            add2(p11.position, p11.tangent_up),
            p11.position,
            t,
        );

        coons_blend(
            top,
            bot,
            left,
            right,
            p00.position,
            p01.position,
            p10.position,
            p11.position,
            s,
            t,
        )
    }

    /// Tessellates the grid into a GPU triangle mesh with `subdivisions_per_cell` quads per cell axis.
    pub fn tessellate(&self, subdivisions_per_cell: u32) -> TessellatedWarpMesh {
        let sub = subdivisions_per_cell.clamp(1, 64);
        let nx = (self.cols.max(1) * sub).min(256);
        let ny = (self.rows.max(1) * sub).min(256);
        let is_id = self.is_identity();
        let mut vertices = Vec::with_capacity(((nx + 1) * (ny + 1)) as usize);
        for iy in 0..=ny {
            let v = (iy as f32) / (ny as f32);
            for ix in 0..=nx {
                let u = (ix as f32) / (nx as f32);
                let dst_pos = if is_id { [u, v] } else { self.evaluate(u, v) };
                vertices.push(WarpMeshVertex {
                    dst_pos,
                    src_uv: [u, v],
                });
            }
        }
        let indices = grid_triangle_indices(nx, ny);
        TessellatedWarpMesh { vertices, indices }
    }
}

/// 12-point After Effects-compatible bicubic boundary Bezier Warp (4 corners + 8 edge tangents).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BezierWarpSpec {
    pub top_left: [f32; 2],
    pub top_tangent_left: [f32; 2],
    pub top_tangent_right: [f32; 2],
    pub top_right: [f32; 2],
    pub right_tangent_top: [f32; 2],
    pub right_tangent_bottom: [f32; 2],
    pub bottom_right: [f32; 2],
    pub bottom_tangent_right: [f32; 2],
    pub bottom_tangent_left: [f32; 2],
    pub bottom_left: [f32; 2],
    pub left_tangent_bottom: [f32; 2],
    pub left_tangent_top: [f32; 2],
}

impl Default for BezierWarpSpec {
    fn default() -> Self {
        Self::identity()
    }
}

impl BezierWarpSpec {
    /// Exact identity 12-point Bezier Warp (no distortion, `evaluate(u, v) == [u, v]`).
    pub fn identity() -> Self {
        let t1 = 1.0 / 3.0;
        let t2 = 2.0 / 3.0;
        Self {
            top_left: [0.0, 0.0],
            top_tangent_left: [t1, 0.0],
            top_tangent_right: [t2, 0.0],
            top_right: [1.0, 0.0],
            right_tangent_top: [1.0, t1],
            right_tangent_bottom: [1.0, t2],
            bottom_right: [1.0, 1.0],
            bottom_tangent_right: [t2, 1.0],
            bottom_tangent_left: [t1, 1.0],
            bottom_left: [0.0, 1.0],
            left_tangent_bottom: [0.0, t2],
            left_tangent_top: [0.0, t1],
        }
    }

    pub fn is_identity(&self) -> bool {
        let id = Self::identity();
        let pairs = [
            (self.top_left, id.top_left),
            (self.top_tangent_left, id.top_tangent_left),
            (self.top_tangent_right, id.top_tangent_right),
            (self.top_right, id.top_right),
            (self.right_tangent_top, id.right_tangent_top),
            (self.right_tangent_bottom, id.right_tangent_bottom),
            (self.bottom_right, id.bottom_right),
            (self.bottom_tangent_right, id.bottom_tangent_right),
            (self.bottom_tangent_left, id.bottom_tangent_left),
            (self.bottom_left, id.bottom_left),
            (self.left_tangent_bottom, id.left_tangent_bottom),
            (self.left_tangent_top, id.left_tangent_top),
        ];
        pairs
            .iter()
            .all(|(a, b)| (a[0] - b[0]).abs() <= 1e-5 && (a[1] - b[1]).abs() <= 1e-5)
    }

    /// Evaluates the 12-point bicubic Coons patch at `(u, v) in [0, 1]^2`.
    pub fn evaluate(&self, u: f32, v: f32) -> [f32; 2] {
        let s = u.clamp(0.0, 1.0);
        let t = v.clamp(0.0, 1.0);
        let top = eval_cubic_bezier(
            self.top_left,
            self.top_tangent_left,
            self.top_tangent_right,
            self.top_right,
            s,
        );
        let bot = eval_cubic_bezier(
            self.bottom_left,
            self.bottom_tangent_left,
            self.bottom_tangent_right,
            self.bottom_right,
            s,
        );
        let left = eval_cubic_bezier(
            self.top_left,
            self.left_tangent_top,
            self.left_tangent_bottom,
            self.bottom_left,
            t,
        );
        let right = eval_cubic_bezier(
            self.top_right,
            self.right_tangent_top,
            self.right_tangent_bottom,
            self.bottom_right,
            t,
        );
        coons_blend(
            top,
            bot,
            left,
            right,
            self.top_left,
            self.top_right,
            self.bottom_left,
            self.bottom_right,
            s,
            t,
        )
    }

    /// Converts this 12-point Bezier Warp into an equivalent 1x1 [`MeshWarpGrid`].
    pub fn to_mesh_warp_grid(&self) -> MeshWarpGrid {
        MeshWarpGrid {
            rows: 1,
            cols: 1,
            points: vec![
                MeshWarpControlPoint {
                    position: self.top_left,
                    tangent_right: sub2(self.top_tangent_left, self.top_left),
                    tangent_left: [0.0, 0.0],
                    tangent_down: sub2(self.left_tangent_top, self.top_left),
                    tangent_up: [0.0, 0.0],
                },
                MeshWarpControlPoint {
                    position: self.top_right,
                    tangent_right: [0.0, 0.0],
                    tangent_left: sub2(self.top_tangent_right, self.top_right),
                    tangent_down: sub2(self.right_tangent_top, self.top_right),
                    tangent_up: [0.0, 0.0],
                },
                MeshWarpControlPoint {
                    position: self.bottom_left,
                    tangent_right: sub2(self.bottom_tangent_left, self.bottom_left),
                    tangent_left: [0.0, 0.0],
                    tangent_down: [0.0, 0.0],
                    tangent_up: sub2(self.left_tangent_bottom, self.bottom_left),
                },
                MeshWarpControlPoint {
                    position: self.bottom_right,
                    tangent_right: [0.0, 0.0],
                    tangent_left: sub2(self.bottom_tangent_right, self.bottom_right),
                    tangent_down: [0.0, 0.0],
                    tangent_up: sub2(self.right_tangent_bottom, self.bottom_right),
                },
            ],
        }
    }

    /// Tessellates the 12-point patch into a GPU triangle mesh (`subdivisions x subdivisions` quads).
    pub fn tessellate(&self, subdivisions: u32) -> TessellatedWarpMesh {
        let sub = subdivisions.clamp(1, 128);
        let is_id = self.is_identity();
        let mut vertices = Vec::with_capacity(((sub + 1) * (sub + 1)) as usize);
        for iy in 0..=sub {
            let v = (iy as f32) / (sub as f32);
            for ix in 0..=sub {
                let u = (ix as f32) / (sub as f32);
                let dst_pos = if is_id { [u, v] } else { self.evaluate(u, v) };
                vertices.push(WarpMeshVertex {
                    dst_pos,
                    src_uv: [u, v],
                });
            }
        }
        TessellatedWarpMesh {
            vertices,
            indices: grid_triangle_indices(sub, sub),
        }
    }
}

#[inline]
fn add2(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] + b[0], a[1] + b[1]]
}

#[inline]
fn sub2(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

#[inline]
fn eval_cubic_bezier(p0: [f32; 2], p1: [f32; 2], p2: [f32; 2], p3: [f32; 2], t: f32) -> [f32; 2] {
    let u = 1.0 - t;
    let u2 = u * u;
    let t2 = t * t;
    let b0 = u2 * u;
    let b1 = 3.0 * u2 * t;
    let b2 = 3.0 * u * t2;
    let b3 = t2 * t;
    [
        b0 * p0[0] + b1 * p1[0] + b2 * p2[0] + b3 * p3[0],
        b0 * p0[1] + b1 * p1[1] + b2 * p2[1] + b3 * p3[1],
    ]
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn coons_blend(
    top: [f32; 2],
    bot: [f32; 2],
    left: [f32; 2],
    right: [f32; 2],
    p00: [f32; 2],
    p01: [f32; 2],
    p10: [f32; 2],
    p11: [f32; 2],
    s: f32,
    t: f32,
) -> [f32; 2] {
    let ms = 1.0 - s;
    let mt = 1.0 - t;
    let bx = ms * mt * p00[0] + s * mt * p01[0] + ms * t * p10[0] + s * t * p11[0];
    let by = ms * mt * p00[1] + s * mt * p01[1] + ms * t * p10[1] + s * t * p11[1];
    [
        mt * top[0] + t * bot[0] + ms * left[0] + s * right[0] - bx,
        mt * top[1] + t * bot[1] + ms * left[1] + s * right[1] - by,
    ]
}

fn grid_triangle_indices(nx: u32, ny: u32) -> Vec<u32> {
    let stride = nx + 1;
    let mut indices = Vec::with_capacity((nx * ny * 6) as usize);
    for iy in 0..ny {
        for ix in 0..nx {
            let i00 = iy * stride + ix;
            let i10 = i00 + 1;
            let i01 = i00 + stride;
            let i11 = i01 + 1;
            indices.extend_from_slice(&[i00, i10, i11, i00, i11, i01]);
        }
    }
    indices
}

// ---------------------------------------------------------------------------
// Liquify Brushes & Deterministic Displacement Field Baking
// ---------------------------------------------------------------------------

/// Supported Liquify distortion brush modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LiquifyBrush {
    Push,
    Bloat,
    Pucker,
    TwirlCw,
    TwirlCcw,
    Reconstruct,
}

/// One deterministic Liquify brush stroke in normalized `[0, 1]` UV coordinates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiquifyStroke {
    pub brush: LiquifyBrush,
    /// Ordered stroke control points in normalized `[0, 1]` UV coordinates.
    pub points: Vec<[f32; 2]>,
    /// Brush radius relative to image height (`> 0.0`, e.g. `0.15`).
    pub radius: f32,
    /// Brush strength in `[0.0, 1.0]`.
    pub pressure: f32,
    /// Edge softness in `[0.0, 1.0]` (`0.0` = hard edge, `1.0` = smooth falloff from center).
    pub feather: f32,
}

/// Complete Liquify specification baked deterministically into a 2D displacement field.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiquifySpec {
    /// Width of the baked displacement grid (default `128`).
    pub grid_width: u32,
    /// Height of the baked displacement grid (default `72`).
    pub grid_height: u32,
    /// Ordered stroke list baked in sequence.
    pub strokes: Vec<LiquifyStroke>,
    /// Global keyframeable distortion multiplier (`1.0` = 100%).
    pub distortion_scale: f32,
}

impl Default for LiquifySpec {
    fn default() -> Self {
        Self {
            grid_width: 128,
            grid_height: 72,
            strokes: Vec::new(),
            distortion_scale: 1.0,
        }
    }
}

/// Baked 2D backward-mapping UV displacement field (`sample_uv = uv + offset * distortion_scale`).
#[derive(Clone, Debug, PartialEq)]
pub struct LiquifyField {
    pub width: u32,
    pub height: u32,
    /// Row-major `(du, dv)` normalized UV offsets of length `width * height`.
    pub offsets: Vec<[f32; 2]>,
    pub distortion_scale: f32,
}

impl LiquifyField {
    /// Returns true if all displacements are effectively zero.
    pub fn is_identity(&self) -> bool {
        if self.distortion_scale.abs() <= 1e-6 {
            return true;
        }
        self.offsets
            .iter()
            .all(|o| o[0].abs() <= 1e-6 && o[1].abs() <= 1e-6)
    }

    /// Maximum UV displacement magnitude across the grid.
    pub fn max_magnitude(&self) -> f32 {
        self.offsets
            .iter()
            .map(|o| (o[0] * o[0] + o[1] * o[1]).sqrt())
            .fold(0.0_f32, f32::max)
            * self.distortion_scale.abs()
    }
}

/// Deterministically bakes a list of [`LiquifyStroke`]s into a 2D [`LiquifyField`].
///
/// `aspect` is `layer_width / layer_height` (`> 0.0`) so circular brushes stay round in pixel space.
pub fn bake_liquify_field(spec: &LiquifySpec, aspect: f32) -> LiquifyField {
    let gw = spec.grid_width.clamp(8, 1024);
    let gh = spec.grid_height.clamp(8, 1024);
    let aspect = if aspect.is_finite() && aspect > 1e-3 {
        aspect
    } else {
        1.0
    };
    let scale = if spec.distortion_scale.is_finite() {
        spec.distortion_scale
    } else {
        1.0
    };
    let mut offsets = vec![[0.0_f32, 0.0_f32]; (gw as usize) * (gh as usize)];

    for stroke in &spec.strokes {
        if stroke.points.is_empty() {
            continue;
        }
        let radius = if stroke.radius.is_finite() {
            stroke.radius.clamp(1e-3, 2.0)
        } else {
            0.1
        };
        let pressure = if stroke.pressure.is_finite() {
            stroke.pressure.clamp(0.0, 1.0)
        } else {
            0.5
        };
        if pressure <= 0.0 {
            continue;
        }
        let feather = if stroke.feather.is_finite() {
            stroke.feather.clamp(0.0, 1.0)
        } else {
            0.5
        };

        if stroke.points.len() == 1 {
            apply_liquify_dab(
                &mut offsets,
                gw,
                gh,
                aspect,
                stroke.brush,
                stroke.points[0],
                [0.0, 0.0],
                radius,
                pressure,
                feather,
            );
            continue;
        }

        let spacing = (radius * 0.2).max(1.0 / (gw.max(gh) as f32));
        for seg in stroke.points.windows(2) {
            let a = seg[0];
            let b = seg[1];
            let dx = (b[0] - a[0]) * aspect;
            let dy = b[1] - a[1];
            let dist = dx.hypot(dy);
            let steps = ((dist / spacing).ceil() as u32).clamp(1, 512);
            let step_uv = [
                (b[0] - a[0]) / (steps as f32),
                (b[1] - a[1]) / (steps as f32),
            ];
            for s in 1..=steps {
                let t = (s as f32) / (steps as f32);
                let center = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
                apply_liquify_dab(
                    &mut offsets,
                    gw,
                    gh,
                    aspect,
                    stroke.brush,
                    center,
                    step_uv,
                    radius,
                    pressure,
                    feather,
                );
            }
        }
    }

    // Final NaN/Inf sanitization.
    for o in &mut offsets {
        if !o[0].is_finite() {
            o[0] = 0.0;
        }
        if !o[1].is_finite() {
            o[1] = 0.0;
        }
        o[0] = o[0].clamp(-2.0, 2.0);
        o[1] = o[1].clamp(-2.0, 2.0);
    }

    LiquifyField {
        width: gw,
        height: gh,
        offsets,
        distortion_scale: scale,
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_liquify_dab(
    offsets: &mut [[f32; 2]],
    gw: u32,
    gh: u32,
    aspect: f32,
    brush: LiquifyBrush,
    center: [f32; 2],
    step_delta: [f32; 2],
    radius: f32,
    pressure: f32,
    feather: f32,
) {
    let inv_gw = 1.0 / (gw as f32);
    let inv_gh = 1.0 / (gh as f32);
    let rx_uv = radius / aspect;
    let ry_uv = radius;

    let min_x = (((center[0] - rx_uv) * (gw as f32)).floor() as i32).clamp(0, gw as i32 - 1) as u32;
    let max_x = (((center[0] + rx_uv) * (gw as f32)).ceil() as i32).clamp(0, gw as i32 - 1) as u32;
    let min_y = (((center[1] - ry_uv) * (gh as f32)).floor() as i32).clamp(0, gh as i32 - 1) as u32;
    let max_y = (((center[1] + ry_uv) * (gh as f32)).ceil() as i32).clamp(0, gh as i32 - 1) as u32;

    for y in min_y..=max_y {
        let v = ((y as f32) + 0.5) * inv_gh;
        let dy = v - center[1];
        for x in min_x..=max_x {
            let u = ((x as f32) + 0.5) * inv_gw;
            let dx_uv = u - center[0];
            let dx_iso = dx_uv * aspect;
            let dist = dx_iso.hypot(dy);
            let r = dist / radius;
            if r >= 1.0 {
                continue;
            }
            let w = liquify_brush_falloff(r, feather);
            if w <= 0.0 {
                continue;
            }
            let idx = (y as usize) * (gw as usize) + (x as usize);
            let cur = offsets[idx];
            match brush {
                LiquifyBrush::Push => {
                    // Backward warp: to push image forward by +step_delta, sample from -step_delta.
                    offsets[idx] = [
                        cur[0] - step_delta[0] * w * pressure,
                        cur[1] - step_delta[1] * w * pressure,
                    ];
                }
                LiquifyBrush::Bloat => {
                    // Bloat expands outward: sample closer to center.
                    let strength = 0.45 * w * pressure;
                    offsets[idx] = [cur[0] - dx_uv * strength, cur[1] - dy * strength];
                }
                LiquifyBrush::Pucker => {
                    // Pucker pinches inward: sample farther from center.
                    let strength = 0.45 * w * pressure;
                    offsets[idx] = [cur[0] + dx_uv * strength, cur[1] + dy * strength];
                }
                LiquifyBrush::TwirlCw | LiquifyBrush::TwirlCcw => {
                    let sign = if brush == LiquifyBrush::TwirlCw {
                        -1.0_f32
                    } else {
                        1.0_f32
                    };
                    let theta = sign * 0.65 * w * pressure;
                    let (s, c) = theta.sin_cos();
                    let rot_x = c * dx_iso - s * dy;
                    let rot_y = s * dx_iso + c * dy;
                    let du = (rot_x - dx_iso) / aspect;
                    let dv = rot_y - dy;
                    offsets[idx] = [cur[0] + du, cur[1] + dv];
                }
                LiquifyBrush::Reconstruct => {
                    let keep = (1.0 - w * pressure).clamp(0.0, 1.0);
                    offsets[idx] = [cur[0] * keep, cur[1] * keep];
                }
            }
        }
    }
}

#[inline]
fn liquify_brush_falloff(r: f32, feather: f32) -> f32 {
    if r >= 1.0 {
        return 0.0;
    }
    let core = (1.0 - feather).clamp(0.0, 0.999);
    if r <= core {
        return 1.0;
    }
    let t = ((r - core) / (1.0 - core)).clamp(0.0, 1.0);
    // Smooth cosine/cubic C1 bell falloff
    let u = 1.0 - t;
    u * u * (3.0 - 2.0 * u)
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn make_l_shaped_character_alpha(w: u32, h: u32) -> Vec<u8> {
        let mut alpha = vec![0u8; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                // Vertical torso: x in [24..56], y in [20..108]
                let in_torso = (24..56).contains(&x) && (20..108).contains(&y);
                // Extended horizontal arm: x in [52..112], y in [34..54]
                let in_arm = (52..112).contains(&x) && (34..54).contains(&y);
                if in_torso || in_arm {
                    alpha[(y * w + x) as usize] = 255;
                }
            }
        }
        alpha
    }

    #[test]
    fn delaunay_silhouette_is_watertight_and_zero_degenerate() {
        let w = 128;
        let h = 128;
        let alpha = make_l_shaped_character_alpha(w, h);
        let cfg = PuppetMeshConfig {
            expansion_px: 2.0,
            density: 14,
            alpha_threshold: 0.1,
        };
        let mesh = triangulate_alpha_silhouette(&alpha, w, h, &cfg).unwrap();
        assert!(
            mesh.triangles.len() >= 40,
            "expected rich mesh, got {} tris",
            mesh.triangles.len()
        );
        assert!(
            mesh.is_watertight_manifold(),
            "silhouette mesh must be watertight manifold with zero inverted/degenerate triangles"
        );
        // Verify exact boundary containment: every vertex stays inside image bounds and near foreground.
        let ([min_x, min_y], [max_x, max_y]) = mesh.bounds();
        assert!(
            min_x >= 18.0 && max_x <= 118.0,
            "x bounds out of silhouette: {min_x}..{max_x}"
        );
        assert!(
            min_y >= 14.0 && max_y <= 114.0,
            "y bounds out of silhouette: {min_y}..{max_y}"
        );
        // Verify concavity (lower-right area under the arm) has no triangles bridging across empty space.
        for &tri in &mesh.triangles {
            let cx = (mesh.vertices[tri[0] as usize].rest_pos[0]
                + mesh.vertices[tri[1] as usize].rest_pos[0]
                + mesh.vertices[tri[2] as usize].rest_pos[0])
                / 3.0;
            let cy = (mesh.vertices[tri[0] as usize].rest_pos[1]
                + mesh.vertices[tri[1] as usize].rest_pos[1]
                + mesh.vertices[tri[2] as usize].rest_pos[1])
                / 3.0;
            assert!(
                !(cx > 68.0 && cy > 68.0),
                "found exterior triangle centroid ({cx}, {cy}) inside concavity"
            );
        }
    }

    #[test]
    fn arap_pins_deform_accurately_with_starch_bend_and_overlap_zero_nan() {
        let w = 128;
        let h = 128;
        let alpha = make_l_shaped_character_alpha(w, h);
        let mesh =
            triangulate_alpha_silhouette(&alpha, w, h, &PuppetMeshConfig::default()).unwrap();

        let pins = vec![
            PuppetPin::position("torso_top", [40.0, 30.0], [40.0, 30.0]),
            PuppetPin::position("torso_bot", [40.0, 96.0], [40.0, 96.0]),
            PuppetPin::starch("torso_starch", [40.0, 64.0], 5.0, 32.0),
            PuppetPin::bend("elbow_bend", [72.0, 44.0], 25.0, 1.05),
            // Drag hand across the torso!
            PuppetPin::position("hand", [104.0, 44.0], [42.0, 72.0]),
            PuppetPin::overlap("hand_front", [104.0, 44.0], 10.0, 40.0),
            PuppetPin::overlap("torso_back", [40.0, 72.0], -5.0, 40.0),
        ];

        // Verify unified property roundtrip on pins.
        let props: HashMap<String, PropertyValue> = pins
            .iter()
            .flat_map(PuppetPin::to_unified_properties)
            .collect();
        assert_eq!(
            pins[4].with_evaluated_properties(&props).target_pos,
            [42.0, 72.0]
        );

        let mut solver = PuppetArapSolver::new(mesh.clone(), &pins);
        let deformed = solver.solve(&pins, 14);
        assert_eq!(deformed.vertices.len(), mesh.vertices.len());
        for v in &deformed.vertices {
            assert!(v.pos[0].is_finite() && v.pos[1].is_finite() && v.overlap_z.is_finite());
        }

        // Nearest vertex to hand rest_pos should move close to [42, 72] and have positive overlap_z.
        let (hand_idx, _) = mesh
            .vertices
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                let da = (a.rest_pos[0] - 104.0).hypot(a.rest_pos[1] - 44.0);
                let db = (b.rest_pos[0] - 104.0).hypot(b.rest_pos[1] - 44.0);
                da.total_cmp(&db)
            })
            .unwrap();
        let hand_v = deformed.vertices[hand_idx];
        assert!(
            (hand_v.pos[0] - 42.0).hypot(hand_v.pos[1] - 72.0) < 8.0,
            "hand vertex did not track position pin: {:?}",
            hand_v.pos
        );
        assert!(
            hand_v.overlap_z > 5.0,
            "hand overlap_z should be positive foreground, got {}",
            hand_v.overlap_z
        );

        // Extreme stress test: overlapping pins + NaN/huge targets must still produce zero NaN/Inf.
        let extreme_pins = vec![
            PuppetPin::position("p0", [40.0, 40.0], [50_000.0, -50_000.0]),
            PuppetPin::position("p1", [40.0, 40.0], [-50_000.0, 50_000.0]),
            PuppetPin::position("p2", [100.0, 44.0], [f32::NAN, f32::INFINITY]),
        ];
        let extreme = solver.solve(&extreme_pins, 8);
        for v in &extreme.vertices {
            assert!(
                v.pos[0].is_finite() && v.pos[1].is_finite() && v.overlap_z.is_finite(),
                "extreme pin drag produced non-finite vertex: {v:?}"
            );
        }
    }

    #[test]
    fn mesh_warp_and_bezier_warp_identity_are_exact() {
        let grid = MeshWarpGrid::identity(4, 5);
        assert!(grid.is_identity());
        let bez = BezierWarpSpec::identity();
        assert!(bez.is_identity());
        assert!(bez.to_mesh_warp_grid().is_identity());

        for iy in 0..=20 {
            let v = (iy as f32) / 20.0;
            for ix in 0..=20 {
                let u = (ix as f32) / 20.0;
                let g = grid.evaluate(u, v);
                let b = bez.evaluate(u, v);
                assert!((g[0] - u).abs() < 1e-6 && (g[1] - v).abs() < 1e-6);
                assert!((b[0] - u).abs() < 1e-6 && (b[1] - v).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn liquify_strokes_bake_deterministically_and_reconstruct() {
        let spec_distort = LiquifySpec {
            grid_width: 64,
            grid_height: 64,
            strokes: vec![
                LiquifyStroke {
                    brush: LiquifyBrush::Push,
                    points: vec![[0.25, 0.5], [0.55, 0.5]],
                    radius: 0.2,
                    pressure: 0.8,
                    feather: 0.5,
                },
                LiquifyStroke {
                    brush: LiquifyBrush::Bloat,
                    points: vec![[0.5, 0.5]],
                    radius: 0.25,
                    pressure: 0.7,
                    feather: 0.6,
                },
                LiquifyStroke {
                    brush: LiquifyBrush::TwirlCw,
                    points: vec![[0.5, 0.5]],
                    radius: 0.25,
                    pressure: 0.6,
                    feather: 0.5,
                },
            ],
            distortion_scale: 1.0,
        };
        let f1 = bake_liquify_field(&spec_distort, 1.0);
        let f2 = bake_liquify_field(&spec_distort, 1.0);
        assert_eq!(f1, f2, "Liquify bake must be bit-deterministic");
        assert!(f1.max_magnitude() > 0.05);

        // Full reconstruct stroke over the entire field restores identity.
        let mut spec_recon = spec_distort;
        spec_recon.strokes.push(LiquifyStroke {
            brush: LiquifyBrush::Reconstruct,
            points: vec![[0.5, 0.5]],
            radius: 1.5,
            pressure: 1.0,
            feather: 0.0,
        });
        let reconstructed = bake_liquify_field(&spec_recon, 1.0);
        assert!(
            reconstructed.is_identity(),
            "Reconstruct brush must restore identity field, max_mag={}",
            reconstructed.max_magnitude()
        );
    }

    #[test]
    fn starch_pin_increases_local_rigidity_and_1000_tri_solver_uses_ldlt() {
        let mesh = PuppetMesh::from_grid(1920, 1080, 24, 22);
        assert!(mesh.triangles.len() >= 1000);
        assert!(mesh.is_watertight_manifold());

        let base_pins = vec![
            PuppetPin::position("left", [200.0, 540.0], [200.0, 540.0]),
            PuppetPin::position("mid", [960.0, 540.0], [960.0, 540.0]),
            PuppetPin::position("right", [1720.0, 540.0], [1720.0, 740.0]),
        ];
        let mut solver_soft = PuppetArapSolver::new(mesh.clone(), &base_pins);
        assert!(
            solver_soft.ldlt.is_some(),
            "1,000-triangle mesh should pre-factor via RCM Skyline LDLT"
        );
        let soft = solver_soft.solve(&base_pins, 10);

        let mut stiff_pins = base_pins;
        stiff_pins.push(PuppetPin::starch(
            "stiff_zone",
            [1340.0, 540.0],
            25.0,
            320.0,
        ));
        let mut solver_stiff = PuppetArapSolver::new(mesh.clone(), &stiff_pins);
        let stiff = solver_stiff.solve(&stiff_pins, 10);

        // Measure curvature/bending difference across the starched region.
        let mut diff_sum = 0.0_f32;
        for (a, b) in soft.vertices.iter().zip(stiff.vertices.iter()) {
            assert!(a.pos[0].is_finite() && b.pos[0].is_finite());
            diff_sum += (a.pos[0] - b.pos[0]).hypot(a.pos[1] - b.pos[1]);
        }
        assert!(
            diff_sum > 50.0,
            "Starch pin should measurably alter mesh stiffness response, got total diff {diff_sum}"
        );
    }
}
