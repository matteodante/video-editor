//! The rasterized share of a layer's mask stack: every mask [`MaskSet::inline`] leaves to it, expanded, feathered,
//! inverted, faded and met by its boolean mode, top first, as one coverage picture the layer pass reads.
//!
//! A mask's shape covers a pixel by `clamp(sd + expansion + 0.5, 0, 1)`, `sd` the signed distance from the pixel's
//! centre to the boundary of the region its outline fills by the non-zero rule, positive inside. With no expansion
//! that is the pixel's share of a straight edge through it; an expansion moves the edge out (positive) or in
//! (negative) by that many canvas pixels, a signed-distance offset, so corners round as they grow. The boundary
//! ([`boundary`]) is the outline cut where it crosses itself, less the pieces with the region on both sides, so loops
//! that overlap leave no seam. A feathered shape is then blurred (a Gaussian, sigma the feather, the canvas edge
//! held). [`MaskShape::own`] and [`combine_mask`] finish the stack as plain coverage, the same here and in WGSL.
//!
//! The canvas is cut into 32-pixel tiles. A tile no boundary piece comes within reach of (`|expansion| + 1` pixels)
//! is wholly inside or outside. The others list the pieces in reach: the shader measures the distance to each and
//! counts their crossings left of the pixel on its row, from that row's parity at the tile's left edge, which the CPU
//! counts from the pieces the tile does not list. A pass draws its tiles as quads: those some piece reaches (or every
//! tile, when the pass reads a picture below it) through the shader, the others at the flat coverage the CPU meets
//! from their inside or outside, and none where that is 0.

use super::{FULL_TRIANGLE_WGSL, Picture, pipeline, pipeline_at, texture_entry, uniform_entry};
use crate::pool::TexturePool;
use editor_types::compose::{MaskCoverage, MaskSet, MaskShape, combine_mask};
use editor_types::layer::MaskBooleanMode;
use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

/// The side of a tile in pixels: at most 32, a tile's row parities being the bits of one word.
const TILE: u32 = 32;
/// Coverage in `[0, 1]` needs no more than a half float: its step under 1 is 2^-11, an eighth of an 8-bit LSB.
const COVERAGE: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;
/// How every coverage picture is made: drawn, read by the next pass, and copied out (as the coverage always could).
const USAGE: wgpu::TextureUsages = wgpu::TextureUsages::RENDER_ATTACHMENT
    .union(wgpu::TextureUsages::TEXTURE_BINDING)
    .union(wgpu::TextureUsages::COPY_SRC);
const RUN_WORDS: usize = 8 + 8 * 8;

const MASKS_WGSL: &str = r#"
struct Mask {
    // x: its first tile; y: the boolean mode (0 add, 1 subtract, 2 intersect, 3 difference); z: 1 when its coverage
    // is `feathered`'s; w: 1 when its opacity applies (a filled mask)
    ints: vec4u,
    // x: expansion in pixels; y: opacity; z: 1 inverted
    floats: vec4f,
}
struct Run {
    // x: the masks this pass meets; y: 1 when it starts the stack; z: tiles across
    info: vec4u,
    // xy: the canvas's size
    canvas: vec4u,
    masks: array<Mask, 8>,
}
@group(0) @binding(0) var<storage, read> pieces: array<vec4f>;
@group(0) @binding(1) var<storage, read> tiles: array<vec4u>;
@group(0) @binding(2) var<storage, read> refs: array<u32>;
@group(0) @binding(3) var<uniform> run: Run;
@group(0) @binding(4) var above: texture_2d<f32>;
@group(0) @binding(5) var feathered: texture_2d<f32>;

// How much of the pixel the mask's shape covers, expanded.
fn shape(m: Mask, pixel: vec2u) -> f32 {
    let p = vec2f(pixel) + 0.5;
    let t = tiles[m.ints.x + (pixel.y / TILE) * run.info.z + pixel.x / TILE];
    var inside = ((t.z >> (pixel.y % TILE)) & 1u) == 1u;
    if (t.y == 0u) {
        return select(0.0, 1.0, inside);
    }
    var nearest = 3.0e38;
    for (var i = 0u; i < t.y; i++) {
        let s = pieces[refs[t.x + i]];
        let a = s.xy;
        let ab = s.zw - a;
        let ap = p - a;
        let along = clamp(dot(ap, ab) / dot(ab, ab), 0.0, 1.0);
        let off = ap - ab * along;
        nearest = min(nearest, dot(off, off));
        if ((a.y <= p.y) != (s.w <= p.y)) {
            let x = a.x + (p.y - a.y) * ab.x / ab.y;
            if (x < p.x) {
                inside = !inside;
            }
        }
    }
    let distance = sqrt(nearest);
    return clamp(select(-distance, distance, inside) + m.floats.x + 0.5, 0.0, 1.0);
}

// `MaskShape::own`.
fn own(m: Mask, cover: f32) -> f32 {
    var c = select(cover, 1.0 - cover, m.floats.z > 0.5);
    if (m.ints.w == 1u) {
        c *= clamp(m.floats.y, 0.0, 1.0);
    }
    return c;
}

// `combine_mask`.
fn meet(above: f32, first: bool, mode: u32, own: f32) -> f32 {
    if (first) {
        return select(own, 1.0 - own, mode == 1u);
    }
    switch mode {
        case 0u: { return min(above + own, 1.0); }
        case 1u: { return max(above - own, 0.0); }
        case 2u: { return above * own; }
        default: { return abs(above - own); }
    }
}

@fragment
fn fs(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let pixel = vec2u(position.xy);
    var first = run.info.y == 1u;
    var c = 0.0;
    if (!first) {
        c = textureLoad(above, vec2i(pixel), 0).r;
    }
    for (var k = 0u; k < run.info.x; k++) {
        let m = run.masks[k];
        var cover: f32;
        if (m.ints.z == 1u) {
            cover = textureLoad(feathered, vec2i(pixel), 0).r;
        } else {
            cover = shape(m, pixel);
        }
        c = meet(c, first, m.ints.y, own(m, cover));
        first = false;
    }
    return vec4f(c, 0.0, 0.0, 1.0);
}

struct Tile {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) value: f32,
}

// Corner `corner` (a strip: 0 top left, 1 top right, 2 bottom left, 3 bottom right) of the tile `tile`
// (across, then down), clipped to the canvas, carrying the tile's flat coverage `value`.
@vertex
fn tile_vs(@builtin(vertex_index) corner: u32, @location(0) tile: u32, @location(1) value: f32) -> Tile {
    let size = vec2f(run.canvas.xy);
    let at = vec2f(f32(tile % run.info.z), f32(tile / run.info.z));
    let pixel = min((at + vec2f(f32(corner & 1u), f32(corner >> 1u))) * f32(TILE), size);
    return Tile(vec4f(pixel / size * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0), value);
}

// A tile no piece reaches: the same coverage at every pixel.
@fragment
fn flat(t: Tile) -> @location(0) vec4f {
    return vec4f(t.value, 0.0, 0.0, 1.0);
}

// The first mask's shape alone, for its feather to blur.
@fragment
fn sdf(@builtin(position) position: vec4f) -> @location(0) vec4f {
    return vec4f(shape(run.masks[0], vec2u(position.xy)), 0.0, 0.0, 1.0);
}
"#;

const BLUR_WGSL: &str = r#"
struct Blur {
    // x: 1 vertical; y: sigma; z: radius
    params: vec4f,
}
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var<uniform> blur: Blur;

// A Gaussian along one axis, the canvas edge held.
@fragment
fn fs(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let size = vec2i(textureDimensions(source));
    let here = vec2i(position.xy);
    let step = select(vec2i(1, 0), vec2i(0, 1), blur.params.x > 0.5);
    let sigma = blur.params.y;
    let radius = i32(blur.params.z);
    var sum = 0.0;
    var weights = 0.0;
    for (var i = -radius; i <= radius; i++) {
        let w = exp(-f32(i * i) / (2.0 * sigma * sigma));
        weights += w;
        sum += w * textureLoad(source, clamp(here + step * i, vec2i(0), size - 1), 0).r;
    }
    return vec4f(sum / weights, 0.0, 0.0, 1.0);
}
"#;

/// The pieces of `segments` (closed outlines, flattened) that bound the region they fill by the non-zero rule: each
/// segment cut where another crosses or touches it, kept where the region is on exactly one side, once.
pub fn boundary(segments: &[[f32; 4]]) -> Vec<[f32; 4]> {
    let segs: Vec<[f64; 4]> = segments
        .iter()
        .map(|s| s.map(f64::from))
        .filter(|s| s[0] != s[2] || s[1] != s[3])
        .collect();
    let mut cuts: Vec<Vec<(f64, [f64; 2])>> = vec![Vec::new(); segs.len()];
    let min_x = |s: &[f64; 4]| s[0].min(s[2]);
    let mut order: Vec<usize> = (0..segs.len()).collect();
    order.sort_by(|&a, &b| min_x(&segs[a]).total_cmp(&min_x(&segs[b])));
    let mut active: Vec<usize> = Vec::new();
    for &i in &order {
        let s = segs[i];
        active.retain(|&j| segs[j][0].max(segs[j][2]) >= min_x(&s));
        for &j in &active {
            let o = segs[j];
            if s[1].min(s[3]) <= o[1].max(o[3]) && o[1].min(o[3]) <= s[1].max(s[3]) {
                cut((i, &s), (j, &o), &mut cuts);
            }
        }
        active.push(i);
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (s, mut at) in segs.iter().zip(cuts) {
        at.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut points = vec![[s[0], s[1]]];
        points.extend(at.into_iter().map(|(_, p)| p));
        points.push([s[2], s[3]]);
        for pair in points.windows(2) {
            let (p, q) = (pair[0], pair[1]);
            let piece = [p[0] as f32, p[1] as f32, q[0] as f32, q[1] as f32];
            if piece[0] == piece[2] && piece[1] == piece[3] {
                continue;
            }
            let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
            let len = dx.hypot(dy);
            let eps = 1e-4_f64.min(len / 4.0);
            let mid = [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0];
            let normal = [-dy / len * eps, dx / len * eps];
            let left = winding([mid[0] + normal[0], mid[1] + normal[1]], &segs);
            let right = winding([mid[0] - normal[0], mid[1] - normal[1]], &segs);
            if (left == 0) == (right == 0) {
                continue;
            }
            let key = {
                let (a, b) = ([piece[0], piece[1]], [piece[2], piece[3]]);
                let (a, b) = if (a[0], a[1]) <= (b[0], b[1]) {
                    (a, b)
                } else {
                    (b, a)
                };
                [a[0], a[1], b[0], b[1]].map(f32::to_bits)
            };
            if seen.insert(key) {
                out.push(piece);
            }
        }
    }
    out
}

/// Where `s` (index `i`) and `o` (index `j`) cross or touch, recorded on each as a parameter along it and the shared
/// point (a vertex where one ends on the other), so both are cut at the same place.
fn cut((i, s): (usize, &[f64; 4]), (j, o): (usize, &[f64; 4]), cuts: &mut [Vec<(f64, [f64; 2])>]) {
    const EPS: f64 = 1e-9;
    let cross = |a: [f64; 2], b: [f64; 2]| a[0] * b[1] - a[1] * b[0];
    let (p, r) = ([s[0], s[1]], [s[2] - s[0], s[3] - s[1]]);
    let (q, w) = ([o[0], o[1]], [o[2] - o[0], o[3] - o[1]]);
    let qp = [q[0] - p[0], q[1] - p[1]];
    let rxw = cross(r, w);
    let (r_len, w_len) = (r[0].hypot(r[1]), w[0].hypot(w[1]));
    if rxw.abs() <= 1e-12 * r_len * w_len {
        if cross(qp, r).abs() > EPS * r_len {
            return;
        }
        let on = |base: [f64; 2], dir: [f64; 2], pt: [f64; 2]| {
            let len2 = dir[0] * dir[0] + dir[1] * dir[1];
            ((pt[0] - base[0]) * dir[0] + (pt[1] - base[1]) * dir[1]) / len2
        };
        for pt in [q, [o[2], o[3]]] {
            let t = on(p, r, pt);
            if t > EPS && t < 1.0 - EPS {
                cuts[i].push((t, pt));
            }
        }
        for pt in [p, [s[2], s[3]]] {
            let u = on(q, w, pt);
            if u > EPS && u < 1.0 - EPS {
                cuts[j].push((u, pt));
            }
        }
        return;
    }
    let t = cross(qp, w) / rxw;
    let u = cross(qp, r) / rxw;
    if !(-EPS..=1.0 + EPS).contains(&t) || !(-EPS..=1.0 + EPS).contains(&u) {
        return;
    }
    let point = if t <= EPS {
        p
    } else if t >= 1.0 - EPS {
        [s[2], s[3]]
    } else if u <= EPS {
        q
    } else if u >= 1.0 - EPS {
        [o[2], o[3]]
    } else {
        [p[0] + t * r[0], p[1] + t * r[1]]
    };
    if t > EPS && t < 1.0 - EPS {
        cuts[i].push((t, point));
    }
    if u > EPS && u < 1.0 - EPS {
        cuts[j].push((u, point));
    }
}

/// The non-zero winding number of `segments` around `p`.
fn winding(p: [f64; 2], segments: &[[f64; 4]]) -> i32 {
    let mut w = 0;
    for s in segments {
        let side = (s[2] - s[0]) * (p[1] - s[1]) - (p[0] - s[0]) * (s[3] - s[1]);
        if s[1] <= p[1] {
            if s[3] > p[1] && side > 0.0 {
                w += 1;
            }
        } else if s[3] <= p[1] && side < 0.0 {
            w -= 1;
        }
    }
    w
}

/// `m`'s outline in `set`, or its rectangle's four sides when it has none.
pub fn outline(set: &MaskSet, m: &MaskShape) -> Vec<[f32; 4]> {
    let (first, count) = (m.outline[0] as usize, m.outline[1] as usize);
    if count > 0 {
        return set
            .segments
            .get(first..first + count)
            .unwrap_or(&[])
            .to_vec();
    }
    let [l, t, r, b] = m.rect;
    if matches!(m.coverage, MaskCoverage::Rect | MaskCoverage::FillRect) && r > l && b > t {
        vec![[l, t, r, t], [r, t, r, b], [r, b, l, b], [l, b, l, t]]
    } else {
        Vec::new()
    }
}

/// The cache key of the rasterized share of `set` at `size`.
pub fn key(set: &MaskSet, (width, height): (u32, u32)) -> u64 {
    let mut h = DefaultHasher::new();
    0x4D41_534Bu32.hash(&mut h);
    width.hash(&mut h);
    height.hash(&mut h);
    for (k, m) in set.active().iter().enumerate() {
        if set.inline(k) {
            continue;
        }
        k.hash(&mut h);
        (m.coverage as u8).hash(&mut h);
        (m.mode as u8).hash(&mut h);
        m.invert.hash(&mut h);
        for v in [m.opacity, m.feather, m.expansion]
            .into_iter()
            .chain(m.rect)
        {
            v.to_bits().hash(&mut h);
        }
        let segs = outline(set, m);
        segs.len().hash(&mut h);
        for s in segs {
            for v in s {
                v.to_bits().hash(&mut h);
            }
        }
    }
    h.finish()
}

/// What the GPU reads for one frame's rasterized masks.
#[derive(Default)]
pub struct Prepared {
    pieces: Vec<[f32; 4]>,
    tiles: Vec<[u32; 4]>,
    refs: Vec<u32>,
    /// Each rasterized mask, top first, with its first tile.
    masks: Vec<(MaskShape, u32)>,
    across: u32,
    down: u32,
}

impl Prepared {
    /// The boundary pieces, tile lists and row parities of `set`'s rasterized masks at `size` (the CPU half).
    pub fn new(set: &MaskSet, (width, height): (u32, u32)) -> Self {
        let across = width.div_ceil(TILE);
        let down = height.div_ceil(TILE);
        let mut prep = Self {
            across,
            down,
            ..Self::default()
        };
        let mut rows: Vec<Vec<(f32, u32)>> = vec![Vec::new(); height as usize];
        let mut stamp = Vec::new();
        for (k, m) in set.active().iter().enumerate() {
            if set.inline(k) {
                continue;
            }
            let pieces = boundary(&outline(set, m));
            let first_piece = prep.pieces.len() as u32;
            let first_tile = prep.tiles.len() as u32;
            let reach = m.expansion.abs() + 1.0;
            let mut bins: Vec<Vec<u32>> = vec![Vec::new(); (across * down) as usize];
            let tile_span = |lo: f32, hi: f32, tiles: u32| -> Option<(u32, u32)> {
                let (lo, hi) = ((lo / TILE as f32).floor(), (hi / TILE as f32).floor());
                if hi < 0.0 || lo >= tiles as f32 {
                    return None;
                }
                Some((lo.max(0.0) as u32, (hi as u32).min(tiles - 1)))
            };
            for row in &mut rows {
                row.clear();
            }
            for (i, p) in pieces.iter().enumerate() {
                let i = i as u32;
                // The tiles within `reach` of the piece, row of tiles by row: the piece's x extent inside the row's
                // band grown by `reach`, grown by `reach` (not its bounding box, which a long slanted piece fills).
                if let Some((y0, y1)) =
                    tile_span(p[1].min(p[3]) - reach, p[1].max(p[3]) + reach, down)
                {
                    for ty in y0..=y1 {
                        let top = (ty * TILE) as f32;
                        let Some((lo, hi)) = band_x(p, (top - reach, top + TILE as f32 + reach))
                        else {
                            continue;
                        };
                        if let Some((x0, x1)) = tile_span(lo - reach, hi + reach, across) {
                            for tx in x0..=x1 {
                                bins[(ty * across + tx) as usize].push(i);
                            }
                        }
                    }
                }
                let (lo, hi) = (p[1].min(p[3]), p[1].max(p[3]));
                let first_row = (lo - 0.5).ceil().max(0.0) as u32;
                let last_row = ((hi - 0.5).ceil() - 1.0).min(height as f32 - 1.0);
                if last_row < 0.0 {
                    continue;
                }
                for r in first_row..=last_row as u32 {
                    if let Some(x) = crossing(p, r as f32 + 0.5) {
                        rows[r as usize].push((x, i));
                    }
                }
            }
            stamp.clear();
            stamp.resize(pieces.len(), u32::MAX);
            for ty in 0..down {
                for tx in 0..across {
                    let tile = (ty * across + tx) as usize;
                    let bin = &bins[tile];
                    let left = (tx * TILE) as f32;
                    if bin.is_empty() {
                        let r = (ty * TILE + TILE / 2).min(height - 1) as usize;
                        let crossings = rows[r].iter().filter(|(x, _)| *x < left).count();
                        prep.tiles
                            .push([0, 0, if crossings % 2 == 1 { u32::MAX } else { 0 }, 0]);
                        continue;
                    }
                    for &i in bin {
                        stamp[i as usize] = tile as u32;
                    }
                    let mut bits = 0u32;
                    for rr in 0..TILE {
                        let r = ty * TILE + rr;
                        if r >= height {
                            break;
                        }
                        let crossings = rows[r as usize]
                            .iter()
                            .filter(|(x, i)| *x < left && stamp[*i as usize] != tile as u32)
                            .count();
                        if crossings % 2 == 1 {
                            bits |= 1 << rr;
                        }
                    }
                    prep.tiles
                        .push([prep.refs.len() as u32, bin.len() as u32, bits, 0]);
                    prep.refs.extend(bin.iter().map(|i| first_piece + i));
                }
            }
            prep.pieces.extend(pieces);
            prep.masks.push((*m, first_tile));
        }
        prep
    }

    /// The tiles a pass of `run` draws through the shader, and the others with their flat coverage when it is not 0;
    /// `flat_allowed` when the pass reads no picture (it starts the stack, unfeathered): otherwise every tile is
    /// shaded.
    fn tiles_of(
        &self,
        run: &[(MaskShape, u32)],
        flat_allowed: bool,
    ) -> (Vec<u32>, Vec<(u32, f32)>) {
        let count = self.across * self.down;
        if !flat_allowed {
            return ((0..count).collect(), Vec::new());
        }
        let (mut shaded, mut flat) = (Vec::new(), Vec::new());
        for tile in 0..count {
            let entries = run
                .iter()
                .map(|(m, first)| (m, self.tiles[(first + tile) as usize]));
            if entries.clone().any(|(_, t)| t[1] > 0) {
                shaded.push(tile);
                continue;
            }
            let c = entries.fold(None, |c, (m, t)| {
                Some(combine_mask(
                    c,
                    m.mode,
                    m.own(if t[2] != 0 { 1.0 } else { 0.0 }),
                ))
            });
            if let Some(c) = c.filter(|&c| c > 0.0) {
                flat.push((tile, c));
            }
        }
        (shaded, flat)
    }
}

/// The x extent of the part of the piece `p` between the heights `lo` and `hi`, or `None` when none of it is.
fn band_x(p: &[f32; 4], (lo, hi): (f32, f32)) -> Option<(f32, f32)> {
    let (top, bottom) = (p[1].min(p[3]), p[1].max(p[3]));
    if bottom < lo || top > hi {
        return None;
    }
    let (left, right) = (p[0].min(p[2]), p[0].max(p[2]));
    if p[1] == p[3] {
        return Some((left, right));
    }
    let at = |y: f32| (p[0] + (y - p[1]) * (p[2] - p[0]) / (p[3] - p[1])).clamp(left, right);
    let (a, b) = (at(top.max(lo)), at(bottom.min(hi)));
    Some((a.min(b), a.max(b)))
}

/// Where the piece `p` crosses the row through `y` (a pixel centre), by the rule the shader counts with: one end at or
/// above it, the other below.
fn crossing(p: &[f32; 4], y: f32) -> Option<f32> {
    ((p[1] <= y) != (p[3] <= y)).then(|| p[0] + (y - p[1]) * (p[2] - p[0]) / (p[3] - p[1]))
}

fn storage_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

/// A buffer holding `words`, little-endian (a zero word when there are none: no binding may be empty).
fn words_buffer(device: &wgpu::Device, words: &[u32], usage: wgpu::BufferUsages) -> wgpu::Buffer {
    let mut bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    if bytes.is_empty() {
        bytes.extend([0; 16]);
    }
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("masks"),
        size: bytes.len() as u64,
        usage,
        mapped_at_creation: true,
    });
    if let Ok(mut mapped) = buffer.slice(..).get_mapped_range_mut() {
        mapped.copy_from_slice(&bytes);
    }
    buffer.unmap();
    buffer
}

/// The passes that draw a layer's rasterized masks.
pub struct MaskRaster {
    layout: wgpu::BindGroupLayout,
    /// A pass's tiles a piece reaches, and its flat ones.
    combine: (wgpu::RenderPipeline, wgpu::RenderPipeline),
    sdf: wgpu::RenderPipeline,
    blur_layout: wgpu::BindGroupLayout,
    blur: wgpu::RenderPipeline,
}

impl MaskRaster {
    pub fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("masks"),
            entries: &[
                storage_entry(0),
                storage_entry(1),
                storage_entry(2),
                wgpu::BindGroupLayoutEntry {
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ..uniform_entry(3)
                },
                texture_entry(4),
                texture_entry(5),
            ],
        });
        let source = format!("const TILE: u32 = {TILE}u;\n{FULL_TRIANGLE_WGSL}{MASKS_WGSL}");
        let combine = (
            tile_pipeline(device, "masks", &source, &layout, "fs"),
            tile_pipeline(device, "masks flat", &source, &layout, "flat"),
        );
        let sdf = pipeline_at(device, "mask shape", source, &layout, (COVERAGE, "sdf"));
        let blur_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mask feather"),
            entries: &[texture_entry(0), uniform_entry(1)],
        });
        let blur = pipeline(
            device,
            "mask feather",
            format!("{FULL_TRIANGLE_WGSL}{BLUR_WGSL}"),
            &blur_layout,
            COVERAGE,
        );
        Self {
            layout,
            combine,
            sdf,
            blur_layout,
            blur,
        }
    }

    /// Encodes `set`'s rasterized masks at `size` into `encoder`: an `R16Float` picture of their combined coverage,
    /// or `None` when every mask is cut inline.
    pub fn encode(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pool: &TexturePool,
        set: &MaskSet,
        size: (u32, u32),
    ) -> Option<Picture> {
        if !set.rasterized() || size.0 == 0 || size.1 == 0 {
            return None;
        }
        Some(self.encode_prepared(device, encoder, pool, &Prepared::new(set, size), size))
    }

    /// [`MaskRaster::encode`] from its CPU half.
    pub fn encode_prepared(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pool: &TexturePool,
        prep: &Prepared,
        size: (u32, u32),
    ) -> Picture {
        let storage = wgpu::BufferUsages::STORAGE;
        let piece_words: Vec<u32> = prep.pieces.iter().flatten().map(|v| v.to_bits()).collect();
        let pieces = words_buffer(device, &piece_words, storage);
        let tile_words: Vec<u32> = prep.tiles.iter().flatten().copied().collect();
        let tiles = words_buffer(device, &tile_words, storage);
        let refs = words_buffer(device, &prep.refs, storage);
        let none = pool.take(device, "mask none", (1, 1), COVERAGE, USAGE);
        let mut stack: Option<Picture> = None;
        let mut start = 0;
        while start < prep.masks.len() {
            let mut end = start + 1;
            while end < prep.masks.len() && prep.masks[end].0.feather <= 0.0 {
                end += 1;
            }
            let run = &prep.masks[start..end];
            let feathered = (run[0].0.feather > 0.0).then(|| {
                self.feather(
                    device,
                    encoder,
                    pool,
                    (&pieces, &tiles, &refs),
                    run[0],
                    size,
                )
            });
            let words = run_words(run, size, stack.is_none(), feathered.is_some());
            let target = pool.take(device, "mask coverage", size, COVERAGE, USAGE);
            let group = self.group(
                device,
                (
                    &pieces,
                    &tiles,
                    &refs,
                    &words_buffer(device, &words, wgpu::BufferUsages::UNIFORM),
                ),
                (
                    stack.as_ref().map_or(none.view(), |s| s.level(0)),
                    feathered.as_ref().map_or(none.view(), |f| f.level(0)),
                ),
            );
            let (shaded, flat) = prep.tiles_of(run, stack.is_none() && feathered.is_none());
            let instances: Vec<u32> = shaded
                .iter()
                .flat_map(|&t| [t, 0])
                .chain(flat.iter().flat_map(|&(t, c)| [t, c.to_bits()]))
                .collect();
            let instances = words_buffer(device, &instances, wgpu::BufferUsages::VERTEX);
            let mut rp = begin(encoder, target.view());
            rp.set_bind_group(0, &group, &[]);
            rp.set_vertex_buffer(0, instances.slice(..));
            let ends = [shaded.len() as u32, (shaded.len() + flat.len()) as u32];
            for (pipeline, range) in [
                (&self.combine.0, 0..ends[0]),
                (&self.combine.1, ends[0]..ends[1]),
            ] {
                if !range.is_empty() {
                    rp.set_pipeline(pipeline);
                    rp.draw(0..4, range);
                }
            }
            drop(rp);
            stack = Some(Picture::from_pooled(target));
            start = end;
        }
        stack.unwrap_or_else(|| Picture::from_pooled(none))
    }

    /// The shape of `mask` alone, blurred by its feather.
    fn feather(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pool: &TexturePool,
        (pieces, tiles, refs): (&wgpu::Buffer, &wgpu::Buffer, &wgpu::Buffer),
        mask: (MaskShape, u32),
        size: (u32, u32),
    ) -> Picture {
        let none = pool.take(device, "mask none", (1, 1), COVERAGE, USAGE);
        let shape = pool.take(device, "mask shape", size, COVERAGE, USAGE);
        let words = run_words(&[mask], size, true, false);
        let group = self.group(
            device,
            (
                pieces,
                tiles,
                refs,
                &words_buffer(device, &words, wgpu::BufferUsages::UNIFORM),
            ),
            (none.view(), none.view()),
        );
        pass(encoder, &self.sdf, &group, shape.view());
        let sigma = mask.0.feather.max(0.01);
        let radius = (3.0 * sigma).ceil();
        let mut source = shape;
        for vertical in [0.0, 1.0] {
            let target = pool.take(device, "mask feather", size, COVERAGE, USAGE);
            let params = words_buffer(
                device,
                &[vertical, sigma, radius, 0.0].map(f32::to_bits),
                wgpu::BufferUsages::UNIFORM,
            );
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mask feather"),
                layout: &self.blur_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(source.view()),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: params.as_entire_binding(),
                    },
                ],
            });
            pass(encoder, &self.blur, &group, target.view());
            source = target;
        }
        Picture::from_pooled(source)
    }

    fn group(
        &self,
        device: &wgpu::Device,
        (pieces, tiles, refs, run): (&wgpu::Buffer, &wgpu::Buffer, &wgpu::Buffer, &wgpu::Buffer),
        (above, feathered): (&wgpu::TextureView, &wgpu::TextureView),
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("masks"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: pieces.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: tiles.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: refs.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: run.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(above),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(feathered),
                },
            ],
        })
    }
}

/// A pipeline drawing tiles as instanced quads (`tile_vs`, each instance a tile index and a flat coverage) through
/// `entry`.
fn tile_pipeline(
    device: &wgpu::Device,
    label: &str,
    source: &str,
    layout: &wgpu::BindGroupLayout,
    entry: &str,
) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("tile_vs"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: 8,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![0 => Uint32, 1 => Float32],
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets: &[Some(COVERAGE.into())],
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// A pass onto `target`, cleared to 0.
fn begin<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
) -> wgpu::RenderPass<'e> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("masks"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

/// One full-target triangle through `pipeline`.
fn pass(
    encoder: &mut wgpu::CommandEncoder,
    pipeline: &wgpu::RenderPipeline,
    group: &wgpu::BindGroup,
    target: &wgpu::TextureView,
) {
    let mut rp = begin(encoder, target);
    rp.set_pipeline(pipeline);
    rp.set_bind_group(0, group, &[]);
    rp.draw(0..3, 0..1);
}

/// The `Run` uniform of `run` (its masks with their first tiles); `feathered` when the first one's coverage is the
/// blurred picture.
fn run_words(
    run: &[(MaskShape, u32)],
    (width, height): (u32, u32),
    starts: bool,
    feathered: bool,
) -> Vec<u32> {
    let mut w = vec![0u32; RUN_WORDS];
    w[0] = run.len() as u32;
    w[1] = u32::from(starts);
    w[2] = width.div_ceil(TILE);
    w[4] = width;
    w[5] = height;
    for (k, (m, first_tile)) in run.iter().enumerate() {
        let o = 8 + k * 8;
        w[o] = *first_tile;
        w[o + 1] = match m.mode {
            MaskBooleanMode::Add => 0,
            MaskBooleanMode::Subtract => 1,
            MaskBooleanMode::Intersect => 2,
            MaskBooleanMode::Difference => 3,
        };
        w[o + 2] = u32::from(k == 0 && feathered);
        w[o + 3] = u32::from(matches!(
            m.coverage,
            MaskCoverage::FillRect | MaskCoverage::FillOutline
        ));
        w[o + 4] = m.expansion.to_bits();
        w[o + 5] = m.opacity.to_bits();
        w[o + 6] = f32::from(u8::from(m.invert)).to_bits();
    }
    w
}

/// A CPU reference for the rasterized masks, in `f64` by brute force, for tests to hold the GPU to.
#[cfg(test)]
pub(crate) mod oracle {
    use super::outline;
    use editor_types::compose::{MaskSet, combine_mask};

    fn winding(p: [f64; 2], segs: &[[f64; 4]]) -> i32 {
        let mut w = 0;
        for s in segs {
            let side = (s[2] - s[0]) * (p[1] - s[1]) - (p[0] - s[0]) * (s[3] - s[1]);
            if s[1] <= p[1] {
                if s[3] > p[1] && side > 0.0 {
                    w += 1;
                }
            } else if s[3] <= p[1] && side < 0.0 {
                w -= 1;
            }
        }
        w
    }

    /// Every segment cut at every point another meets it; the pieces with the filled region on one side only.
    fn boundary(segs: &[[f64; 4]]) -> Vec<[f64; 4]> {
        let mut out = Vec::new();
        for (i, s) in segs.iter().enumerate() {
            let r = [s[2] - s[0], s[3] - s[1]];
            let rr = r[0] * r[0] + r[1] * r[1];
            if rr == 0.0 {
                continue;
            }
            let mut ts = vec![0.0, 1.0];
            for (j, o) in segs.iter().enumerate() {
                if i == j {
                    continue;
                }
                let w = [o[2] - o[0], o[3] - o[1]];
                let qp = [o[0] - s[0], o[1] - s[1]];
                let rxw = r[0] * w[1] - r[1] * w[0];
                if rxw.abs() < 1e-12 {
                    if (qp[0] * r[1] - qp[1] * r[0]).abs() < 1e-9 {
                        for pt in [[o[0], o[1]], [o[2], o[3]]] {
                            ts.push(((pt[0] - s[0]) * r[0] + (pt[1] - s[1]) * r[1]) / rr);
                        }
                    }
                    continue;
                }
                let t = (qp[0] * w[1] - qp[1] * w[0]) / rxw;
                let u = (qp[0] * r[1] - qp[1] * r[0]) / rxw;
                if (0.0..=1.0).contains(&u) {
                    ts.push(t);
                }
            }
            ts.retain(|t| (0.0..=1.0).contains(t));
            ts.sort_by(f64::total_cmp);
            for pair in ts.windows(2) {
                if pair[1] - pair[0] < 1e-12 {
                    continue;
                }
                let at = |t: f64| [s[0] + t * r[0], s[1] + t * r[1]];
                let (a, b) = (at(pair[0]), at(pair[1]));
                let mid = at((pair[0] + pair[1]) / 2.0);
                let len = rr.sqrt();
                let n = [-r[1] / len * 1e-6, r[0] / len * 1e-6];
                let left = winding([mid[0] + n[0], mid[1] + n[1]], segs) != 0;
                let right = winding([mid[0] - n[0], mid[1] - n[1]], segs) != 0;
                if left != right {
                    out.push([a[0], a[1], b[0], b[1]]);
                }
            }
        }
        out
    }

    fn distance(p: [f64; 2], s: &[f64; 4]) -> f64 {
        let ab = [s[2] - s[0], s[3] - s[1]];
        let ap = [p[0] - s[0], p[1] - s[1]];
        let t = ((ap[0] * ab[0] + ap[1] * ab[1]) / (ab[0] * ab[0] + ab[1] * ab[1])).clamp(0.0, 1.0);
        (ap[0] - t * ab[0]).hypot(ap[1] - t * ab[1])
    }

    /// One shape's coverage over the canvas: `clamp(sd + expansion + 0.5, 0, 1)` at each pixel centre, blurred by
    /// `feather` (a Gaussian of that sigma over `ceil(3 sigma)` pixels each way, the edge held) when it has one.
    pub fn shape(
        segments: &[[f32; 4]],
        expansion: f64,
        feather: f64,
        (w, h): (u32, u32),
    ) -> Vec<f64> {
        let segs: Vec<[f64; 4]> = segments.iter().map(|s| s.map(f64::from)).collect();
        let edge = boundary(&segs);
        let mut out = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                let p = [f64::from(x) + 0.5, f64::from(y) + 0.5];
                let d = edge.iter().map(|s| distance(p, s)).fold(f64::MAX, f64::min);
                let sd = if winding(p, &segs) != 0 { d } else { -d };
                out.push((sd + expansion + 0.5).clamp(0.0, 1.0));
            }
        }
        if feather <= 0.0 {
            return out;
        }
        let sigma = feather.max(0.01) as f32;
        let radius = (3.0 * sigma).ceil() as i64;
        let weights: Vec<f64> = (-radius..=radius)
            .map(|i| (-((i * i) as f64) / (2.0 * f64::from(sigma) * f64::from(sigma))).exp())
            .collect();
        let total: f64 = weights.iter().sum();
        let (wi, hi) = (i64::from(w), i64::from(h));
        let blur = |src: &[f64], vertical: bool| -> Vec<f64> {
            let mut dst = vec![0.0; src.len()];
            for y in 0..hi {
                for x in 0..wi {
                    let mut sum = 0.0;
                    for (k, wt) in weights.iter().enumerate() {
                        let i = k as i64 - radius;
                        let (sx, sy) = if vertical {
                            (x, (y + i).clamp(0, hi - 1))
                        } else {
                            ((x + i).clamp(0, wi - 1), y)
                        };
                        sum += wt * src[(sy * wi + sx) as usize];
                    }
                    dst[(y * wi + x) as usize] = sum / total;
                }
            }
            dst
        };
        blur(&blur(&out, false), true)
    }

    /// The rasterized share of `set` at `size`: its masks [`MaskSet::inline`] leaves out, finished and combined.
    pub fn coverage(set: &MaskSet, size: (u32, u32)) -> Vec<f64> {
        let mut stack: Option<Vec<f64>> = None;
        for (k, m) in set.active().iter().enumerate() {
            if set.inline(k) {
                continue;
            }
            let cover = shape(
                &outline(set, m),
                f64::from(m.expansion),
                f64::from(m.feather),
                size,
            );
            stack = Some(
                cover
                    .iter()
                    .enumerate()
                    .map(|(i, c)| {
                        let own = f64::from(m.own(*c as f32));
                        let above = stack.as_ref().map(|s| s[i] as f32);
                        f64::from(combine_mask(above, m.mode, own as f32))
                    })
                    .collect(),
            );
        }
        stack.unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::Gpu;
    use editor_types::compose::MAX_MASKS;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// One LSB of an 8-bit alpha.
    const LSB: f64 = 1.0 / 255.0;

    fn polygon(points: &[[f32; 2]]) -> Vec<[f32; 4]> {
        (0..points.len())
            .map(|k| {
                let (a, b) = (points[k], points[(k + 1) % points.len()]);
                [a[0], a[1], b[0], b[1]]
            })
            .collect()
    }

    fn ellipse(c: [f32; 2], r: [f32; 2], n: usize) -> Vec<[f32; 2]> {
        (0..n)
            .map(|k| {
                let a = k as f32 / n as f32 * std::f32::consts::TAU;
                [c[0] + r[0] * a.cos(), c[1] + r[1] * a.sin()]
            })
            .collect()
    }

    fn star(c: [f32; 2], outer: f32, inner: f32, points: usize) -> Vec<[f32; 2]> {
        (0..points * 2)
            .map(|k| {
                let a = k as f32 / (points * 2) as f32 * std::f32::consts::TAU - 1.3;
                let r = if k % 2 == 0 { outer } else { inner };
                [c[0] + r * a.cos(), c[1] + r * a.sin()]
            })
            .collect()
    }

    fn turned_square(c: [f32; 2], half: f32, degrees: f32) -> Vec<[f32; 2]> {
        let (s, co) = degrees.to_radians().sin_cos();
        [[-half, -half], [half, -half], [half, half], [-half, half]]
            .map(|[x, y]| [c[0] + x * co - y * s, c[1] + x * s + y * co])
            .to_vec()
    }

    /// A stack of `masks` (each its outline and its shape's settings), top first.
    fn set(masks: &[(Vec<[f32; 4]>, MaskShape)]) -> MaskSet {
        let mut set = MaskSet {
            masks: [MaskShape::default(); MAX_MASKS],
            count: masks.len() as u32,
            segments: Vec::new(),
        };
        for (k, (outline, shape)) in masks.iter().enumerate() {
            let first = set.segments.len() as u32;
            set.segments.extend(outline);
            set.masks[k] = MaskShape {
                outline: [first, outline.len() as u32],
                ..*shape
            };
        }
        set
    }

    fn filled(mode: MaskBooleanMode) -> MaskShape {
        MaskShape {
            coverage: MaskCoverage::FillOutline,
            opacity: 1.0,
            mode,
            ..Default::default()
        }
    }

    fn half(h: u16) -> f64 {
        let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
        let exp = i32::from((h >> 10) & 0x1f);
        let frac = f64::from(h & 0x3ff);
        sign * match exp {
            0 => frac * 2f64.powi(-24),
            31 => f64::INFINITY,
            _ => (1.0 + frac / 1024.0) * 2f64.powi(exp - 15),
        }
    }

    struct Rig {
        gpu: Gpu,
        raster: MaskRaster,
        pool: TexturePool,
        errors: Arc<AtomicUsize>,
    }

    impl Rig {
        fn new() -> Self {
            let gpu = Gpu::new(true).expect("GPU");
            let errors = Arc::new(AtomicUsize::new(0));
            let count = Arc::clone(&errors);
            gpu.device.on_uncaptured_error(Arc::new(move |e| {
                eprintln!("wgpu error: {e}");
                count.fetch_add(1, Ordering::Relaxed);
            }));
            let raster = MaskRaster::new(&gpu.device);
            Self {
                gpu,
                raster,
                pool: TexturePool::default(),
                errors,
            }
        }

        fn draw(&self, set: &MaskSet, (w, h): (u32, u32)) -> Vec<f64> {
            let device = &self.gpu.device;
            let mut encoder = device.create_command_encoder(&Default::default());
            let picture = self
                .raster
                .encode(device, &mut encoder, &self.pool, set, (w, h))
                .expect("rasterized masks");
            let row = (w * 2).div_ceil(256) * 256;
            let readback = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("mask readback"),
                size: u64::from(row * h),
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                picture.texture().expect("pooled").as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            self.gpu.queue.submit([encoder.finish()]);
            let slice = readback.slice(..);
            slice.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
            device
                .poll(wgpu::PollType::wait_indefinitely())
                .expect("poll");
            let bytes = slice.get_mapped_range().expect("range").to_vec();
            assert_eq!(self.errors.load(Ordering::Relaxed), 0, "wgpu errors");
            (0..h)
                .flat_map(|y| {
                    let bytes = &bytes;
                    (0..w).map(move |x| {
                        let at = (y * row + x * 2) as usize;
                        half(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
                    })
                })
                .collect()
        }

        /// The largest difference between the GPU's coverage of `set` and the oracle's, which must be under one LSB.
        fn holds(&self, set: &MaskSet, size: (u32, u32), what: &str) -> Vec<f64> {
            let gpu = self.draw(set, size);
            let cpu = oracle::coverage(set, size);
            let (worst, at) = gpu
                .iter()
                .zip(&cpu)
                .enumerate()
                .map(|(i, (g, c))| ((g - c).abs(), i))
                .fold((0.0, 0), |a, b| if b.0 > a.0 { b } else { a });
            println!("{what}: worst {worst:.2e} at {at}");
            assert!(
                worst <= LSB,
                "{what}: the GPU is {worst} from the oracle at pixel ({}, {}) (gpu {}, cpu {})",
                at as u32 % size.0,
                at as u32 / size.0,
                gpu[at],
                cpu[at]
            );
            gpu
        }
    }

    #[test]
    fn a_long_slanted_edge_is_binned_only_into_the_tiles_near_it() {
        // Distance from the piece `s` to the tile box `[l, t, r, b]` (0 when they meet).
        fn to_box(s: &[f32; 4], [l, t, r, b]: [f32; 4]) -> f32 {
            let seg = |p: [f32; 2], s: &[f32; 4]| {
                let (ab, ap) = ([s[2] - s[0], s[3] - s[1]], [p[0] - s[0], p[1] - s[1]]);
                let along = ((ap[0] * ab[0] + ap[1] * ab[1]) / (ab[0] * ab[0] + ab[1] * ab[1]))
                    .clamp(0.0, 1.0);
                (ap[0] - ab[0] * along).hypot(ap[1] - ab[1] * along)
            };
            let point = |[x, y]: [f32; 2]| {
                (l - x)
                    .max(x - r)
                    .max(0.0)
                    .hypot((t - y).max(y - b).max(0.0))
            };
            let edges = [[l, t, r, t], [r, t, r, b], [r, b, l, b], [l, b, l, t]];
            let crosses = edges.iter().any(|e| {
                let side = |p: [f32; 2], q: &[f32; 4]| {
                    (q[2] - q[0]) * (p[1] - q[1]) - (q[3] - q[1]) * (p[0] - q[0])
                };
                side([s[0], s[1]], e) * side([s[2], s[3]], e) <= 0.0
                    && side([e[0], e[1]], s) * side([e[2], e[3]], s) <= 0.0
            });
            if crosses || point([s[0], s[1]]) == 0.0 {
                return 0.0;
            }
            [point([s[0], s[1]]), point([s[2], s[3]])]
                .into_iter()
                .chain([[l, t], [r, t], [r, b], [l, b]].map(|c| seg(c, s)))
                .fold(f32::INFINITY, f32::min)
        }
        let expansion = 12.0;
        let shape = MaskShape {
            expansion,
            ..filled(MaskBooleanMode::Add)
        };
        let set = set(&[(
            polygon(&turned_square([1920.0, 1080.0], 900.0, 20.0)),
            shape,
        )]);
        let prep = Prepared::new(&set, (3840, 2160));
        let across = 3840u32.div_ceil(TILE);
        let reach = expansion + 1.0;
        let mut binned = 0;
        for (k, t) in prep.tiles.iter().enumerate() {
            let (tx, ty) = (
                (k as u32 % across * TILE) as f32,
                (k as u32 / across * TILE) as f32,
            );
            let tile = [tx, ty, tx + TILE as f32, ty + TILE as f32];
            for &piece in &prep.refs[t[0] as usize..(t[0] + t[1]) as usize] {
                let d = to_box(&prep.pieces[piece as usize], tile);
                assert!(d <= 2.0 * reach, "tile {k} holds a piece {d} px away");
                binned += 1;
            }
        }
        // About three tiles per tile row or column each 1800 px edge spans, not its bounding box's thousand.
        assert!(binned < 4 * 3 * 60, "{binned} pieces binned");
    }

    #[test]
    fn the_four_boolean_operators_match_the_cpu_oracle_within_one_lsb() {
        let rig = Rig::new();
        let size = (160, 96);
        let round = polygon(&ellipse([62.0, 48.0], [40.0, 30.0], 48));
        let square = polygon(&turned_square([98.0, 50.0], 28.0, 20.0));
        for first in [MaskBooleanMode::Add, MaskBooleanMode::Subtract] {
            for mode in [
                MaskBooleanMode::Add,
                MaskBooleanMode::Subtract,
                MaskBooleanMode::Intersect,
                MaskBooleanMode::Difference,
            ] {
                let masks = set(&[
                    (round.clone(), filled(first)),
                    (square.clone(), filled(mode)),
                ]);
                let got = rig.holds(&masks, size, &format!("{first:?} then {mode:?}"));
                // Where only the square covers (its right corner), only Add and Difference show it, from an Add start.
                let only_square = got[(50 * size.0 + 124) as usize];
                let overlap = got[(48 * size.0 + 85) as usize];
                let expect = |add: f64, sub: f64, int: f64, dif: f64| match mode {
                    MaskBooleanMode::Add => add,
                    MaskBooleanMode::Subtract => sub,
                    MaskBooleanMode::Intersect => int,
                    MaskBooleanMode::Difference => dif,
                };
                if first == MaskBooleanMode::Add {
                    assert_eq!(only_square, expect(1.0, 0.0, 0.0, 1.0), "{mode:?}");
                    assert_eq!(overlap, expect(1.0, 0.0, 1.0, 0.0), "{mode:?}");
                }
            }
        }
    }

    #[test]
    fn positive_and_negative_expansion_match_the_cpu_oracle_within_one_lsb() {
        let rig = Rig::new();
        let size = (192, 160);
        let outline = polygon(&star([96.0, 80.0], 56.0, 26.0, 5));
        let mut drawn = Vec::new();
        for expansion in [0.0, 12.0, -12.0, 3.3, -5.7, 40.0] {
            let masks = set(&[(
                outline.clone(),
                MaskShape {
                    expansion,
                    ..filled(MaskBooleanMode::Add)
                },
            )]);
            drawn.push(rig.holds(&masks, size, &format!("expansion {expansion}")));
        }
        // 10 px outside the tip of the top point: out at 0, in once grown by 12; its centre leaves a star shrunk by
        // 12 only where the arms are under 24 px wide.
        let outside = (80.0 - 56.0 * 1.3f32.sin() - 10.0) as u32 * size.0
            + (96.0 + 56.0 * (-1.3f32).cos()) as u32;
        assert_eq!(drawn[0][outside as usize], 0.0);
        assert_eq!(drawn[1][outside as usize], 1.0);
        assert_eq!(drawn[2][(80 * size.0 + 96) as usize], 1.0);
    }

    #[test]
    fn overlapping_loops_leave_no_seam_and_a_figure_eight_fills_both_lobes() {
        let rig = Rig::new();
        let size = (128, 96);
        // Two loops of one outline, wound the same way, overlapping in x 50..70: their edges inside the overlap
        // have the region on both sides.
        let mut loops = polygon(&[[20.0, 20.0], [70.0, 20.0], [70.0, 76.0], [20.0, 76.0]]);
        loops.extend(polygon(&[
            [50.0, 30.0],
            [108.0, 30.0],
            [108.0, 66.0],
            [50.0, 66.0],
        ]));
        for expansion in [0.0, 6.0, -6.0] {
            let masks = set(&[(
                loops.clone(),
                MaskShape {
                    expansion,
                    ..filled(MaskBooleanMode::Add)
                },
            )]);
            let got = rig.holds(&masks, size, &format!("loops, expansion {expansion}"));
            for y in [40u32, 48, 56] {
                for x in [50u32, 69] {
                    assert_eq!(got[(y * size.0 + x) as usize], 1.0, "a seam at ({x}, {y})");
                }
            }
        }
        // A bow tie crossing itself at (64, 48): one lobe winds +1, the other -1; both fill.
        let bow = polygon(&[[24.0, 16.0], [104.0, 80.0], [104.0, 16.0], [24.0, 80.0]]);
        let got = rig.holds(
            &set(&[(bow, filled(MaskBooleanMode::Add))]),
            size,
            "figure eight",
        );
        assert_eq!(got[(48 * size.0 + 36) as usize], 1.0);
        assert_eq!(got[(48 * size.0 + 92) as usize], 1.0);
        assert_eq!(got[(20 * size.0 + 64) as usize], 0.0);
    }

    #[test]
    fn shapes_overhanging_a_canvas_of_partial_tiles_match_the_cpu_oracle_within_one_lsb() {
        // 150 x 100: the last tile column is 22 px wide and the last tile row 4 px high; both outlines leave the
        // canvas on every side, so pieces are clipped to the tile grid and rows parities start off the canvas.
        let rig = Rig::new();
        let size = (150, 100);
        let spiky = polygon(&star([75.0, 50.0], 95.0, 28.0, 7));
        let round = polygon(&ellipse([90.0, 60.0], [85.0, 52.0], 64));
        for expansion in [7.0, -7.0] {
            let masks = set(&[
                (
                    spiky.clone(),
                    MaskShape {
                        expansion,
                        ..filled(MaskBooleanMode::Add)
                    },
                ),
                (
                    round.clone(),
                    MaskShape {
                        expansion: -expansion,
                        ..filled(MaskBooleanMode::Difference)
                    },
                ),
            ]);
            rig.holds(&masks, size, &format!("overhanging, expansion {expansion}"));
            let feathered = set(&[(
                spiky.clone(),
                MaskShape {
                    expansion,
                    feather: 2.5,
                    ..filled(MaskBooleanMode::Subtract)
                },
            )]);
            rig.holds(
                &feathered,
                size,
                &format!("overhanging, feathered, expansion {expansion}"),
            );
        }
    }

    #[test]
    fn feathered_inverted_and_faded_masks_match_the_cpu_oracle_within_one_lsb() {
        let rig = Rig::new();
        let size = (160, 128);
        let outline = polygon(&star([70.0, 64.0], 50.0, 22.0, 6));
        let square = polygon(&turned_square([110.0, 60.0], 30.0, 0.0));
        let masks = set(&[
            (
                outline.clone(),
                MaskShape {
                    feather: 3.0,
                    expansion: 5.0,
                    ..filled(MaskBooleanMode::Add)
                },
            ),
            (
                square.clone(),
                MaskShape {
                    invert: true,
                    opacity: 0.6,
                    ..filled(MaskBooleanMode::Difference)
                },
            ),
            (
                polygon(&ellipse([40.0, 40.0], [24.0, 18.0], 32)),
                MaskShape {
                    feather: 6.0,
                    expansion: -4.0,
                    ..filled(MaskBooleanMode::Subtract)
                },
            ),
        ]);
        rig.holds(&masks, size, "feathered, inverted, faded");
        // A stack that only multiplies leaves its plain rectangles to the layer pass and rasterizes the rest.
        let rect = MaskShape {
            coverage: MaskCoverage::FillRect,
            rect: [10.0, 10.0, 150.0, 118.0],
            opacity: 1.0,
            ..Default::default()
        };
        let multiplying = set(&[
            (Vec::new(), rect),
            (outline, filled(MaskBooleanMode::Intersect)),
        ]);
        assert!(multiplying.inline(0) && !multiplying.inline(1));
        rig.holds(&multiplying, size, "multiplying, the rectangle inline");
    }
}
