//! Layers drawn onto the canvas (Master Plan v8, section 2.4: `compositing`), as 0.1.11 composites a frame: each layer's
//! picture stretched over its media rectangle, shown inside its viewport rectangle (both in the layer's own space,
//! which the layer's matrix places on the canvas), at the layer's opacity, composited in order onto an accumulator that
//! starts transparent, by its blend mode; the accumulator then laid over the project's background. A blend mode's first
//! layer meets the transparent accumulator, not the background, as in 0.1.11's GPU compositor
//! (`studio/src/infrastructure/gpu-compositor/compositor-pipeline.ts`).
//!
//! Values are display-referred (D17 in AGENTS.md): an 8-bit code `c` of a picture or of the background is the value
//! `c / 255`. The picture is sampled bilinearly over texel centres with its edge texel repeated, premultiplied, at the
//! pixel's centre clamped into the drawn rectangle (the media and the viewport intersected). A layer's edges follow one
//! rule of v2's own (D20 in AGENTS.md; `docs/v2/SLICES.md`, "The simplification pass", S1), the same for every layer at
//! every scale, in preview and export: the share of the pixel inside the drawn rectangle, taken as a unit square in the
//! layer's space, each axis apart; rounded corners bound it by the share inside the arc; soft crop edges ramp from the
//! viewport's edge to a feather's width in. A layer with a blend mode goes through FreeCut's own blend functions and
//! straight-alpha source-over ([`blend`]).
//!
//! Every step is computed in the shader, in f32, into two `rgba32float` accumulators used in turn (each layer reads one
//! and writes the other), so no fixed-function blending or half-float store rounds between layers and every GPU gives
//! the same result.

pub mod blend;
pub mod pin;

use crate::pool::{PooledTexture, TexturePool};
pub use editor_types::blend::{BLEND_MODES, blend_index};
pub use editor_types::compose::LayerPlacement;
use editor_types::compose::{MAX_MASKS, MaskCoverage, MaskShape};

use std::sync::Arc;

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
// `more` inverted / opacity / feather, `rect` canvas bounds (left, top, right, bottom). Non-rectangular
// and feathered masks are pre-rasterized via Vello into `mask_tex`.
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
// Vello-rasterized non-rectangular / feathered masks product (`TextPainter::rasterize_masks`), or 1x1 ones.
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
        if (m.more.z > 0.0) {
            continue;
        }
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
    var s = sample_layer(position.xy, mutation);
    s.alpha *= mask_factor(position.xy, mutation);
    let mode = select(u32(layer.params.w), 0u, mutation == 5u);
    if (mode == 0u) {
        return vec4f(s.color * s.alpha, s.alpha) + b * (1.0 - s.alpha);
    }
    // FreeCut's straight-alpha source-over: its compositor takes each layer's raster (straight, its opacity already in
    // its alpha) at opacity 1, so dissolve dithers at 1 and the seed is the pixel's texture coordinate
    let base_straight = vec4f(select(vec3f(0.0), b.rgb / b.a, b.a > 0.0), b.a);
    let layer_straight = vec4f(s.color, s.alpha);
    let uv = position.xy / layer.canvas.xy;
    let o = compositeBlendSourceOver(base_straight, layer_straight, s.alpha, 1.0, mode, uv * 8192.0, 1.0);
    return vec4f(o.rgb * o.a, o.a);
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

/// Draws layers onto a canvas texture.
pub struct Compositor {
    layer_pipeline: wgpu::RenderPipeline,
    final_pipeline: wgpu::RenderPipeline,
    layer_layout: wgpu::BindGroupLayout,
    final_layout: wgpu::BindGroupLayout,
    pool: TexturePool,
    /// A check's mutation (0: none), for the gate's mutations only.
    mutation: u32,
}

fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            // read with textureLoad: the accumulators (rgba32float) need no filtering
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
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(format.into())],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// The members of the layer shader's `Layer` uniform, in order, each four words: [`layer_words`] packs them and a test
/// holds the shader's struct to the same offsets.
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

/// The words of one mask in the `Layer` uniform's `masks` array (three vec4s).
const MASK_WORDS: usize = 12;

/// `placement` as the layer shader's `Layer` uniform (`LAYER_MEMBERS`, four words each).
fn layer_words(
    p: &LayerPlacement,
    mutation: u32,
    size: (u32, u32),
    has_raster_mask: bool,
) -> Vec<f32> {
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
            p.masks.count as f32,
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
    for m in &p.masks.masks {
        let mut one = mask_words(m);
        if mutation == 15 {
            // the check mutation 15: feathers drawn hard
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

/// One mask's words, as the shaders' `Mask` struct reads them (three vec4s).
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

/// A picture's mip chain as 0.1.11's image cache makes one (probed, `v2/gates/c1-layer/README.md`, "Downscales"): each
/// level the whole picture scaled in one bilinear step to half, a quarter ... of its size, rounded up (161x91 at half
/// is 81x46: rounded down, the odd picture's scene missed by 107 levels): a texel of
/// level k the bilinear sample of level 0 at its centre, premultiplied, stored straight in 8 bits. At half size that is
/// the mean of 2x2 texels, at a quarter the mean of the central 2x2 of each 4x4 block (within one level of 0.1.11 at
/// 0.15 to 0.45). Level 0 is `rgba` itself.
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
                // the texel's centre in level 0's texel space, then bilinear over level 0's texel centres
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

/// A picture as the compositor reads it: each level of its [`mip_chain`] a texture of its own size (0.1.11's levels
/// round up, a GPU's mip levels round down, so they cannot share one texture).
#[derive(Clone)]
pub struct Picture {
    levels: Vec<wgpu::TextureView>,
    _backing: Option<Arc<PooledTexture>>,
}

impl Picture {
    /// `rgba` (straight, 8 bits) with its whole mip chain, each level an `rgba8unorm` texture.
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
            levels,
            _backing: None,
        }
    }

    /// A picture of one level, from a texture the caller made (no mip chain: every layer reads it whole).
    pub fn from_view(view: wgpu::TextureView) -> Self {
        Self {
            levels: vec![view],
            _backing: None,
        }
    }

    /// A picture backed by a [`PooledTexture`], returning the texture to the pool when all references drop.
    pub fn from_pooled(pooled: PooledTexture) -> Self {
        let view = pooled.view().clone();
        Self {
            levels: vec![view],
            _backing: Some(Arc::new(pooled)),
        }
    }

    /// The level `level`, or the smallest the picture has: a picture made by [`Picture::from_view`] has only its full
    /// size, so every downscale of it reads the full picture (the engine uploads pictures with [`Picture::upload`]).
    pub fn level(&self, level: u32) -> &wgpu::TextureView {
        &self.levels[(level as usize).min(self.levels.len() - 1)]
    }

    /// Underlying pooled texture when created via [`Picture::from_pooled`].
    pub fn texture(&self) -> Option<&wgpu::Texture> {
        self._backing.as_deref().map(PooledTexture::texture)
    }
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
    buffer
        .slice(..)
        .get_mapped_range_mut()
        .expect("a buffer mapped at creation")
        .copy_from_slice(&bytes);
    buffer.unmap();
    buffer
}

impl Compositor {
    /// A compositor for canvases of `format` (the working space's `rgba16float`, or `rgba32float` for checks that read
    /// the frame at the precision it was computed in).
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        Self::with_pool(device, format, TexturePool::default())
    }

    /// A compositor sharing `pool` for its intermediate accumulators and mask textures.
    pub fn with_pool(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        pool: TexturePool,
    ) -> Self {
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
        let layer_pipeline = pipeline(
            device,
            "composite layer",
            format!(
                "{FULL_TRIANGLE_WGSL}{}{MASK_COMMON_WGSL}{LAYER_WGSL}",
                blend::BLEND_MODES_WGSL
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
        Self {
            layer_pipeline,
            final_pipeline,
            layer_layout,
            final_layout,
            pool,
            mutation: 0,
        }
    }

    /// Returns the shared texture pool used by this compositor.
    pub fn pool(&self) -> &TexturePool {
        &self.pool
    }

    /// The compositor with one of the gate's mutations (for gate checks).
    pub fn with_mutation(mut self, mutation: u32) -> Self {
        self.mutation = mutation;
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
        if let Some((pipeline, group)) = draw {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
    }

    /// Records a frame into `canvas`: layers with optional pre-rasterized Vello mask pictures
    /// (`TextPainter::rasterize_masks`), over `background`.
    pub fn encode_layers(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        canvas: &wgpu::Texture,
        background: [u8; 3],
        layers: &[(LayerPlacement, &Picture, Option<&Picture>)],
    ) {
        let code = |c: u8| f32::from(c) / 255.0;
        let background = [
            code(background[0]),
            code(background[1]),
            code(background[2]),
            1.0,
        ];
        self.composite(device, encoder, canvas, background, layers);
    }

    /// Records a frame into `canvas`: the layers composited in order (the first at the bottom), each with its picture,
    /// over the project's `background` (8-bit codes).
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
            .map(|(p, pic)| (p.clone(), *pic, None))
            .collect();
        self.encode_layers(device, encoder, canvas, background, &wrapped);
    }

    /// Records a sub-composition or layer canvas into `target` (straight half-float), supporting
    /// optional pre-rasterized Vello mask pictures.
    pub fn encode_picture_layers(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        layers: &[(LayerPlacement, &Picture, Option<&Picture>)],
    ) {
        self.composite(device, encoder, target, [0.0, 0.0, 0.0, -1.0], layers);
    }

    /// Records a sub-composition or layer canvas into `target` (the compositor's half-float format,
    /// stored straight).
    pub fn encode_picture(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        layers: &[(LayerPlacement, &Picture)],
    ) {
        let wrapped: Vec<_> = layers
            .iter()
            .map(|(p, pic)| (p.clone(), *pic, None))
            .collect();
        self.encode_picture_layers(device, encoder, target, &wrapped);
    }

    /// The layers composited into the accumulators, then the final pass: over `background` (alpha 1), or kept as a
    /// picture (alpha below 0).
    fn composite(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        canvas: &wgpu::Texture,
        background: [f32; 4],
        layers: &[(LayerPlacement, &Picture, Option<&Picture>)],
    ) {
        let size = (canvas.width(), canvas.height());
        let accumulators = self.accumulators(device, size);
        // the accumulator starts transparent
        Self::pass(encoder, accumulators[0].view(), None);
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
        for (placement, picture, mask_pic) in layers {
            let buffer = uniform(
                device,
                &layer_words(placement, self.mutation, size, mask_pic.is_some()),
            );
            let mask_view = mask_pic.map_or_else(
                || ones.as_ref().expect("ones initialized").view(),
                |m| m.level(0),
            );
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("composite layer"),
                layout: &self.layer_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        // the layer's mip level (level 0 under the check mutation 10)
                        resource: wgpu::BindingResource::TextureView(picture.level(
                            if self.mutation == 10 {
                                0
                            } else {
                                placement.mip_level
                            },
                        )),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(accumulators[current].view()),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(mask_view),
                    },
                ],
            });
            Self::pass(
                encoder,
                accumulators[1 - current].view(),
                Some((&self.layer_pipeline, &group)),
            );
            current = 1 - current;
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
        sign * match exp {
            0 => frac * 2f32.powi(-24),
            31 => f32::INFINITY,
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

    /// The canvas read back and encoded to 8-bit codes, `round(v × 255)`, from a half- or single-float canvas.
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

    /// A texture's values as they are stored: halves widened to f32, or 8-bit codes over 255.
    fn stored(gpu: &Gpu, canvas: &wgpu::Texture, mut encoder: wgpu::CommandEncoder) -> Vec<f32> {
        let (w, h) = (canvas.width(), canvas.height());
        let texel = match canvas.format() {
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
                out.push(if texel == 8 {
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
        // White opaque source modulated by opacity that falls between 8-bit steps (0.5 / 255 -> 1/512)
        let rgba = [255u8, 255, 255, 255].repeat(4);
        let pic = picture(&gpu, size, &rgba);
        let view = Picture::from_view(pic.create_view(&Default::default()));
        let compositor = Compositor::new(&gpu.device, wgpu::TextureFormat::Rgba16Float);
        let mut placement = whole(size);
        let exact_alpha = 128.5 / 255.0; // midway between 128/255 and 129/255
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
    fn every_code_comes_back_through_the_canvas() {
        // all 256 codes in each channel, placed pixel for pixel: code → c / 255 → code, in both canvas formats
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
            let compositor = Compositor::new(&gpu.device, format);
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
        // the shader's own offsets, from its source as wgpu compiles it: each member of `Layer` four words after the
        // last, in the order `layer_words` packs them (a member moved or added on one side only fails here)
        let source = format!(
            "{FULL_TRIANGLE_WGSL}{}{MASK_COMMON_WGSL}{LAYER_WGSL}",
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
        // each mask three vec4s, as `layer_words` packs them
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
        // a few words where their member says
        assert_eq!(&words[20..22], &[4.0, 2.0], "canvas");
    }

    #[test]
    fn a_mip_level_is_the_mean_of_four_premultiplied() {
        // 2x2: white opaque, black opaque, red at half alpha, transparent: level 1 is their mean, premultiplied
        let rgba = [255, 255, 255, 255, 0, 0, 0, 255, 255, 0, 0, 128, 0, 0, 0, 0];
        let chain = mip_chain(&rgba, 2, 2);
        assert_eq!(chain.len(), 2);
        let (one, w, h) = &chain[1];
        assert_eq!((*w, *h), (1, 1));
        // alpha (1 + 1 + 0.502 + 0) / 4 = 0.6255; red premultiplied (1 + 0 + 0.502) / 4 over it = 0.6003
        assert_eq!(one, &vec![153, 102, 102, 160]);
        // a row of 8: level 2 (2 texels) samples level 0 at 1.5 and 5.5, the central pair of each block of four
        let row: Vec<u8> = [0u8, 40, 80, 120, 160, 200, 240, 255]
            .iter()
            .flat_map(|&v| [v, v, v, 255])
            .collect();
        let chain = mip_chain(&row, 8, 1);
        assert_eq!(chain[2].0, vec![60, 60, 60, 255, 220, 220, 220, 255]);
        // an odd size rounds up and scales by its own ratio: 3 to 2 samples at 0.75 and 2.25 texels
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
        let compositor = Compositor::new(&gpu.device, format);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let view = Picture::from_view(pic.create_view(&Default::default()));
        // a flip about the centre (x' = 8 - x), the picture shown only in x 2..6, y 1..3 (the same on the canvas)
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
        let compositor = Compositor::new(&gpu.device, format);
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
        // over a layer: 200 × 100 / 255 = 78.4, rounded as 0.1.11's 8-bit accumulator stores it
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
        // straight over the background: the accumulator is transparent there, so the layer shows as it is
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
}
