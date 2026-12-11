pub mod blend;
pub mod masks;
mod matte;
pub mod pin;

use crate::pool::{PooledTexture, TexturePool};
use crate::styles::StyledLayer;
use crate::working::{self, WorkingFormat};
pub use editor_types::blend::{BLEND_MODES, blend_index};
pub use editor_types::compose::LayerPlacement;
use editor_types::compose::{MAX_MASKS, MaskCoverage, MaskShape};

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

const MAX_CONVERTED_STILLS: usize = 32;

static NEXT_PICTURE_ID: AtomicU64 = AtomicU64::new(1);

fn next_picture_id() -> u64 {
    NEXT_PICTURE_ID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct StillCacheKey {
    media_id: String,
    kit_hash: u64,
    source_id: u64,
    format: wgpu::TextureFormat,
    size: (u32, u32),
}

const ACCUMULATOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;

const FULL_TRIANGLE_WGSL: &str = r#"
@vertex
fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    // one triangle over the whole target
    let xy = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4f(xy * 2.0 - 1.0, 0.0, 1.0);
}
"#;

const MASK_COMMON_WGSL: &str = r#"
// One analytic mask (`editor_types::compose::MaskShape`): `shape.x` coverage (0 rect clip, 2 filled rect),
// `more` inverted / opacity / feather, `rect` canvas bounds (left, top, right, bottom). Only the masks
// `MaskSet::inline` cuts here are listed; the others reach the pass rasterized, in `mask_tex` (`compositing::masks`).
struct Mask {
    shape: vec4f,
    more: vec4f,
    rect: vec4f,
}

// The share of the pixel centred at `c` (a unit square) inside the interval `lo`..`hi`, along one axis.
fn span(c: f32, lo: f32, hi: f32) -> f32 {
    return clamp(min(c + 0.5, hi) - max(c - 0.5, lo), 0.0, 1.0);
}

// The share of the pixel at `position` inside an axis-aligned rectangle in canvas space, each axis apart.
fn rect_cover(r: vec4f, position: vec2f) -> f32 {
    return span(position.x, r.x, r.z) * span(position.y, r.y, r.w);
}
"#;

const LAYER_WGSL: &str = r#"
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var base: texture_2d<f32>;
@group(0) @binding(2) var<uniform> layer: Layer;
// The rasterized masks' combined coverage (`compositing::masks`), or 1x1 ones.
@group(0) @binding(3) var mask_tex: texture_2d<f32>;
struct Layer {
    row0: vec4f,
    row1: vec4f,
    media: vec4f,
    viewport: vec4f,
    // x: opacity; y: the check mutations (`Compositor::with_mutation`); z: unused; w: the blend mode's index
    params: vec4f,
    // xy: the canvas's size
    canvas: vec4f,
    // the rounded corners' clip: x the radius (0 none)
    rounded: vec4f,
    // its box in the layer's space: x, y, width, height
    rounded_box: vec4f,
    // the soft crop edges' widths in the layer's space: left, right, top, bottom (all 0: none)
    feather: vec4f,
    // x: analytic mask count; y: 1.0 if pre-rasterized mask_tex should be sampled, else 0.0
    mask_count: vec4f,
    masks: array<Mask, 8>,
}

// The masks' cut at `position`: analytic unfeathered rectangles inline, plus pre-rasterized `mask_tex`.
fn mask_factor(position: vec2f, mutation: u32) -> f32 {
    var f = 1.0;
    if (mutation == 12u) {
        return f;
    }
    for (var k = 0u; k < u32(layer.mask_count.x); k++) {
        let m = layer.masks[k];
        let coverage = u32(m.shape.x);
        if (coverage == 0u) {
            f *= rect_cover(m.rect, position);
        } else if (coverage == 2u) {
            var c = rect_cover(m.rect, position);
            if (m.more.x > 0.5) {
                c = 1.0 - c;
            }
            f *= c * m.more.y;
        }
    }
    if (layer.mask_count.y < 0.5) {
        return f;
    }
    return f * textureLoad(mask_tex, vec2i(position), 0).r;
}

// one texel, straight; outside the picture the edge texel, or transparent (`mutation` 2). The picture bound is the
// layer's mip level of it (`Picture::level`), a texture of its own size.
fn texel(i: vec2i, size: vec2i, mutation: u32) -> vec4f {
    var at = i;
    if (any(i < vec2i(0)) || any(i >= size)) {
        if (mutation == 2u) {
            return vec4f(0.0);
        }
        at = clamp(i, vec2i(0), size - 1);
    }
    return textureLoad(picture, at, 0);
}

// A sample of the picture, its colour straight and its alpha apart.
struct Sample {
    color: vec3f,
    alpha: f32,
}

// bilinear over texel centres, weighted here rather than by the hardware filter (the same on every GPU), filtered
// premultiplied: the alpha the weighted alphas, the colour each texel's by its share of that alpha. A single texel's
// share is exactly 1, so its colour comes back as the picture holds it, not through a multiply and a divide (a blend
// mode's thresholds see the value 0.1.11's straight layer texture gives: hard mix at `b + s = 1`, measured)
fn bilinear(s: vec2f, size: vec2i, mutation: u32) -> Sample {
    let i = vec2i(floor(s));
    let f = s - floor(s);
    let texels = array<vec4f, 4>(
        texel(i, size, mutation),
        texel(i + vec2i(1, 0), size, mutation),
        texel(i + vec2i(0, 1), size, mutation),
        texel(i + vec2i(1, 1), size, mutation),
    );
    let weights = array<f32, 4>((1.0 - f.x) * (1.0 - f.y), f.x * (1.0 - f.y), (1.0 - f.x) * f.y, f.x * f.y);
    var alpha = 0.0;
    for (var k = 0; k < 4; k++) {
        alpha += weights[k] * texels[k].a;
    }
    var color = vec3f(0.0);
    if (alpha > 0.0) {
        for (var k = 0; k < 4; k++) {
            color += texels[k].rgb * (weights[k] * texels[k].a / alpha);
        }
    }
    return Sample(color, alpha);
}

// The layer at a canvas pixel, its coverage and opacity in its alpha (D20: one rule of v2's own for every layer,
// axis-aligned or turned, at every scale). The pixel is taken as a unit square in the layer's space (its matrix is a
// rotation and flips: distances are canvas pixels); the coverage is the share of it inside the drawn rectangle (the
// media and the viewport intersected), each axis apart and multiplied, exact for an axis-aligned layer; rounded corners
// bound it by the share inside the arc, half a pixel either side of it; soft crop edges multiply it by a ramp from 0 on
// the viewport's edge to 1 a feather's width in. The picture is sampled at the pixel's centre clamped into the drawn
// rectangle (a whole-pixel layer is copied texel for texel).
fn sample_layer(position: vec2f, mutation: u32) -> Sample {
    let q = vec3f(position, 1.0);
    let p = vec2f(dot(layer.row0.xyz, q), dot(layer.row1.xyz, q));
    // a picture drawn at under half its size is read from a mip level (`editor_core::compose::mip_level`); its texel
    // space is that level's
    let size = vec2i(textureDimensions(picture));
    let m = layer.media;
    let v = layer.viewport;
    let lo = max(m.xy, v.xy);
    let hi = min(m.xy + m.zw, v.xy + v.zw);
    var coverage = span(p.x, lo.x, hi.x) * span(p.y, lo.y, hi.y);
    if (layer.rounded.x > 0.0) {
        let b = layer.rounded_box;
        let r = layer.rounded.x;
        let blo = b.xy;
        let bhi = b.xy + b.zw;
        var round = span(p.x, blo.x, bhi.x) * span(p.y, blo.y, bhi.y);
        // the corners' centres (a radius of half a side meets in the middle)
        let c = clamp(p, blo + r, max(blo + r, bhi - r));
        let off = p - c;
        if (off.x != 0.0 && off.y != 0.0) {
            round = min(round, clamp(0.5 + r - length(off), 0.0, 1.0));
        }
        coverage = min(coverage, round);
    }
    let f = layer.feather;
    if (mutation != 11u) {
        if (f.x > 0.0) {
            coverage *= clamp((p.x - v.x) / f.x, 0.0, 1.0);
        }
        if (f.y > 0.0) {
            coverage *= clamp((v.x + v.z - p.x) / f.y, 0.0, 1.0);
        }
        if (f.z > 0.0) {
            coverage *= clamp((p.y - v.y) / f.z, 0.0, 1.0);
        }
        if (f.w > 0.0) {
            coverage *= clamp((v.y + v.w - p.y) / f.w, 0.0, 1.0);
        }
    }
    if (mutation == 4u) {
        // the check mutation 4: hard edges, a pixel in or out by its centre
        coverage = select(0.0, 1.0, coverage >= 0.5);
    }
    let s = (clamp(p, lo, hi) - m.xy) / m.zw * vec2f(size) - 0.5;
    var sample = bilinear(s, size, mutation);
    if (mutation == 3u) {
        let t = texel(vec2i(round(s)), size, 0u);
        sample = Sample(t.rgb, t.a);
    }
    return Sample(sample.color, sample.alpha * coverage * layer.params.x);
}

@fragment
fn fs(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let mutation = u32(layer.params.y);
    // the accumulator so far, premultiplied
    let b = textureLoad(base, vec2i(position.xy), 0);
    var s = layer_source(position.xy, mutation);
    s.alpha *= mask_factor(position.xy, mutation);
    let mode = select(u32(layer.params.w), 0u, mutation == 5u);
    if (mode == 0u) {
        return vec4f(s.color * s.alpha, s.alpha) + b * (1.0 - s.alpha);
    }
    // Straight-alpha source-over with pixel-aligned dissolve dither seeded by floor(position.xy)
    let base_straight = vec4f(select(vec3f(0.0), b.rgb / b.a, b.a > 1.0e-6), b.a);
    let layer_straight = vec4f(s.color, s.alpha);
    let o = compositeBlendSourceOver(base_straight, layer_straight, s.alpha, 1.0, mode, floor(position.xy), s.alpha);
    return vec4f(o.rgb * o.a, o.a);
}

// `fs` in the normal blend mode, for a pipeline that blends it over the accumulator in place
// (`BlendState::PREMULTIPLIED_ALPHA_BLENDING`: what it returns plus the accumulator times one less its alpha): the sum
// `fs` makes, without reading the accumulator.
@fragment
fn layer_over(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let mutation = u32(layer.params.y);
    var s = layer_source(position.xy, mutation);
    s.alpha *= mask_factor(position.xy, mutation);
    return vec4f(s.color * s.alpha, s.alpha);
}

// The layer alone on a transparent canvas, straight colour, in one pass: what `fs` over a cleared accumulator and the
// final pass give for one layer in the normal blend mode, without the accumulator's round trip.
@fragment
fn place(@builtin(position) position: vec4f) -> @location(0) vec4f {
    // A pixel whose unit square misses the drawn rectangle has no coverage: transparent, without the sampling.
    let q = vec3f(position.xy, 1.0);
    let p = vec2f(dot(layer.row0.xyz, q), dot(layer.row1.xyz, q));
    let lo = max(layer.media.xy, layer.viewport.xy);
    let hi = min(layer.media.xy + layer.media.zw, layer.viewport.xy + layer.viewport.zw);
    if (any(p + 0.5 <= lo) || any(p - 0.5 >= hi)) {
        return vec4f(0.0);
    }
    var s = layer_source(position.xy, u32(layer.params.y));
    s.alpha *= mask_factor(position.xy, u32(layer.params.y));
    if (s.alpha <= 1.0e-6) {
        return vec4f(0.0);
    }
    return vec4f(s.color, clamp(s.alpha, 0.0, 1.0));
}
"#;

// What `fs` and `place` draw at a pixel: the layer's picture, sampled through its placement.
const PICTURE_SOURCE_WGSL: &str = r#"
fn layer_source(position: vec2f, mutation: u32) -> Sample {
    return sample_layer(position, mutation);
}
"#;

// What `fs` and `place` draw at a pixel for a [`StyledPicture`]: its layer styles, drawn from the
// picture at that pixel (`styled_at`, the styles' own composite, bound as group 1), the picture being at the canvas's
// own size and place; the layer's opacity scales it as it scales any layer.
const STYLED_SOURCE_WGSL: &str = r#"
fn layer_source(position: vec2f, mutation: u32) -> Sample {
    let styled = styled_at(position);
    return Sample(styled.rgb, styled.a * layer.params.x);
}
"#;

const MIP_DOWNSAMPLE_WGSL: &str = r#"
struct MipParams {
    // xy: destination mip dimensions in pixels
    dst_size: vec4f,
}
@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var<uniform> mip: MipParams;

@fragment
fn fs(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let src_size = vec2i(textureDimensions(src_tex));
    let dst_size = vec2i(mip.dst_size.xy);
    if (all(src_size == dst_size)) {
        return textureLoad(src_tex, vec2i(position.xy), 0);
    }
    let dst = floor(position.xy);
    let scale = vec2f(src_size) / vec2f(dst_size);
    let p0 = dst * scale;
    let p1 = (dst + vec2f(1.0)) * scale;
    let sx0 = i32(floor(p0.x));
    let sx1 = i32(ceil(p1.x));
    let sy0 = i32(floor(p0.y));
    let sy1 = i32(ceil(p1.y));
    var sum_rgb = vec3f(0.0);
    var sum_a = 0.0;
    var sum_w = 0.0;
    for (var sy = sy0; sy < sy1; sy++) {
        let wy = clamp(min(f32(sy + 1), p1.y) - max(f32(sy), p0.y), 0.0, 1.0);
        for (var sx = sx0; sx < sx1; sx++) {
            let wx = clamp(min(f32(sx + 1), p1.x) - max(f32(sx), p0.x), 0.0, 1.0);
            let w = wx * wy;
            let t = textureLoad(src_tex, clamp(vec2i(sx, sy), vec2i(0), src_size - 1), 0);
            let a = clamp(t.a, 0.0, 1.0);
            sum_rgb += t.rgb * (a * w);
            sum_a += a * w;
            sum_w += w;
        }
    }
    let out_a = select(0.0, sum_a / sum_w, sum_w > 0.0);
    let out_rgb = select(vec3f(0.0), sum_rgb / sum_a, sum_a > 1.0e-6);
    return vec4f(out_rgb, out_a);
}
"#;

const FINAL_WGSL: &str = r#"
struct Final {
    background: vec4f,
}
@group(0) @binding(1) var accumulated: texture_2d<f32>;
@group(0) @binding(2) var<uniform> frame: Final;

@fragment
fn fs(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let a = textureLoad(accumulated, vec2i(position.xy), 0);
    if (frame.background.a < 0.0) {
        // Straight colour in half-float working precision (no 8-bit quantization)
        if (a.a <= 1.0e-6) {
            return vec4f(0.0);
        }
        return vec4f(a.rgb / a.a, clamp(a.a, 0.0, 1.0));
    }
    // the accumulator over the project's background, opaque
    return vec4f(a.rgb + frame.background.rgb * (1.0 - a.a), 1.0);
}
"#;

pub struct Compositor {
    format: wgpu::TextureFormat,
    layer_pipeline: wgpu::RenderPipeline,
    final_pipeline: wgpu::RenderPipeline,
    place_pipeline: wgpu::RenderPipeline,
    mip_pipeline: wgpu::RenderPipeline,
    layer_layout: wgpu::BindGroupLayout,
    final_layout: wgpu::BindGroupLayout,
    mip_layout: wgpu::BindGroupLayout,
    pool: TexturePool,
    mutation: u32,
    working: WorkingFormat,
    styled_layer_pipeline: wgpu::RenderPipeline,
    styled_place_pipeline: wgpu::RenderPipeline,
    matte: matte::MattePass,
    /// The `layer_over` pipelines (plain, styled) when the accumulator's format blends on this device: a layer in the normal
    /// blend mode is drawn over the accumulator in place, consecutive ones in one pass, without its round trip.
    over: Option<(wgpu::RenderPipeline, wgpu::RenderPipeline)>,
    still_cache: Mutex<VecDeque<(StillCacheKey, Picture)>>,
}

fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn uniform_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn pipeline(
    device: &wgpu::Device,
    label: &str,
    source: String,
    layout: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    pipeline_at(device, label, source, layout, (format, "fs"))
}

fn pipeline_at(
    device: &wgpu::Device,
    label: &str,
    source: String,
    layout: &wgpu::BindGroupLayout,
    (format, entry): (wgpu::TextureFormat, &str),
) -> wgpu::RenderPipeline {
    pipeline_with(device, label, source, &[Some(layout)], (format, entry))
}

fn pipeline_with(
    device: &wgpu::Device,
    label: &str,
    source: String,
    layouts: &[Option<&wgpu::BindGroupLayout>],
    (format, entry): (wgpu::TextureFormat, &str),
) -> wgpu::RenderPipeline {
    pipeline_target(device, label, source, layouts, (format.into(), entry))
}

/// [`pipeline_with`] drawing into `target`, its format with its blend state.
fn pipeline_target(
    device: &wgpu::Device,
    label: &str,
    source: String,
    layouts: &[Option<&wgpu::BindGroupLayout>],
    (target, entry): (wgpu::ColorTargetState, &str),
) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: layouts,
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets: &[Some(target)],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

const LAYER_MEMBERS: [&str; 11] = [
    "row0",
    "row1",
    "media",
    "viewport",
    "params",
    "canvas",
    "rounded",
    "rounded_box",
    "feather",
    "mask_count",
    "masks",
];

const MASK_WORDS: usize = 12;

fn layer_words(
    p: &LayerPlacement,
    mutation: u32,
    size: (u32, u32),
    has_raster_mask: bool,
) -> Vec<f32> {
    // The masks this pass cuts (`MaskSet::inline`); the check mutation 15 lists them all, feathered or not.
    let inline: Vec<&MaskShape> = (p.masks.active().iter().enumerate())
        .filter(|&(k, _)| mutation == 15 || p.masks.inline(k))
        .map(|(_, m)| m)
        .collect();
    let [a, c, e, b, d, f] = p.to_layer;
    let members: [[f32; 4]; LAYER_MEMBERS.len() - 1] = [
        [a, c, e, 0.0],
        [b, d, f, 0.0],
        p.media,
        p.viewport,
        [p.opacity, mutation as f32, 0.0, p.blend_mode as f32],
        [size.0 as f32, size.1 as f32, 0.0, 0.0],
        p.rounded.map_or([0.0; 4], |r| [r.radius, 0.0, 0.0, 0.0]),
        p.rounded.map_or([0.0; 4], |r| r.rect),
        p.feather,
        [
            inline.len() as f32,
            if has_raster_mask && mutation != 12 {
                1.0
            } else {
                0.0
            },
            0.0,
            0.0,
        ],
    ];
    let mut words: Vec<f32> = members.iter().flatten().copied().collect();
    for k in 0..MAX_MASKS {
        let mut one = inline.get(k).map_or([0.0; MASK_WORDS], |m| mask_words(m));
        if mutation == 15 {
            one[6] = 0.0;
        }
        words.extend_from_slice(&one);
    }
    debug_assert_eq!(
        words.len(),
        4 * (LAYER_MEMBERS.len() - 1) + MASK_WORDS * MAX_MASKS
    );
    words
}

fn mask_words(m: &MaskShape) -> [f32; MASK_WORDS] {
    let coverage = match m.coverage {
        MaskCoverage::Rect => 0.0,
        MaskCoverage::Outline => 1.0,
        MaskCoverage::FillRect => 2.0,
        MaskCoverage::FillOutline => 3.0,
    };
    let [left, top, right, bottom] = m.rect;
    [
        coverage,
        m.outline[0] as f32,
        m.outline[1] as f32,
        0.0,
        f32::from(u8::from(m.invert)),
        m.opacity,
        m.feather,
        0.0,
        left,
        top,
        right,
        bottom,
    ]
}

pub fn mip_chain(rgba: &[u8], width: u32, height: u32) -> Vec<(Vec<u8>, u32, u32)> {
    let texel = |x: i64, y: i64| {
        let x = x.clamp(0, i64::from(width) - 1) as u32;
        let y = y.clamp(0, i64::from(height) - 1) as u32;
        let at = ((y * width + x) * 4) as usize;
        let a = f64::from(rgba[at + 3]) / 255.0;
        [
            f64::from(rgba[at]) / 255.0 * a,
            f64::from(rgba[at + 1]) / 255.0 * a,
            f64::from(rgba[at + 2]) / 255.0 * a,
            a,
        ]
    };
    let mut levels = vec![(rgba.to_vec(), width, height)];
    let mut k = 1;
    loop {
        let (nw, nh) = (((width - 1) >> k) + 1, ((height - 1) >> k) + 1);
        let mut dst = vec![0u8; (nw * nh * 4) as usize];
        for y in 0..nh {
            for x in 0..nw {
                let u = (f64::from(x) + 0.5) * f64::from(width) / f64::from(nw) - 0.5;
                let v = (f64::from(y) + 0.5) * f64::from(height) / f64::from(nh) - 0.5;
                let (x0, y0) = (u.floor(), v.floor());
                let (fx, fy) = (u - x0, v - y0);
                let (x0, y0) = (x0 as i64, y0 as i64);
                let mut p = [0.0f64; 4];
                for (dx, dy, w) in [
                    (0, 0, (1.0 - fx) * (1.0 - fy)),
                    (1, 0, fx * (1.0 - fy)),
                    (0, 1, (1.0 - fx) * fy),
                    (1, 1, fx * fy),
                ] {
                    let t = texel(x0 + dx, y0 + dy);
                    for c in 0..4 {
                        p[c] += t[c] * w;
                    }
                }
                let at = ((y * nw + x) * 4) as usize;
                for c in 0..3 {
                    let straight = if p[3] > 0.0 { p[c] / p[3] } else { 0.0 };
                    dst[at + c] = (straight * 255.0).round().clamp(0.0, 255.0) as u8;
                }
                dst[at + 3] = (p[3] * 255.0).round() as u8;
            }
        }
        levels.push((dst, nw, nh));
        if nw == 1 && nh == 1 {
            break;
        }
        k += 1;
    }
    levels
}

#[derive(Clone)]
enum PictureBacking {
    Pooled(Arc<PooledTexture>),
    Owned(Arc<wgpu::Texture>),
}

#[derive(Clone)]
pub struct Picture {
    id: u64,
    levels: Vec<wgpu::TextureView>,
    backing: Option<PictureBacking>,
    /// The video stream's tagged transfer characteristic when known (used to skip redundant
    /// declared HDR tone-mapping passes on already-tagged PQ/HLG streams).
    stream_transfer: Option<editor_types::Transfer>,
}

/// A picture whose layer styles ([`crate::styles::LayerStyler::defer`]) the compositor draws as it draws this one,
/// at the canvas's own size and place. Its underlying texture is unstyled and intentionally inaccessible outside
/// `editor-gpu`: only the compositor's layer passes accept it via [`CompositeSource`].
#[derive(Clone)]
pub struct StyledPicture {
    picture: Picture,
    styles: Arc<StyledLayer>,
}

impl StyledPicture {
    pub(crate) fn new(picture: Picture, styles: StyledLayer) -> Self {
        Self {
            picture,
            styles: Arc::new(styles),
        }
    }

    pub(crate) fn layer_level(&self, level: u32) -> &wgpu::TextureView {
        self.picture.layer_level(level)
    }

    pub(crate) fn styles(&self) -> &StyledLayer {
        &self.styles
    }
}

/// A layer source accepted by [`Compositor`]: either a concrete [`Picture`] or a [`StyledPicture`] whose deferred
/// styles the compositor draws in its layer pass.
#[derive(Clone, Copy)]
pub enum CompositeSource<'a> {
    Picture(&'a Picture),
    Styled(&'a StyledPicture),
}

impl<'a> CompositeSource<'a> {
    fn layer_level(self, level: u32) -> &'a wgpu::TextureView {
        match self {
            Self::Picture(p) => p.layer_level(level),
            Self::Styled(s) => s.layer_level(level),
        }
    }

    fn styles(self) -> Option<&'a StyledLayer> {
        match self {
            Self::Picture(_) => None,
            Self::Styled(s) => Some(s.styles()),
        }
    }
}

impl<'a> From<&'a Picture> for CompositeSource<'a> {
    fn from(picture: &'a Picture) -> Self {
        Self::Picture(picture)
    }
}

impl<'a> From<&'a StyledPicture> for CompositeSource<'a> {
    fn from(styled: &'a StyledPicture) -> Self {
        Self::Styled(styled)
    }
}

impl Picture {
    pub fn upload(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rgba: &[u8],
        (width, height): (u32, u32),
    ) -> Self {
        let levels = mip_chain(rgba, width, height)
            .into_iter()
            .map(|(data, w, h)| {
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("picture level"),
                    size: wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                queue.write_texture(
                    texture.as_image_copy(),
                    &data,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(w * 4),
                        rows_per_image: Some(h),
                    },
                    texture.size(),
                );
                texture.create_view(&Default::default())
            })
            .collect();
        Self {
            id: next_picture_id(),
            levels,
            backing: None,
            stream_transfer: None,
        }
    }

    pub fn from_view(view: wgpu::TextureView) -> Self {
        Self {
            id: next_picture_id(),
            levels: vec![view],
            backing: None,
            stream_transfer: None,
        }
    }

    pub fn from_pooled(pooled: PooledTexture) -> Self {
        let view = pooled.view().clone();
        Self {
            id: next_picture_id(),
            levels: vec![view],
            backing: Some(PictureBacking::Pooled(Arc::new(pooled))),
            stream_transfer: None,
        }
    }

    pub(crate) fn from_mipmapped(texture: wgpu::Texture, levels: Vec<wgpu::TextureView>) -> Self {
        Self {
            id: next_picture_id(),
            levels,
            backing: Some(PictureBacking::Owned(Arc::new(texture))),
            stream_transfer: None,
        }
    }

    pub fn with_stream_transfer(mut self, transfer: editor_types::Transfer) -> Self {
        self.stream_transfer = Some(transfer);
        self
    }

    pub fn stream_transfer(&self) -> Option<editor_types::Transfer> {
        self.stream_transfer
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn mip_level_count(&self) -> u32 {
        self.levels.len() as u32
    }

    pub fn level(&self, level: u32) -> &wgpu::TextureView {
        self.layer_level(level)
    }

    pub fn texture(&self) -> Option<&wgpu::Texture> {
        match self.backing.as_ref()? {
            PictureBacking::Pooled(pooled) => Some(pooled.texture()),
            PictureBacking::Owned(texture) => Some(texture.as_ref()),
        }
    }

    fn layer_level(&self, level: u32) -> &wgpu::TextureView {
        &self.levels[(level as usize).min(self.levels.len() - 1)]
    }
}

/// The layer module for a styled picture: the styles' composite as group 1 and `layer_source` drawing it.
/// The layer pass of a styled picture, with the blend modes of `working`.
pub(crate) fn styled_layer_wgsl(working: WorkingFormat) -> String {
    format!(
        "{FULL_TRIANGLE_WGSL}{}{MASK_COMMON_WGSL}{LAYER_WGSL}{}{STYLED_SOURCE_WGSL}",
        working::shader_source(working, blend::BLEND_MODES_WGSL),
        crate::styles::COMPOSITE_WGSL.replace("@group(0)", "@group(1)")
    )
}

fn uniform(device: &wgpu::Device, words: &[f32]) -> wgpu::Buffer {
    buffer(device, words, wgpu::BufferUsages::UNIFORM)
}

fn buffer(device: &wgpu::Device, words: &[f32], usage: wgpu::BufferUsages) -> wgpu::Buffer {
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("composite"),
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

impl Compositor {
    /// `format` is the canvas format; `working` selects the blend modes' variant (a `Float32` project's blend modes
    /// keep values above 1.0). Layers accumulate in `Rgba32Float` either way: a layer in the normal blend mode is blended
    /// over the accumulator in place where the device blends that format, every other layer in the shader.
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, working: WorkingFormat) -> Self {
        Self::with_pool(device, format, working, TexturePool::default())
    }

    pub fn with_pool(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        working: WorkingFormat,
        pool: TexturePool,
    ) -> Self {
        let blend_modes = working::shader_source(working, blend::BLEND_MODES_WGSL);
        let layer_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("composite layer"),
            entries: &[
                texture_entry(0),
                texture_entry(1),
                uniform_entry(2),
                texture_entry(3),
            ],
        });
        let final_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("composite final"),
            entries: &[texture_entry(1), uniform_entry(2)],
        });
        let mip_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("composite mip"),
            entries: &[texture_entry(0), uniform_entry(1)],
        });
        let layer_pipeline = pipeline(
            device,
            "composite layer",
            format!(
                "{FULL_TRIANGLE_WGSL}{blend_modes}{MASK_COMMON_WGSL}{LAYER_WGSL}{PICTURE_SOURCE_WGSL}"
            ),
            &layer_layout,
            ACCUMULATOR,
        );
        let final_pipeline = pipeline(
            device,
            "composite final",
            format!("{FULL_TRIANGLE_WGSL}{FINAL_WGSL}"),
            &final_layout,
            format,
        );
        let mip_pipeline = pipeline(
            device,
            "composite mip",
            format!("{FULL_TRIANGLE_WGSL}{MIP_DOWNSAMPLE_WGSL}"),
            &mip_layout,
            format,
        );
        let place_pipeline = pipeline_at(
            device,
            "composite place",
            format!(
                "{FULL_TRIANGLE_WGSL}{blend_modes}{MASK_COMMON_WGSL}{LAYER_WGSL}{PICTURE_SOURCE_WGSL}"
            ),
            &layer_layout,
            (format, "place"),
        );
        let style_layout = crate::styles::composite_layout(device);
        let styled_source = styled_layer_wgsl(working);
        let styled_layouts = [Some(&layer_layout), Some(&style_layout)];
        let styled_layer_pipeline = pipeline_with(
            device,
            "composite styled layer",
            styled_source.clone(),
            &styled_layouts,
            (ACCUMULATOR, "fs"),
        );
        let styled_place_pipeline = pipeline_with(
            device,
            "composite styled place",
            styled_source.clone(),
            &styled_layouts,
            (format, "place"),
        );
        let blendable = ACCUMULATOR
            .guaranteed_format_features(device.features())
            .flags
            .contains(wgpu::TextureFormatFeatureFlags::BLENDABLE);
        let over_target = wgpu::ColorTargetState {
            format: ACCUMULATOR,
            blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        };
        let over = blendable.then(|| {
            (
                pipeline_target(
                    device,
                    "composite layer over",
                    format!(
                        "{FULL_TRIANGLE_WGSL}{blend_modes}{MASK_COMMON_WGSL}{LAYER_WGSL}{PICTURE_SOURCE_WGSL}"
                    ),
                    &[Some(&layer_layout)],
                    (over_target.clone(), "layer_over"),
                ),
                pipeline_target(
                    device,
                    "composite styled layer over",
                    styled_source,
                    &styled_layouts,
                    (over_target, "layer_over"),
                ),
            )
        });
        Self {
            format,
            layer_pipeline,
            final_pipeline,
            place_pipeline,
            mip_pipeline,
            layer_layout,
            final_layout,
            mip_layout,
            pool,
            mutation: 0,
            working,
            styled_layer_pipeline,
            styled_place_pipeline,
            matte: matte::MattePass::new(device, format),
            over,
            still_cache: Mutex::new(VecDeque::with_capacity(MAX_CONVERTED_STILLS)),
        }
    }

    pub fn pool(&self) -> &TexturePool {
        &self.pool
    }

    /// Generates a full mip chain for `source` (`size` texels) in the compositor's format,
    /// using premultiplied-alpha area-weighted downsampling without clamping scene-linear RGB.
    pub fn build_mip_chain(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        source: &Picture,
        (width, height): (u32, u32),
    ) -> Picture {
        let w = width.max(1);
        let h = height.max(1);
        let mip_count = w.max(h).ilog2() + 1;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("converted still mipped"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: mip_count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let views: Vec<wgpu::TextureView> = (0..mip_count)
            .map(|level| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    label: Some("converted still mip level"),
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let encode_step = |encoder: &mut wgpu::CommandEncoder,
                           src_view: &wgpu::TextureView,
                           dst_view: &wgpu::TextureView,
                           (dw, dh): (u32, u32)| {
            let params = uniform(device, &[dw as f32, dh as f32, 0.0, 0.0]);
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("composite mip"),
                layout: &self.mip_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(src_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: params.as_entire_binding(),
                    },
                ],
            });
            Self::pass(encoder, dst_view, Some((&self.mip_pipeline, &group)));
        };
        encode_step(encoder, source.level(0), &views[0], (w, h));
        for level in 1..mip_count as usize {
            let dw = (w >> level).max(1);
            let dh = (h >> level).max(1);
            encode_step(encoder, &views[level - 1], &views[level], (dw, dh));
        }
        Picture::from_mipmapped(texture, views)
    }

    /// Looks up a previously colour-managed and mipmapped still image for `(media_id, kit_hash, source, size)`.
    pub fn cached_converted_still(
        &self,
        media_id: &str,
        kit_hash: u64,
        source: &Picture,
        size: (u32, u32),
    ) -> Option<Picture> {
        let key = StillCacheKey {
            media_id: media_id.to_owned(),
            kit_hash,
            source_id: source.id(),
            format: self.format,
            size,
        };
        let mut cache = self.still_cache.lock().ok()?;
        let pos = cache.iter().position(|(k, _)| *k == key)?;
        let entry = cache.remove(pos)?;
        let picture = entry.1.clone();
        cache.push_back(entry);
        Some(picture)
    }

    /// Stores a colour-managed and mipmapped still image in the compositor's bounded per-device LRU cache.
    pub fn store_converted_still(
        &self,
        media_id: &str,
        kit_hash: u64,
        source: &Picture,
        size: (u32, u32),
        converted: Picture,
    ) {
        let key = StillCacheKey {
            media_id: media_id.to_owned(),
            kit_hash,
            source_id: source.id(),
            format: self.format,
            size,
        };
        if let Ok(mut cache) = self.still_cache.lock() {
            if let Some(pos) = cache.iter().position(|(k, _)| *k == key) {
                cache.remove(pos);
            } else if cache.len() >= MAX_CONVERTED_STILLS {
                cache.pop_front();
            }
            cache.push_back((key, converted));
        }
    }

    /// Number of converted stills currently cached on this compositor.
    pub fn converted_still_cache_len(&self) -> usize {
        self.still_cache.lock().map_or(0, |c| c.len())
    }

    /// The working format the compositor's blend modes were compiled for.
    pub fn working(&self) -> WorkingFormat {
        self.working
    }

    pub fn with_mutation(mut self, mutation: u32) -> Self {
        self.mutation = mutation;
        self
    }

    /// The compositor as on a device whose accumulator format does not blend: every layer reads the accumulator in its
    /// own pass and writes the other one.
    pub fn without_blending(mut self) -> Self {
        self.over = None;
        self
    }

    fn accumulators(&self, device: &wgpu::Device, size: (u32, u32)) -> [PooledTexture; 2] {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        [
            self.pool
                .take(device, "composite accumulator", size, ACCUMULATOR, usage),
            self.pool
                .take(device, "composite accumulator", size, ACCUMULATOR, usage),
        ]
    }

    fn clear(encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, value: f64) {
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("composite mask clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: value,
                        g: value,
                        b: value,
                        a: value,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    }

    fn pass(
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        draw: Option<(&wgpu::RenderPipeline, &wgpu::BindGroup)>,
    ) {
        Self::pass_groups(
            encoder,
            target,
            draw.map(|(pipeline, group)| (pipeline, [group])),
        )
    }

    /// [`Compositor::pass`] binding `N` groups, in order from group 0.
    fn pass_groups<const N: usize>(
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        draw: Option<(&wgpu::RenderPipeline, [&wgpu::BindGroup; N])>,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("composite"),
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
        });
        if let Some((pipeline, groups)) = draw {
            pass.set_pipeline(pipeline);
            for (index, group) in groups.iter().enumerate() {
                pass.set_bind_group(index as u32, *group, &[]);
            }
            pass.draw(0..3, 0..1);
        }
    }

    pub fn encode_layers<'a, S>(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        canvas: &wgpu::Texture,
        background: [u8; 3],
        layers: &[(LayerPlacement, S, Option<&Picture>)],
    ) where
        S: Into<CompositeSource<'a>> + Copy,
    {
        let code = |c: u8| f32::from(c) / 255.0;
        let background = [
            code(background[0]),
            code(background[1]),
            code(background[2]),
            1.0,
        ];
        self.composite(device, encoder, canvas, background, layers);
    }

    /// [`Compositor::encode_layers`] over a background given as a working-space colour rather than display codes:
    /// a colour-managed project's background after its input transform.
    pub fn encode_layers_over<'a, S>(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        canvas: &wgpu::Texture,
        background: [f32; 3],
        layers: &[(LayerPlacement, S, Option<&Picture>)],
    ) where
        S: Into<CompositeSource<'a>> + Copy,
    {
        let [r, g, b] = background;
        self.composite(device, encoder, canvas, [r, g, b, 1.0], layers);
    }

    pub fn encode(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        canvas: &wgpu::Texture,
        background: [u8; 3],
        layers: &[(LayerPlacement, &Picture)],
    ) {
        let wrapped: Vec<_> = layers
            .iter()
            .map(|(p, pic)| (p.clone(), CompositeSource::Picture(pic), None))
            .collect();
        self.encode_layers(device, encoder, canvas, background, &wrapped);
    }

    pub fn encode_picture_layers<'a, S>(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        layers: &[(LayerPlacement, S, Option<&Picture>)],
    ) where
        S: Into<CompositeSource<'a>> + Copy,
    {
        self.composite(device, encoder, target, [0.0, 0.0, 0.0, -1.0], layers);
    }

    /// One layer alone on `canvas` (a texture in the compositor's format), straight colour, in a single pass: what
    /// [`Compositor::encode_picture_layers`] draws for that one layer, less the accumulator's round trip, which can
    /// round the colour of a translucent pixel differently. The layer's blend mode is not applied.
    pub fn encode_placed<'a>(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        canvas: &wgpu::Texture,
        (placement, picture, mask): (
            &LayerPlacement,
            impl Into<CompositeSource<'a>>,
            Option<&Picture>,
        ),
    ) {
        let source = picture.into();
        let size = (canvas.width(), canvas.height());
        let level = if self.mutation == 10 {
            0
        } else {
            placement.mip_level
        };
        let buffer = uniform(
            device,
            &layer_words(placement, self.mutation, size, mask.is_some()),
        );
        // `base` is never read and the mask only when there is one: the picture stands in for both.
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("composite place"),
            layout: &self.layer_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(source.layer_level(level)),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(source.layer_level(level)),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(
                        mask.map_or(source.layer_level(level), |m| m.level(0)),
                    ),
                },
            ],
        });
        let view = canvas.create_view(&Default::default());
        match source.styles() {
            Some(styles) => Self::pass_groups(
                encoder,
                &view,
                Some((&self.styled_place_pipeline, [&group, styles.group()])),
            ),
            None => Self::pass(encoder, &view, Some((&self.place_pipeline, &group))),
        }
    }

    pub fn encode_picture(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        layers: &[(LayerPlacement, &Picture)],
    ) {
        let wrapped: Vec<_> = layers
            .iter()
            .map(|(p, pic)| (p.clone(), CompositeSource::Picture(pic), None))
            .collect();
        self.encode_picture_layers(device, encoder, target, &wrapped);
    }

    fn composite<'a, S>(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        canvas: &wgpu::Texture,
        background: [f32; 4],
        layers: &[(LayerPlacement, S, Option<&Picture>)],
    ) where
        S: Into<CompositeSource<'a>> + Copy,
    {
        let size = (canvas.width(), canvas.height());
        let accumulators = self.accumulators(device, size);
        let mut current = 0;
        let ones = if layers.iter().any(|(_, _, mask)| mask.is_none()) {
            let t = self.pool.take(
                device,
                "composite mask ones",
                (1, 1),
                wgpu::TextureFormat::R32Float,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            );
            Self::clear(encoder, t.view(), 1.0);
            Some(t)
        } else {
            None
        };
        let mip = |placement: &LayerPlacement| {
            if self.mutation == 10 {
                0
            } else {
                placement.mip_level
            }
        };
        // A layer's bind group, `base` the accumulator it reads; none for a layer with no mask to bind.
        let group = |(placement, source, mask_pic): (
            &LayerPlacement,
            CompositeSource<'a>,
            Option<&Picture>,
        ),
                     base: &wgpu::TextureView| {
            let mask = match (mask_pic, ones.as_ref()) {
                (Some(m), _) => m.level(0),
                (None, Some(o)) => o.view(),
                (None, None) => return None,
            };
            let buffer = uniform(
                device,
                &layer_words(placement, self.mutation, size, mask_pic.is_some()),
            );
            Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("composite layer"),
                layout: &self.layer_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(
                            source.layer_level(mip(placement)),
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(base),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(mask),
                    },
                ],
            }))
        };
        let blends =
            |p: &LayerPlacement| self.over.is_some() && (p.blend_mode == 0 || self.mutation == 5);
        // Whether the accumulator holds anything yet: the first pass clears it.
        let mut started = false;
        for run in layers.chunk_by(|a, b| blends(&a.0) == blends(&b.0)) {
            match (&self.over, run.first()) {
                (Some((plain, styled)), Some(first)) if blends(&first.0) => {
                    // The layers of a run in the normal blend mode, drawn over the accumulator in one pass; the one
                    // drawn on cannot also be bound, so the other stands in for `base`, which `layer_over` does not read.
                    let draws: Vec<_> = run
                        .iter()
                        .filter_map(|(placement, picture, mask_pic)| {
                            let source: CompositeSource<'a> = (*picture).into();
                            let bound = group(
                                (placement, source, *mask_pic),
                                accumulators[1 - current].view(),
                            )?;
                            Some((bound, source.styles()))
                        })
                        .collect();
                    let load = if started {
                        wgpu::LoadOp::Load
                    } else {
                        wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                    };
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("composite over"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: accumulators[current].view(),
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load,
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: None,
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                    for (bound, styles) in &draws {
                        match styles {
                            Some(styles) => {
                                pass.set_pipeline(styled);
                                pass.set_bind_group(1, styles.group(), &[]);
                            }
                            None => pass.set_pipeline(plain),
                        }
                        pass.set_bind_group(0, bound, &[]);
                        pass.draw(0..3, 0..1);
                    }
                    started = true;
                }
                _ => {
                    if !started {
                        Self::pass(encoder, accumulators[current].view(), None);
                        started = true;
                    }
                    for (placement, picture, mask_pic) in run {
                        let source: CompositeSource<'a> = (*picture).into();
                        let Some(bound) =
                            group((placement, source, *mask_pic), accumulators[current].view())
                        else {
                            continue;
                        };
                        let target = accumulators[1 - current].view();
                        match source.styles() {
                            Some(styles) => Self::pass_groups(
                                encoder,
                                target,
                                Some((&self.styled_layer_pipeline, [&bound, styles.group()])),
                            ),
                            None => {
                                Self::pass(encoder, target, Some((&self.layer_pipeline, &bound)))
                            }
                        }
                        current = 1 - current;
                    }
                }
            }
        }
        if !started {
            Self::pass(encoder, accumulators[current].view(), None);
        }
        let buffer = uniform(device, &background);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("composite final"),
            layout: &self.final_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(accumulators[current].view()),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: buffer.as_entire_binding(),
                },
            ],
        });
        let canvas_view = canvas.create_view(&Default::default());
        Self::pass(encoder, &canvas_view, Some((&self.final_pipeline, &group)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::Gpu;

    fn half_to_f32(h: u16) -> f32 {
        let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
        let exp = i32::from((h >> 10) & 0x1f);
        let frac = f32::from(h & 0x3ff);
        if exp == 31 {
            return if frac == 0.0 {
                sign * f32::INFINITY
            } else {
                f32::NAN
            };
        }
        sign * match exp {
            0 => frac * 2f32.powi(-24),
            _ => (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
        }
    }

    fn picture(gpu: &Gpu, (w, h): (u32, u32), rgba: &[u8]) -> wgpu::Texture {
        let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("picture"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        gpu.queue.write_texture(
            t.as_image_copy(),
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            t.size(),
        );
        t
    }

    fn canvas(gpu: &Gpu, (w, h): (u32, u32), format: wgpu::TextureFormat) -> wgpu::Texture {
        gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("canvas"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    }

    fn codes(gpu: &Gpu, canvas: &wgpu::Texture, mut encoder: wgpu::CommandEncoder) -> Vec<u8> {
        let (w, h) = (canvas.width(), canvas.height());
        let texel = if canvas.format() == wgpu::TextureFormat::Rgba32Float {
            16
        } else {
            8
        };
        let row = (w * texel).next_multiple_of(256);
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: u64::from(row * h),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            canvas.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(h),
                },
            },
            canvas.size(),
        );
        gpu.queue.submit([encoder.finish()]);
        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        let bytes = slice.get_mapped_range().expect("mapped").to_vec();
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w * 4 {
                let v = if texel == 16 {
                    let at = (y * row + x * 4) as usize;
                    f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
                } else {
                    let at = (y * row + x * 2) as usize;
                    half_to_f32(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
                };
                out.push((v * 255.0).round().clamp(0.0, 255.0) as u8);
            }
        }
        out
    }

    const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];

    fn stored(gpu: &Gpu, canvas: &wgpu::Texture, mut encoder: wgpu::CommandEncoder) -> Vec<f32> {
        let (w, h) = (canvas.width(), canvas.height());
        let texel = match canvas.format() {
            wgpu::TextureFormat::Rgba32Float => 16,
            wgpu::TextureFormat::Rgba16Float => 8,
            wgpu::TextureFormat::Rgba8Unorm => 4,
            f => panic!("{f:?}"),
        };
        let row = (w * texel).next_multiple_of(256);
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: u64::from(row * h),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            canvas.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(h),
                },
            },
            canvas.size(),
        );
        gpu.queue.submit([encoder.finish()]);
        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        let bytes = slice.get_mapped_range().expect("mapped").to_vec();
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w * 4 {
                out.push(if texel == 16 {
                    let at = (y * row + x * 4) as usize;
                    f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
                } else if texel == 8 {
                    let at = (y * row + x * 2) as usize;
                    half_to_f32(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
                } else {
                    f32::from(bytes[(y * row + x) as usize]) / 255.0
                });
            }
        }
        out
    }

    #[test]
    fn a_picture_kept_in_half_floats_preserves_sub_8bit_precision() {
        let gpu = Gpu::new(true).expect("the GPU");
        let size = (4, 1);
        let rgba = [255u8, 255, 255, 255].repeat(4);
        let pic = picture(&gpu, size, &rgba);
        let view = Picture::from_view(pic.create_view(&Default::default()));
        let compositor = Compositor::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        );
        let mut placement = whole(size);
        let exact_alpha = 128.5 / 255.0;
        placement.opacity = exact_alpha;
        let layers = [(placement, &view)];
        let half = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("picture (half)"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        compositor.encode_picture(&gpu.device, &mut encoder, &half, &layers);
        let straight = stored(&gpu, &half, encoder);
        let out_alpha = straight[3];
        assert!(
            (out_alpha - exact_alpha).abs() < 0.001,
            "expected half-float opacity ~{exact_alpha}, got {out_alpha}"
        );
        assert!(
            (out_alpha * 255.0 - 128.0).abs() > 0.25 && (out_alpha * 255.0 - 129.0).abs() > 0.25,
            "opacity should not be quantized to 8-bit steps: {out_alpha}"
        );
        assert!((straight[0] - 1.0).abs() < 0.002);
    }

    fn whole(size: (u32, u32)) -> LayerPlacement {
        LayerPlacement {
            to_layer: IDENTITY,
            media: [0.0, 0.0, size.0 as f32, size.1 as f32],
            viewport: [0.0, 0.0, size.0 as f32, size.1 as f32],
            opacity: 1.0,
            blend_mode: 0,
            rounded: None,
            mip_level: 0,
            feather: [0.0; 4],
            masks: Default::default(),
        }
    }

    #[test]
    fn a_placed_layer_matches_the_same_layer_composited_alone() {
        let gpu = Gpu::new(true).expect("the GPU");
        let rgba: Vec<u8> = (0..64u8)
            .flat_map(|i| [i * 4, 255 - i * 3, i.wrapping_mul(37), 40 + i * 3])
            .collect();
        let pic = picture(&gpu, (8, 8), &rgba);
        let view = Picture::from_view(pic.create_view(&Default::default()));
        let compositor = Compositor::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        );
        let mut placement = whole((8, 8));
        placement.to_layer = [0.45, 0.05, -0.7, -0.05, 0.45, -0.3];
        placement.opacity = 0.6;
        let size = (20, 14);
        let composited = canvas(&gpu, size, wgpu::TextureFormat::Rgba16Float);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        compositor.encode_picture_layers(
            &gpu.device,
            &mut encoder,
            &composited,
            &[(placement.clone(), &view, None)],
        );
        let composited = stored(&gpu, &composited, encoder);
        let placed = canvas(&gpu, size, wgpu::TextureFormat::Rgba16Float);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        compositor.encode_placed(
            &gpu.device,
            &mut encoder,
            &placed,
            (&placement, &view, None),
        );
        let placed = stored(&gpu, &placed, encoder);
        assert!(
            composited.iter().any(|&v| v > 0.0 && v < 0.6),
            "translucent pixels drawn"
        );
        for (i, (p, c)) in placed.iter().zip(&composited).enumerate() {
            assert!(
                (p - c).abs() <= 1.0 / 1024.0,
                "value {i}: placed {p}, composited {c}"
            );
        }
    }

    #[test]
    fn every_code_comes_back_through_the_canvas() {
        let gpu = Gpu::new(true).expect("the GPU");
        let rgba: Vec<u8> = (0..=255u8)
            .flat_map(|c| [c, 255 - c, c / 2 + 64, 255])
            .collect();
        let pic = picture(&gpu, (256, 1), &rgba);
        let view = Picture::from_view(pic.create_view(&Default::default()));
        for format in [
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureFormat::Rgba32Float,
        ] {
            let target = canvas(&gpu, (256, 1), format);
            let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            compositor.encode(
                &gpu.device,
                &mut encoder,
                &target,
                [0, 0, 0],
                &[(whole((256, 1)), &view)],
            );
            assert_eq!(codes(&gpu, &target, encoder), rgba, "{format:?}");
        }
    }

    #[test]
    fn the_layer_uniform_is_packed_where_the_shader_reads_it() {
        let source = format!(
            "{FULL_TRIANGLE_WGSL}{}{MASK_COMMON_WGSL}{LAYER_WGSL}{PICTURE_SOURCE_WGSL}",
            blend::BLEND_MODES_WGSL
        );
        let module = wgpu::naga::front::wgsl::parse_str(&source).expect("the layer shader parses");
        let members = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("Layer"))
            .and_then(|(_, t)| match &t.inner {
                wgpu::naga::TypeInner::Struct { members, span } => Some((members.clone(), *span)),
                _ => None,
            })
            .expect("the shader's Layer struct");
        let (members, span) = members;
        let read: Vec<(String, u32)> = members
            .iter()
            .map(|m| (m.name.clone().unwrap_or_default(), m.offset))
            .collect();
        let packed: Vec<(String, u32)> = LAYER_MEMBERS
            .iter()
            .enumerate()
            .map(|(i, name)| ((*name).to_owned(), 16 * i as u32))
            .collect();
        assert_eq!(read, packed);
        let words = layer_words(&whole((4, 2)), 0, (4, 2), false);
        assert_eq!(span as usize, 4 * words.len());
        let mask = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("Mask"))
            .and_then(|(_, t)| match &t.inner {
                wgpu::naga::TypeInner::Struct { members, span } => {
                    Some((members.iter().map(|m| m.offset).collect::<Vec<_>>(), *span))
                }
                _ => None,
            })
            .expect("the shader's Mask struct");
        assert_eq!(mask, (vec![0, 16, 32], 4 * MASK_WORDS as u32));
        assert_eq!(&words[20..22], &[4.0, 2.0], "canvas");
    }

    #[test]
    fn a_mip_level_is_the_mean_of_four_premultiplied() {
        let rgba = [255, 255, 255, 255, 0, 0, 0, 255, 255, 0, 0, 128, 0, 0, 0, 0];
        let chain = mip_chain(&rgba, 2, 2);
        assert_eq!(chain.len(), 2);
        let (one, w, h) = &chain[1];
        assert_eq!((*w, *h), (1, 1));
        assert_eq!(one, &vec![153, 102, 102, 160]);
        let row: Vec<u8> = [0u8, 40, 80, 120, 160, 200, 240, 255]
            .iter()
            .flat_map(|&v| [v, v, v, 255])
            .collect();
        let chain = mip_chain(&row, 8, 1);
        assert_eq!(chain[2].0, vec![60, 60, 60, 255, 220, 220, 220, 255]);
        let odd = [10, 10, 10, 255, 20, 20, 20, 255, 200, 200, 200, 255];
        let level = &mip_chain(&odd, 3, 1)[1];
        assert_eq!((level.1, level.2), (2, 1));
        assert_eq!(level.0, vec![13, 13, 13, 255, 155, 155, 155, 255]);
    }

    #[test]
    fn the_viewport_clips_and_the_background_shows() {
        let gpu = Gpu::new(true).expect("the GPU");
        let rgba: Vec<u8> = (0..8 * 4).flat_map(|_| [200u8, 200, 200, 255]).collect();
        let pic = picture(&gpu, (8, 4), &rgba);
        let format = wgpu::TextureFormat::Rgba32Float;
        let target = canvas(&gpu, (8, 4), format);
        let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let view = Picture::from_view(pic.create_view(&Default::default()));
        let placement = LayerPlacement {
            to_layer: [-1.0, 0.0, 8.0, 0.0, 1.0, 0.0],
            viewport: [2.0, 1.0, 4.0, 2.0],
            ..whole((8, 4))
        };
        compositor.encode(
            &gpu.device,
            &mut encoder,
            &target,
            [32, 32, 32],
            &[(placement, &view)],
        );
        let out = codes(&gpu, &target, encoder);
        for y in 0..4 {
            for x in 0..8 {
                let inside = (2..6).contains(&x) && (1..3).contains(&y);
                let expected = if inside { 200 } else { 32 };
                assert_eq!(out[(y * 8 + x) * 4], expected, "pixel ({x}, {y})");
                assert_eq!(out[(y * 8 + x) * 4 + 3], 255, "alpha ({x}, {y})");
            }
        }
    }

    #[test]
    fn a_multiply_layer_multiplies_what_is_under_it_and_not_the_background() {
        let gpu = Gpu::new(true).expect("the GPU");
        let format = wgpu::TextureFormat::Rgba32Float;
        let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
        let flat = |c: u8| picture(&gpu, (4, 1), &[c, c, c, 255].repeat(4));
        let (under, top) = (flat(200), flat(100));
        let (under_view, top_view) = (
            Picture::from_view(under.create_view(&Default::default())),
            Picture::from_view(top.create_view(&Default::default())),
        );
        let multiply = LayerPlacement {
            blend_mode: blend_index("multiply").unwrap(),
            ..whole((4, 1))
        };
        let target = canvas(&gpu, (4, 1), format);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        compositor.encode(
            &gpu.device,
            &mut encoder,
            &target,
            [50, 50, 50],
            &[(whole((4, 1)), &under_view), (multiply.clone(), &top_view)],
        );
        assert_eq!(codes(&gpu, &target, encoder)[0], 78);
        let target = canvas(&gpu, (4, 1), format);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        compositor.encode(
            &gpu.device,
            &mut encoder,
            &target,
            [50, 50, 50],
            &[(multiply, &top_view)],
        );
        assert_eq!(codes(&gpu, &target, encoder)[0], 100);
    }

    #[test]
    fn normal_layers_blended_in_place_match_the_round_trip() {
        let gpu = Gpu::new(true).expect("the GPU");
        let size = (61, 37);
        let blended = Compositor::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        );
        assert!(
            blended.over.is_some(),
            "the accumulator blends on this device"
        );
        let round_trip = Compositor::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        )
        .without_blending();
        // Translucent, unevenly coloured pictures, a coverage picture with every level, and a turned, scaled layer.
        let mut seed = 0x9e37_79b9_u32;
        let mut noise = |n: usize| -> Vec<u8> {
            (0..n)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    (seed >> 24) as u8
                })
                .collect()
        };
        let pixels = (size.0 * size.1) as usize;
        let textures: Vec<wgpu::Texture> = (0..5)
            .map(|_| picture(&gpu, size, &noise(pixels * 4)))
            .collect();
        let pictures: Vec<Picture> = textures
            .iter()
            .map(|t| Picture::from_view(t.create_view(&Default::default())))
            .collect();
        let coverage = picture(&gpu, size, &noise(pixels * 4));
        let coverage = Picture::from_view(coverage.create_view(&Default::default()));
        let (sin, cos) = 0.4f32.sin_cos();
        let (scale, o) = (0.8f32, [9.5f32, -4.25f32]);
        let turned = LayerPlacement {
            to_layer: [
                cos / scale,
                sin / scale,
                -(cos * o[0] + sin * o[1]) / scale,
                -sin / scale,
                cos / scale,
                -(-sin * o[0] + cos * o[1]) / scale,
            ],
            opacity: 0.7,
            ..whole(size)
        };
        let mode = |name: &str, opacity: f32| LayerPlacement {
            blend_mode: blend_index(name).unwrap(),
            opacity,
            ..whole(size)
        };
        // Normal runs at the start, between and at the end, broken by modes that read the backdrop.
        let layers: Vec<(LayerPlacement, &Picture, Option<&Picture>)> = vec![
            (whole(size), &pictures[0], None),
            (turned.clone(), &pictures[1], Some(&coverage)),
            (mode("multiply", 0.8), &pictures[2], None),
            (turned, &pictures[3], None),
            (mode("normal", 0.5), &pictures[4], Some(&coverage)),
            (mode("screen", 1.0), &pictures[1], Some(&coverage)),
            (mode("normal", 0.9), &pictures[2], None),
        ];
        let render = |compositor: &Compositor, background: Option<[u8; 3]>| {
            let target = canvas(&gpu, size, wgpu::TextureFormat::Rgba16Float);
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            match background {
                Some(b) => compositor.encode_layers(&gpu.device, &mut encoder, &target, b, &layers),
                None => {
                    compositor.encode_picture_layers(&gpu.device, &mut encoder, &target, &layers)
                }
            }
            stored(&gpu, &target, encoder)
        };
        for background in [Some([30, 60, 90]), None] {
            let (a, b) = (
                render(&blended, background),
                render(&round_trip, background),
            );
            let differing = a
                .iter()
                .zip(&b)
                .filter(|(x, y)| x.to_bits() != y.to_bits())
                .count();
            let worst = a
                .iter()
                .zip(&b)
                .map(|(x, y)| (x - y).abs())
                .fold(0.0f32, f32::max);
            assert_eq!(
                differing,
                0,
                "{background:?}: {differing} of {} channels differ, by up to {worst}",
                a.len()
            );
        }
    }

    #[test]
    fn super_whites_survive_both_compositing_paths_in_float32_only() {
        let gpu = Gpu::new(true).expect("the GPU");
        let size = (4, 1);
        let flat = |format: wgpu::TextureFormat, value: f32| {
            let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("flat picture"),
                size: wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let texel: Vec<u8> = if format == wgpu::TextureFormat::Rgba32Float {
                [value, value, value, 1.0]
                    .iter()
                    .flat_map(|c| c.to_le_bytes())
                    .collect()
            } else {
                [value, value, value, 1.0]
                    .iter()
                    .flat_map(|c| f32_to_f16_bits(*c).to_le_bytes())
                    .collect()
            };
            let bytes = texel.repeat((size.0 * size.1) as usize);
            gpu.queue.write_texture(
                t.as_image_copy(),
                &bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(size.0 * texel.len() as u32),
                    rows_per_image: Some(size.1),
                },
                t.size(),
            );
            Picture::from_view(t.create_view(&Default::default()))
        };
        let half = LayerPlacement {
            opacity: 0.5,
            ..whole(size)
        };
        let dodge = LayerPlacement {
            blend_mode: blend_index("linear-dodge").unwrap(),
            ..whole(size)
        };
        // Grey, a 4.0 layer at half opacity over it (2.25), a 0.25 layer in Linear Dodge (2.5 unclamped, 1.0 clamped),
        // the 4.0 layer at half opacity again: normal runs before and after a mode that reads the accumulator.
        for (format, working, dodged) in [
            (
                wgpu::TextureFormat::Rgba32Float,
                WorkingFormat::Float32,
                2.5,
            ),
            (
                wgpu::TextureFormat::Rgba16Float,
                WorkingFormat::Float16,
                1.0,
            ),
        ] {
            let top = 0.5 * 4.0 + 0.5 * dodged;
            let (grey, white, quarter) = (flat(format, 0.5), flat(format, 4.0), flat(format, 0.25));
            let blended = Compositor::new(&gpu.device, format, working);
            assert!(
                blended.over.is_some(),
                "the accumulator blends on this device"
            );
            let round_trip = Compositor::new(&gpu.device, format, working).without_blending();
            for (path, compositor) in [("in place", &blended), ("round trip", &round_trip)] {
                let draw = |layers: &[(LayerPlacement, &Picture, Option<&Picture>)]| {
                    let target = canvas(&gpu, size, format);
                    let mut encoder = gpu.device.create_command_encoder(&Default::default());
                    compositor.encode_picture_layers(&gpu.device, &mut encoder, &target, layers);
                    stored(&gpu, &target, encoder)[..4].to_vec()
                };
                let over = draw(&[(whole(size), &grey, None), (half.clone(), &white, None)]);
                assert_eq!(
                    over,
                    [2.25, 2.25, 2.25, 1.0],
                    "{working:?} {path}: 4.0 at half over grey"
                );
                let all = draw(&[
                    (whole(size), &grey, None),
                    (half.clone(), &white, None),
                    (dodge.clone(), &quarter, None),
                    (half.clone(), &white, None),
                ]);
                assert!(
                    all[..3].iter().all(|c| (c - top).abs() <= 1e-5) && all[3] == 1.0,
                    "{working:?} {path}: {all:?}, want {top} (Linear Dodge giving {dodged})"
                );
            }
        }
    }

    fn f32_to_f16_bits(v: f32) -> u16 {
        let bits = v.to_bits();
        let sign = ((bits >> 16) & 0x8000) as u16;
        let exp = ((bits >> 23) & 0xff) as i32;
        let frac = bits & 0x7f_ffff;
        if exp == 0xff {
            return sign | 0x7c00 | if frac == 0 { 0 } else { 1 };
        }
        let exp16 = exp - 127 + 15;
        if exp16 >= 31 {
            return sign | 0x7c00;
        }
        if exp16 <= 0 {
            if exp16 < -10 {
                return sign;
            }
            let mant = (frac | 0x80_0000) >> (14 - exp16);
            return sign | (mant as u16);
        }
        sign | ((exp16 as u16) << 10) | ((frac >> 13) as u16)
    }

    fn picture_f16(gpu: &Gpu, (w, h): (u32, u32), pixels: &[[f32; 4]]) -> wgpu::Texture {
        let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("picture_f16"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let row_bytes = (w as usize) * 8;
        let padded = row_bytes.div_ceil(256) * 256;
        let mut raw = vec![0u8; padded * h as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let p = pixels[y * w as usize + x];
                for (c, &v) in p.iter().enumerate() {
                    let off = y * padded + x * 8 + c * 2;
                    raw[off..off + 2].copy_from_slice(&f32_to_f16_bits(v).to_le_bytes());
                }
            }
        }
        gpu.queue.write_texture(
            t.as_image_copy(),
            &raw,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded as u32),
                rows_per_image: Some(h),
            },
            t.size(),
        );
        t
    }

    fn composite_pair_f32(gpu: &Gpu, base_px: [f32; 4], top_px: [f32; 4], mode: &str) -> [f32; 4] {
        let format = wgpu::TextureFormat::Rgba16Float;
        let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
        let base_tex = picture_f16(gpu, (2, 2), &[base_px; 4]);
        let top_tex = picture_f16(gpu, (2, 2), &[top_px; 4]);
        let base_pic = Picture::from_view(base_tex.create_view(&Default::default()));
        let top_pic = Picture::from_view(top_tex.create_view(&Default::default()));
        let top_place = LayerPlacement {
            blend_mode: blend_index(mode).expect("blend mode"),
            ..whole((2, 2))
        };
        let target = canvas(gpu, (2, 2), format);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        compositor.encode_picture(
            &gpu.device,
            &mut encoder,
            &target,
            &[(whole((2, 2)), &base_pic), (top_place, &top_pic)],
        );
        let out = stored(gpu, &target, encoder);
        [out[0], out[1], out[2], out[3]]
    }

    #[test]
    fn comp1_dissolve_blend_mode_dithers_binary_pixels_by_alpha() {
        let gpu = Gpu::new(true).expect("the GPU");
        let size = (16, 16);
        let count = (size.0 * size.1) as usize;
        let format = wgpu::TextureFormat::Rgba32Float;
        let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
        let black = picture(&gpu, size, &[0u8, 0, 0, 255].repeat(count));
        let white = picture(&gpu, size, &[255u8, 255, 255, 255].repeat(count));
        let black_view = Picture::from_view(black.create_view(&Default::default()));
        let white_view = Picture::from_view(white.create_view(&Default::default()));
        let dissolve = LayerPlacement {
            opacity: 0.5,
            blend_mode: blend_index("dissolve").unwrap(),
            ..whole(size)
        };
        let target = canvas(&gpu, size, format);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        compositor.encode(
            &gpu.device,
            &mut encoder,
            &target,
            [0, 0, 0],
            &[(whole(size), &black_view), (dissolve, &white_view)],
        );
        let out = codes(&gpu, &target, encoder);
        let mut whites = 0usize;
        let mut blacks = 0usize;
        for i in 0..count {
            let r = out[i * 4];
            assert!(
                r == 0 || r == 255,
                "dissolve pixel {i} must be binary 0 or 255, got {r}"
            );
            if r == 255 {
                whites += 1;
            } else {
                blacks += 1;
            }
        }
        assert!(
            whites > count / 4 && blacks > count / 4,
            "expected ~50% dither split, got {whites} white / {blacks} black"
        );
    }

    #[test]
    fn comp2_blend_modes_match_w3c_ae_and_avoid_nan() {
        let gpu = Gpu::new(true).expect("the GPU");

        // ColorDodge: base == 0 MUST return 0 even when layer == 1
        let cd = composite_pair_f32(
            &gpu,
            [0.0, 0.0, 0.0, 1.0],
            [1.0, 1.0, 1.0, 1.0],
            "color-dodge",
        );
        assert!(
            cd[0].abs() < 0.005,
            "ColorDodge(0, 1) must be 0 per W3C/AE, got {:?}",
            cd
        );

        // ColorBurn: base == 1 MUST return 1 even when layer == 0
        let cb = composite_pair_f32(
            &gpu,
            [1.0, 1.0, 1.0, 1.0],
            [0.0, 0.0, 0.0, 1.0],
            "color-burn",
        );
        assert!(
            (cb[0] - 1.0).abs() < 0.005,
            "ColorBurn(1, 0) must be 1 per W3C/AE, got {:?}",
            cb
        );

        // VividLight inherits ColorDodge(0, 1) == 0 and ColorBurn(1, 0) == 1
        let vl_dodge = composite_pair_f32(
            &gpu,
            [0.0, 0.0, 0.0, 1.0],
            [1.0, 1.0, 1.0, 1.0],
            "vivid-light",
        );
        assert!(
            vl_dodge[0].abs() < 0.005,
            "VividLight(0, 1) must be 0, got {:?}",
            vl_dodge
        );
        let vl_burn = composite_pair_f32(
            &gpu,
            [1.0, 1.0, 1.0, 1.0],
            [0.0, 0.0, 0.0, 1.0],
            "vivid-light",
        );
        assert!(
            (vl_burn[0] - 1.0).abs() < 0.005,
            "VividLight(1, 0) must be 1, got {:?}",
            vl_burn
        );

        // SoftLight W3C polynomial branch for base <= 0.25:
        // D(0.1) = ((16*0.1 - 12)*0.1 + 4)*0.1 = 0.296
        // B(0.1, 0.8) = 0.1 + (2*0.8 - 1)*(0.296 - 0.1) = 0.2176
        let sl = composite_pair_f32(
            &gpu,
            [0.1, 0.1, 0.1, 1.0],
            [0.8, 0.8, 0.8, 1.0],
            "soft-light",
        );
        assert!(
            (sl[0] - 0.2176).abs() < 0.003,
            "SoftLight(0.1, 0.8) must use W3C polynomial (~0.2176), got {}",
            sl[0]
        );

        // SoftLight on negative Rgba16Float base must never produce NaN
        let sl_neg = composite_pair_f32(
            &gpu,
            [-0.5, -0.2, 0.1, 1.0],
            [0.8, 0.8, 0.8, 1.0],
            "soft-light",
        );
        for (c, v) in sl_neg.iter().enumerate() {
            assert!(
                v.is_finite(),
                "SoftLight negative base channel {c} produced non-finite {v}"
            );
        }

        // W3C Color: SetLum(layer, Lum(base))
        // base = (0.2, 0.6, 0.4) -> Lum = 0.458; layer = (0.9, 0.2, 0.1) -> Lum = 0.399
        // d = +0.059 -> (0.959, 0.259, 0.159)
        let col = composite_pair_f32(&gpu, [0.2, 0.6, 0.4, 1.0], [0.9, 0.2, 0.1, 1.0], "color");
        assert!(
            (col[0] - 0.959).abs() < 0.01
                && (col[1] - 0.259).abs() < 0.01
                && (col[2] - 0.159).abs() < 0.01,
            "Color blend must match W3C SetLum(layer, Lum(base)), got {:?}",
            col
        );

        // W3C Hue: SetLum(SetSat(layer, Sat(base)), Lum(base))
        // base = (0.8, 0.4, 0.2) -> Sat = 0.6, Lum = 0.498
        // layer = (0.2, 0.3, 0.9) -> SetSat = (0.0, 0.0857, 0.6), Lum = 0.1166 -> +0.3814
        // -> (0.3814, 0.4671, 0.9814)
        let hue = composite_pair_f32(&gpu, [0.8, 0.4, 0.2, 1.0], [0.2, 0.3, 0.9, 1.0], "hue");
        assert!(
            (hue[0] - 0.3814).abs() < 0.015
                && (hue[1] - 0.4671).abs() < 0.015
                && (hue[2] - 0.9814).abs() < 0.015,
            "Hue blend must match W3C SetLum/SetSat, got {:?}",
            hue
        );

        // W3C Saturation: SetLum(SetSat(base, Sat(layer)), Lum(base))
        // base = (0.8, 0.4, 0.2) -> Lum = 0.498; layer = (0.2, 0.9, 0.7) -> Sat = 0.7
        // SetSat(base, 0.7) = (0.7, 0.2333, 0.0), Lum = 0.3477 -> +0.1503
        // -> (0.8503, 0.3836, 0.1503)
        let sat = composite_pair_f32(
            &gpu,
            [0.8, 0.4, 0.2, 1.0],
            [0.2, 0.9, 0.7, 1.0],
            "saturation",
        );
        assert!(
            (sat[0] - 0.8503).abs() < 0.015
                && (sat[1] - 0.3836).abs() < 0.015
                && (sat[2] - 0.1503).abs() < 0.015,
            "Saturation blend must match W3C SetLum/SetSat, got {:?}",
            sat
        );

        // Non-separable on out-of-range Rgba16Float must stay finite
        let lum_hdr = composite_pair_f32(
            &gpu,
            [1.5, -0.3, 0.4, 1.0],
            [0.5, 0.5, 0.5, 1.0],
            "luminosity",
        );
        for (c, v) in lum_hdr.iter().enumerate() {
            assert!(
                v.is_finite(),
                "Luminosity HDR channel {c} produced non-finite {v}"
            );
        }
    }

    #[test]
    fn the_four_track_matte_modes_match_the_cpu_oracle_within_one_lsb() {
        use editor_types::layer::TrackMatteMode;
        let gpu = Gpu::new(true).expect("the GPU");
        let size = (16u32, 16u32);
        let n = (size.0 * size.1) as usize;
        // The layer: every colour and alpha step; the matte: a luma ramp across, an alpha ramp down, tinted.
        let layer: Vec<u8> = (0..n)
            .flat_map(|i| {
                let i = i as u32;
                [
                    (i * 37 % 256) as u8,
                    (i * 11 % 256) as u8,
                    (255 - i % 256) as u8,
                    (i * 53 % 256) as u8,
                ]
            })
            .collect();
        let matte: Vec<u8> = (0..n)
            .flat_map(|i| {
                let (x, y) = (i as u32 % size.0, i as u32 / size.0);
                let v = (x * 17) as u8;
                [v, v.saturating_add(9), v / 2, (y * 17) as u8]
            })
            .collect();
        let layer_pic =
            Picture::from_view(picture(&gpu, size, &layer).create_view(&Default::default()));
        let matte_pic =
            Picture::from_view(picture(&gpu, size, &matte).create_view(&Default::default()));
        let format = wgpu::TextureFormat::Rgba16Float;
        let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
        for mode in TrackMatteMode::ALL {
            let target = canvas(&gpu, size, format);
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            compositor.encode_track_matte(
                &gpu.device,
                &mut encoder,
                &target,
                (&layer_pic, &matte_pic),
                mode,
            );
            let got = stored(&gpu, &target, encoder);
            let mut worst = 0.0f64;
            for i in 0..n {
                let c = |k: usize| f64::from(layer[i * 4 + k]) / 255.0;
                let m = |k: usize| f32::from(matte[i * 4 + k]) / 255.0;
                let a = c(3) * f64::from(mode.factor([m(0), m(1), m(2)], m(3)));
                let want = if a <= 0.0 {
                    [0.0; 4]
                } else {
                    [c(0), c(1), c(2), a]
                };
                for k in 0..4 {
                    worst = worst.max((f64::from(got[i * 4 + k]) - want[k]).abs());
                }
            }
            println!("{mode:?}: worst {worst:.2e}");
            assert!(worst <= 1.0 / 255.0, "{mode:?}: {worst} from the oracle");
        }
    }

    #[test]
    fn build_mip_chain_generates_mips_and_still_cache_reuses_converted_picture() {
        let gpu = Gpu::new(true).expect("the GPU");
        let size = (32u32, 32u32);
        // Alternating black and white 1px checkerboard: top mip must average to 0.5 grey.
        let mut rgba = Vec::with_capacity((size.0 * size.1 * 4) as usize);
        for y in 0..size.1 {
            for x in 0..size.0 {
                let v = if (x + y) % 2 == 0 { 255u8 } else { 0u8 };
                rgba.extend_from_slice(&[v, v, v, 255]);
            }
        }
        let source = Picture::upload(&gpu.device, &gpu.queue, &rgba, size);
        let format = wgpu::TextureFormat::Rgba16Float;
        let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);

        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let mipped = compositor.build_mip_chain(&gpu.device, &mut encoder, &source, size);
        gpu.queue.submit([encoder.finish()]);
        assert_eq!(mipped.mip_level_count(), 6);
        assert!(mipped.mip_level_count() > 1);

        // Cache miss before store, hit with identical Picture id after store, miss on different kit_hash.
        assert!(
            compositor
                .cached_converted_still("still-1", 42, &source, size)
                .is_none()
        );
        compositor.store_converted_still("still-1", 42, &source, size, mipped.clone());
        assert_eq!(compositor.converted_still_cache_len(), 1);
        let reused = compositor
            .cached_converted_still("still-1", 42, &source, size)
            .expect("converted still cache hit");
        assert_eq!(reused.id(), mipped.id());
        assert_eq!(reused.mip_level_count(), 6);
        assert!(
            compositor
                .cached_converted_still("still-1", 99, &source, size)
                .is_none()
        );

        // Compositing scaled down to 4x4 using mip level 3 samples the downsampled grey (not aliased 0 or 1).
        let target = canvas(&gpu, (4, 4), format);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let placement = LayerPlacement {
            to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            media: [0.0, 0.0, 4.0, 4.0],
            viewport: [0.0, 0.0, 4.0, 4.0],
            opacity: 1.0,
            blend_mode: 0,
            rounded: None,
            mip_level: 3,
            feather: [0.0; 4],
            masks: Default::default(),
        };
        compositor.encode_picture_layers(
            &gpu.device,
            &mut encoder,
            &target,
            &[(placement, &reused, None)],
        );
        let got = stored(&gpu, &target, encoder);
        for px in got.as_chunks::<4>().0 {
            for &ch in &px[..3] {
                assert!(
                    (ch - 0.5).abs() < 0.05,
                    "downsampled mip should average checkerboard to ~0.5, got {px:?}"
                );
            }
        }
    }
}
