pub mod blend;
pub mod masks;
mod matte;
mod patch_composite;
pub mod pin;

use crate::pool::{PooledTexture, TexturePool, mip_level_count_for};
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
    patch: [std::sync::OnceLock<wgpu::RenderPipeline>; 2],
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

/// Returns `true` if any pixel in tightly-packed `RGBA8` `rgba` has alpha `< 255`.
/// Short-circuits on the first translucent pixel so scanning is cheap and cached on [`Picture`].
pub fn rgba8_has_alpha(rgba: &[u8]) -> bool {
    rgba.as_chunks::<4>().0.iter().any(|px| px[3] < 255)
}

#[derive(Clone)]
pub struct Picture {
    id: u64,
    levels: Vec<wgpu::TextureView>,
    /// Full mip-chain texture view (`base_mip_level: 0, mip_level_count: None`) when the backing
    /// texture owns hardware mip levels, used by 3D trilinear/anisotropic sampling.
    sampled_view: Option<wgpu::TextureView>,
    backing: Option<PictureBacking>,
    /// The video stream's tagged transfer characteristic when known (used to skip redundant
    /// declared HDR tone-mapping passes on already-tagged PQ/HLG streams).
    stream_transfer: Option<editor_types::Transfer>,
    /// Cached transparency flag (`Some(true)` if any pixel has alpha `< 1.0`, `Some(false)` if
    /// known fully opaque, `None` when not inspected on upload).
    has_alpha: Option<bool>,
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

/// Premultiplied area-weighted RGBA8 downsample from `(sw, sh)` to `(dw, dh)` where
/// `dw = (sw >> 1).max(1)` and `dh = (sh >> 1).max(1)` (matching hardware mip level dimensions).
fn downsample_rgba8_level(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    let mut dst = vec![0u8; (dw as usize) * (dh as usize) * 4];
    if sw == dw * 2 && sh == dh * 2 {
        let sw_us = sw as usize;
        let dw_us = dw as usize;
        for dy in 0..dh as usize {
            let row0 = (dy * 2) * sw_us * 4;
            let row1 = (dy * 2 + 1) * sw_us * 4;
            let out_row = dy * dw_us * 4;
            for dx in 0..dw_us {
                let x0 = dx * 8;
                let a00 = u32::from(src[row0 + x0 + 3]);
                let a10 = u32::from(src[row0 + x0 + 7]);
                let a01 = u32::from(src[row1 + x0 + 3]);
                let a11 = u32::from(src[row1 + x0 + 7]);
                let a_sum = a00 + a10 + a01 + a11;
                let out = out_row + dx * 4;
                if a_sum == 0 {
                    continue;
                }
                if a_sum == 1020 {
                    dst[out] = ((u32::from(src[row0 + x0])
                        + u32::from(src[row0 + x0 + 4])
                        + u32::from(src[row1 + x0])
                        + u32::from(src[row1 + x0 + 4])
                        + 2)
                        >> 2) as u8;
                    dst[out + 1] = ((u32::from(src[row0 + x0 + 1])
                        + u32::from(src[row0 + x0 + 5])
                        + u32::from(src[row1 + x0 + 1])
                        + u32::from(src[row1 + x0 + 5])
                        + 2)
                        >> 2) as u8;
                    dst[out + 2] = ((u32::from(src[row0 + x0 + 2])
                        + u32::from(src[row0 + x0 + 6])
                        + u32::from(src[row1 + x0 + 2])
                        + u32::from(src[row1 + x0 + 6])
                        + 2)
                        >> 2) as u8;
                    dst[out + 3] = 255;
                } else {
                    let half = a_sum / 2;
                    dst[out] = ((u32::from(src[row0 + x0]) * a00
                        + u32::from(src[row0 + x0 + 4]) * a10
                        + u32::from(src[row1 + x0]) * a01
                        + u32::from(src[row1 + x0 + 4]) * a11
                        + half)
                        / a_sum) as u8;
                    dst[out + 1] = ((u32::from(src[row0 + x0 + 1]) * a00
                        + u32::from(src[row0 + x0 + 5]) * a10
                        + u32::from(src[row1 + x0 + 1]) * a01
                        + u32::from(src[row1 + x0 + 5]) * a11
                        + half)
                        / a_sum) as u8;
                    dst[out + 2] = ((u32::from(src[row0 + x0 + 2]) * a00
                        + u32::from(src[row0 + x0 + 6]) * a10
                        + u32::from(src[row1 + x0 + 2]) * a01
                        + u32::from(src[row1 + x0 + 6]) * a11
                        + half)
                        / a_sum) as u8;
                    dst[out + 3] = ((a_sum + 2) >> 2) as u8;
                }
            }
        }
        return dst;
    }

    // General area-weighted premultiplied box downsample (handles odd / 1D dimensions cleanly).
    let sx_scale = f64::from(sw) / f64::from(dw);
    let sy_scale = f64::from(sh) / f64::from(dh);
    let sw_us = sw as usize;
    let dw_us = dw as usize;
    for dy in 0..dh {
        let fy0 = f64::from(dy) * sy_scale;
        let fy1 = f64::from(dy + 1) * sy_scale;
        let iy0 = (fy0.floor() as u32).min(sh - 1);
        let iy1 = ((fy1.ceil() as u32).max(iy0 + 1)).min(sh);
        for dx in 0..dw {
            let fx0 = f64::from(dx) * sx_scale;
            let fx1 = f64::from(dx + 1) * sx_scale;
            let ix0 = (fx0.floor() as u32).min(sw - 1);
            let ix1 = ((fx1.ceil() as u32).max(ix0 + 1)).min(sw);
            let mut r = 0.0f64;
            let mut g = 0.0f64;
            let mut b = 0.0f64;
            let mut a = 0.0f64;
            let mut w_sum = 0.0f64;
            for sy in iy0..iy1 {
                let wy = (f64::from(sy + 1).min(fy1) - f64::from(sy).max(fy0)).max(0.0);
                if wy <= 0.0 {
                    continue;
                }
                let row = (sy as usize) * sw_us * 4;
                for sx in ix0..ix1 {
                    let wx = (f64::from(sx + 1).min(fx1) - f64::from(sx).max(fx0)).max(0.0);
                    let w = wx * wy;
                    if w <= 0.0 {
                        continue;
                    }
                    let off = row + (sx as usize) * 4;
                    let pa = f64::from(src[off + 3]) * (1.0 / 255.0);
                    let wa = w * pa;
                    r += f64::from(src[off]) * wa;
                    g += f64::from(src[off + 1]) * wa;
                    b += f64::from(src[off + 2]) * wa;
                    a += wa;
                    w_sum += w;
                }
            }
            let out = ((dy as usize) * dw_us + (dx as usize)) * 4;
            if a > 0.0 && w_sum > 0.0 {
                dst[out] = (r / a).round().clamp(0.0, 255.0) as u8;
                dst[out + 1] = (g / a).round().clamp(0.0, 255.0) as u8;
                dst[out + 2] = (b / a).round().clamp(0.0, 255.0) as u8;
                dst[out + 3] = ((a / w_sum) * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    dst
}

impl Picture {
    pub fn upload(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rgba: &[u8],
        (width, height): (u32, u32),
    ) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        let has_alpha = rgba8_has_alpha(rgba);
        let mip_count = mip_level_count_for(w, h);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("picture"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: mip_count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let write_level = |level: u32, data: &[u8], lw: u32, lh: u32| {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: level,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(lw * 4),
                    rows_per_image: Some(lh),
                },
                wgpu::Extent3d {
                    width: lw,
                    height: lh,
                    depth_or_array_layers: 1,
                },
            );
        };
        write_level(0, rgba, w, h);
        let mut prev_buf: Vec<u8> = Vec::new();
        let (mut cw, mut ch) = (w, h);
        for level in 1..mip_count {
            let (nw, nh) = ((cw >> 1).max(1), (ch >> 1).max(1));
            let src_slice = if level == 1 { rgba } else { &prev_buf };
            let next_buf = downsample_rgba8_level(src_slice, cw, ch, nw, nh);
            write_level(level, &next_buf, nw, nh);
            prev_buf = next_buf;
            cw = nw;
            ch = nh;
        }
        let levels = (0..mip_count)
            .map(|level| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    label: Some("picture level"),
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        Self::from_mipmapped(texture, levels).with_has_alpha(has_alpha)
    }

    pub fn from_view(view: wgpu::TextureView) -> Self {
        Self {
            id: next_picture_id(),
            levels: vec![view],
            sampled_view: None,
            backing: None,
            stream_transfer: None,
            has_alpha: None,
        }
    }

    pub fn from_pooled(pooled: PooledTexture) -> Self {
        let view = pooled.view().clone();
        Self {
            id: next_picture_id(),
            levels: vec![view],
            sampled_view: None,
            backing: Some(PictureBacking::Pooled(Arc::new(pooled))),
            stream_transfer: None,
            has_alpha: None,
        }
    }

    /// Wraps a pooled multi-mip texture along with its per-level views and full-chain sampled view.
    pub fn from_pooled_mipmapped(
        pooled: PooledTexture,
        levels: Vec<wgpu::TextureView>,
        sampled_view: wgpu::TextureView,
    ) -> Self {
        Self {
            id: next_picture_id(),
            levels,
            sampled_view: Some(sampled_view),
            backing: Some(PictureBacking::Pooled(Arc::new(pooled))),
            stream_transfer: None,
            has_alpha: None,
        }
    }

    pub(crate) fn from_mipmapped(texture: wgpu::Texture, levels: Vec<wgpu::TextureView>) -> Self {
        let sampled_view = (texture.mip_level_count() > 1).then(|| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("picture mip chain sampled"),
                base_mip_level: 0,
                mip_level_count: None,
                ..Default::default()
            })
        });
        Self {
            id: next_picture_id(),
            levels,
            sampled_view,
            backing: Some(PictureBacking::Owned(Arc::new(texture))),
            stream_transfer: None,
            has_alpha: None,
        }
    }

    /// View suitable for hardware mipmapped `textureSample` calls (all mip levels when available,
    /// falling back to level 0 for single-level textures).
    pub fn sampled_view(&self) -> &wgpu::TextureView {
        self.sampled_view.as_ref().unwrap_or_else(|| self.level(0))
    }

    /// Returns `true` when this picture is backed by a single hardware texture with `> 1` mip
    /// levels accessible through [`Picture::sampled_view`].
    pub fn has_hardware_mips(&self) -> bool {
        self.sampled_view.is_some() && self.levels.len() > 1
    }

    /// Returns `true` when this picture owns a pooled texture returned to a [`TexturePool`] on drop.
    pub fn is_pooled(&self) -> bool {
        matches!(self.backing, Some(PictureBacking::Pooled(_)))
    }

    /// Dimensions `(width, height)` of mip level 0 in texels.
    pub fn dimensions(&self) -> (u32, u32) {
        let tex = self.level(0).texture();
        (tex.width(), tex.height())
    }

    /// GPU texture format of mip level 0.
    pub fn format(&self) -> wgpu::TextureFormat {
        self.level(0).texture().format()
    }

    pub fn with_stream_transfer(mut self, transfer: editor_types::Transfer) -> Self {
        self.stream_transfer = Some(transfer);
        self
    }

    pub fn stream_transfer(&self) -> Option<editor_types::Transfer> {
        self.stream_transfer
    }

    pub fn with_has_alpha(mut self, has_alpha: bool) -> Self {
        self.has_alpha = Some(has_alpha);
        self
    }

    pub fn with_has_alpha_opt(mut self, has_alpha: Option<bool>) -> Self {
        self.has_alpha = has_alpha;
        self
    }

    /// Cached transparency status of this picture (`Some(true)` if any pixel has alpha `< 1.0`,
    /// `Some(false)` if known opaque, `None` if unknown).
    pub fn has_alpha(&self) -> Option<bool> {
        self.has_alpha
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
            patch: Default::default(),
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
        Picture::from_mipmapped(texture, views).with_has_alpha_opt(source.has_alpha())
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

    /// Full-canvas scratch used by one composite, excluding the caller's target.
    pub fn accumulator_bytes(size: (u32, u32)) -> u64 {
        crate::pool::texture_bytes(size.0, size.1, ACCUMULATOR).saturating_mul(2)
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
mod tests;
