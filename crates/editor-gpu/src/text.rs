use crate::compositing::Picture;
use crate::compositing::masks::MaskRaster;
use crate::pool::TexturePool;
use editor_types::compose::MaskSet;
use editor_types::text::{
    ColorBrush, ColorOp, PathVerb, Shadow, StrokeCap, StrokeJoin, TextDraw, TextPaint, TextShape,
};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use vello_gpu::kurbo::{
    self, Affine, BezPath, Cap, Join, Rect, RoundedRect, Shape as _, Stroke, StrokeOpts,
};
use vello_gpu::peniko::{Color, ColorStop, Fill, Gradient};

mod blur;
mod color;
mod image;
#[cfg(test)]
mod shape_tests;

const MAX_DEPTHS: usize = 8;
/// What the blurred groups' pages keep between frames: one 4K page and its blur.
const BLUR_POOL_BYTES: u64 = 128 * 1024 * 1024;
const MAX_CACHE_ENTRIES: usize = 32;
const MAX_CACHE_BYTES: usize = 64 * 1024 * 1024;

fn quantize_64(v: u16) -> u16 {
    let aligned = (u32::from(v.max(1)).div_ceil(64) * 64).min(u32::from(u16::MAX));
    aligned as u16
}

fn bytes_per_pixel(format: wgpu::TextureFormat) -> usize {
    match format {
        wgpu::TextureFormat::Rgba32Float => 16,
        wgpu::TextureFormat::Rgba16Float => 8,
        _ => 4,
    }
}

fn hash_f32(v: f32, state: &mut DefaultHasher) {
    let norm = if v == 0.0 { 0.0f32 } else { v };
    norm.to_bits().hash(state);
}

fn hash_paint(paint: &TextPaint, width: u32, height: u32, format: wgpu::TextureFormat) -> u64 {
    let mut h = DefaultHasher::new();
    width.hash(&mut h);
    height.hash(&mut h);
    format.hash(&mut h);
    hash_draws(&paint.draws, &mut h);
    h.finish()
}

fn hash_floats(values: &[f32], h: &mut DefaultHasher) {
    for v in values {
        hash_f32(*v, h);
    }
}

fn hash_draws(draws: &[TextDraw], h: &mut DefaultHasher) {
    draws.len().hash(h);
    for draw in draws {
        hash_floats(&draw.color, h);
        match &draw.shadow {
            None => 0u8.hash(h),
            Some(s) => {
                1u8.hash(h);
                hash_f32(s.blur, h);
                hash_floats(&s.offset, h);
            }
        }
        hash_shape(&draw.shape, h);
    }
}

fn hash_shape(shape: &TextShape, h: &mut DefaultHasher) {
    match shape {
        TextShape::Fill(p) => {
            0u8.hash(h);
            hash_verbs(p, h);
        }
        TextShape::FillEvenOdd(p) => {
            1u8.hash(h);
            hash_verbs(p, h);
        }
        TextShape::LinearGradientFill {
            path,
            start,
            end,
            start_color,
            end_color,
        } => {
            2u8.hash(h);
            hash_verbs(path, h);
            for v in start.iter().chain(end).chain(start_color).chain(end_color) {
                hash_f32(*v, h);
            }
        }
        TextShape::Stroke { path, width } => {
            3u8.hash(h);
            hash_verbs(path, h);
            hash_f32(*width, h);
        }
        TextShape::VectorStroke {
            path,
            width,
            cap,
            join,
            miter_limit,
            dash,
        } => {
            4u8.hash(h);
            hash_verbs(path, h);
            hash_f32(*width, h);
            (*cap as u8).hash(h);
            (*join as u8).hash(h);
            hash_f32(*miter_limit, h);
            if let Some(([on, off], offst)) = dash {
                1u8.hash(h);
                hash_f32(*on, h);
                hash_f32(*off, h);
                hash_f32(*offst, h);
            } else {
                0u8.hash(h);
            }
        }
        TextShape::Rect { rect, radius } => {
            5u8.hash(h);
            hash_floats(rect, h);
            hash_f32(*radius, h);
        }
        TextShape::Bold { path, width } => {
            6u8.hash(h);
            hash_verbs(path, h);
            hash_f32(*width, h);
        }
        TextShape::Color(ops) => {
            7u8.hash(h);
            ops.len().hash(h);
            for op in ops {
                match op {
                    ColorOp::PushClip(verbs) => {
                        0u8.hash(h);
                        hash_verbs(verbs, h);
                    }
                    ColorOp::PopClip => 1u8.hash(h),
                    ColorOp::PushLayer(mode) => {
                        2u8.hash(h);
                        (*mode as u8).hash(h);
                    }
                    ColorOp::PopLayer => 3u8.hash(h),
                    ColorOp::Fill(brush) => {
                        4u8.hash(h);
                        hash_brush(brush, h);
                    }
                }
            }
        }
        TextShape::Image { image, transform } => {
            // the id names the pixels
            8u8.hash(h);
            image.id.hash(h);
            image.width.hash(h);
            image.height.hash(h);
            hash_floats(transform, h);
        }
        TextShape::Blur { radius, draws } => {
            9u8.hash(h);
            hash_f32(*radius, h);
            hash_draws(draws, h);
        }
    }
}

fn hash_brush(brush: &ColorBrush, h: &mut DefaultHasher) {
    let (stops, extend, transform) = match brush {
        ColorBrush::Solid(c) => {
            0u8.hash(h);
            hash_floats(c, h);
            return;
        }
        ColorBrush::Linear {
            p0,
            p1,
            stops,
            extend,
            transform,
        } => {
            1u8.hash(h);
            hash_floats(p0, h);
            hash_floats(p1, h);
            (stops, extend, transform)
        }
        ColorBrush::Radial {
            c0,
            r0,
            c1,
            r1,
            stops,
            extend,
            transform,
        } => {
            2u8.hash(h);
            hash_floats(c0, h);
            hash_f32(*r0, h);
            hash_floats(c1, h);
            hash_f32(*r1, h);
            (stops, extend, transform)
        }
        ColorBrush::Sweep {
            center,
            start_angle,
            end_angle,
            stops,
            extend,
            transform,
        } => {
            3u8.hash(h);
            hash_floats(center, h);
            hash_f32(*start_angle, h);
            hash_f32(*end_angle, h);
            (stops, extend, transform)
        }
    };
    stops.len().hash(h);
    for stop in stops {
        hash_f32(stop.offset, h);
        hash_floats(&stop.color, h);
    }
    (*extend as u8).hash(h);
    hash_floats(transform, h);
}

fn hash_verbs(verbs: &[PathVerb], h: &mut DefaultHasher) {
    verbs.len().hash(h);
    for v in verbs {
        match *v {
            PathVerb::Move(p) => {
                0u8.hash(h);
                hash_f32(p[0], h);
                hash_f32(p[1], h);
            }
            PathVerb::Line(p) => {
                1u8.hash(h);
                hash_f32(p[0], h);
                hash_f32(p[1], h);
            }
            PathVerb::Quad(a, b) => {
                2u8.hash(h);
                hash_f32(a[0], h);
                hash_f32(a[1], h);
                hash_f32(b[0], h);
                hash_f32(b[1], h);
            }
            PathVerb::Cubic(a, b, c) => {
                3u8.hash(h);
                hash_f32(a[0], h);
                hash_f32(a[1], h);
                hash_f32(b[0], h);
                hash_f32(b[1], h);
                hash_f32(c[0], h);
                hash_f32(c[1], h);
            }
            PathVerb::Close => 4u8.hash(h),
        }
    }
}

const FULLSCREEN_WGSL: &str = r"
@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}
";

const STRAIGHTEN_WGSL: &str = r"
@group(0) @binding(0) var picture: texture_2d<f32>;

@fragment
fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let c = textureLoad(picture, vec2<i32>(at.xy), 0);
    if (c.a <= 0.0) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(c.rgb / c.a, c.a);
}
";

const SHADOW_BLUR_WGSL: &str = r"
struct Pass {
    params: vec4<f32>,
    channel: vec4<f32>,
}
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var<uniform> pass_: Pass;

fn read(at: vec2<i32>, size: vec2<i32>) -> f32 {
    var coord = at;
    if (pass_.channel.w > 0.5) {
        coord = clamp(at, vec2<i32>(0), max(size - vec2<i32>(1), vec2<i32>(0)));
    } else if (any(at < vec2<i32>(0)) || any(at >= size)) {
        return 0.0;
    }
    let c = textureLoad(source, coord, 0);
    return select(c.r, c.a, pass_.channel.x > 0.5);
}

@fragment
fn fs(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let tex_size = vec2<i32>(textureDimensions(source));
    let size = select(
        tex_size,
        min(tex_size, vec2<i32>(pass_.channel.yz)),
        pass_.channel.y > 0.5 && pass_.channel.z > 0.5,
    );
    let here = vec2<i32>(position.xy);
    let step = select(vec2<i32>(1, 0), vec2<i32>(0, 1), pass_.params.x > 0.5);
    var sum = 0.0;
    if (pass_.params.y < 0.5) {
        let sigma = pass_.params.z;
        let radius = i32(pass_.params.w);
        var weights = 0.0;
        for (var i = -radius; i <= radius; i++) {
            let w = exp(-f32(i * i) / (2.0 * sigma * sigma));
            weights += w;
            sum += w * read(here + step * i, size);
        }
        return vec4<f32>(sum / weights, 0.0, 0.0, 1.0);
    }
    let n = i32(pass_.params.z);
    let start = -i32(pass_.params.w);
    for (var i = 0; i < n; i++) {
        sum += read(here + step * (start + i), size);
    }
    return vec4<f32>(sum / f32(n), 0.0, 0.0, 1.0);
}
";

const SHADOW_LAY_WGSL: &str = r"
struct Lay {
    color: vec4<f32>,
    // xy: reach - offset in pixels; zw: valid unaligned bounds [pw, ph]
    shift: vec4<f32>,
}
@group(0) @binding(0) var blurred: texture_2d<f32>;
@group(0) @binding(1) var<uniform> lay: Lay;

fn load_valid(i: vec2<i32>, limit: vec2<i32>) -> f32 {
    if (any(i < vec2<i32>(0)) || any(i >= limit)) {
        return 0.0;
    }
    return textureLoad(blurred, i, 0).r;
}

@fragment
fn fs(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let limit = min(vec2<i32>(textureDimensions(blurred)), vec2<i32>(lay.shift.zw));
    let pos = position.xy + lay.shift.xy - vec2<f32>(0.5);
    let i = vec2<i32>(floor(pos));
    let f = pos - floor(pos);
    let c00 = load_valid(i, limit);
    let c10 = load_valid(i + vec2<i32>(1, 0), limit);
    let c01 = load_valid(i + vec2<i32>(0, 1), limit);
    let c11 = load_valid(i + vec2<i32>(1, 1), limit);
    let cov = mix(mix(c00, c10, f.x), mix(c01, c11, f.x), f.y);
    return lay.color * cov;
}
";

struct Vello {
    renderer: vello_gpu::Renderer,
    resources: vello_gpu::Resources,
}

struct Pass {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
}

struct CachedPicture {
    key: u64,
    bytes: usize,
    picture: Picture,
}

pub struct TextPainter {
    format: wgpu::TextureFormat,
    straighten: Pass,
    shadow_blur: Pass,
    lay: Pass,
    blur: blur::BlurPasses,
    masks: MaskRaster,
    pool: TexturePool,
    blur_pool: TexturePool,
    images: image::ImageCache,
    vello: Option<Vello>,
    depths: Vec<((u16, u16), wgpu::TextureView)>,
    cache: Vec<CachedPicture>,
    cache_bytes: usize,
    /// Brackets every command buffer the painter submits with GPU timestamps
    #[cfg(test)]
    timer: Option<shape_tests::Timer>,
}

/// What drawing a shape into a vello scene needs beyond the scene: the bitmap glyphs' textures, bound for the render
/// that draws the scene, and the area a colour glyph's unclipped fill covers.
struct SceneCtx<'a> {
    images: &'a mut image::ImageCache,
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
    bindings: vello_gpu::TextureBindings,
    canvas: Rect,
    /// Flatten curves within this many canvas pixels before vello sees them (see [`fill_path`])
    flatten: Option<f64>,
}

fn color([r, g, b, a]: [f32; 4]) -> Color {
    Color::new([r, g, b, a])
}

/// Draws `shape` in `color` into `scene`, whose transform is `base`. A blur's draws are drawn plainly (the blur itself
/// is [`blur`]'s), each in its own colour, faded together by the blur's alpha.
fn draw_shape(
    scene: &mut vello_gpu::Scene,
    shape: &TextShape,
    rgba: [f32; 4],
    base: Affine,
    ctx: &mut SceneCtx<'_>,
) -> Result<(), String> {
    let [r, g, b, a] = rgba;
    match shape {
        TextShape::Color(ops) => color::draw(scene, ops, a, ctx.canvas, ctx.flatten),
        TextShape::Image { image, transform } => image::draw(scene, image, transform, a, base, ctx),
        TextShape::Blur { draws, .. } => {
            if a.is_nan() || a <= 0.0 {
                return Ok(());
            }
            let faded = a < 1.0;
            if faded {
                scene.push_opacity_layer(a);
            }
            for draw in draws {
                draw_shape(scene, &draw.shape, draw.color, base, ctx)?;
            }
            if faded {
                scene.pop_layer();
            }
        }
        TextShape::Bold { .. } => {
            // its fill and its stroke overlap, so it fades as one
            let faded = a < 1.0;
            if faded {
                scene.push_opacity_layer(a);
            }
            scene.set_paint(color([r, g, b, 1.0]));
            fill_shape(scene, shape, ctx.flatten)?;
            if faded {
                scene.pop_layer();
            }
        }
        _ => {
            scene.set_paint(color(rgba));
            fill_shape(scene, shape, ctx.flatten)?;
        }
    }
    Ok(())
}

/// The shadow `draw` casts: a blurred group's is its draws' silhouette blurred by both (Gaussians add their
/// variances), `None` for none.
fn shadow_of(draw: &TextDraw) -> Option<Shadow> {
    let shadow = draw.shadow?;
    Some(match draw.shape {
        TextShape::Blur { radius, .. } if radius.is_finite() && radius > 0.0 => Shadow {
            blur: shadow.blur.max(0.0).hypot(radius),
            offset: shadow.offset,
        },
        _ => shadow,
    })
}

/// Whether `draw` is drawn by a blur run.
fn blurred(draw: &TextDraw) -> bool {
    draw.shadow.is_none() && matches!(draw.shape, TextShape::Blur { radius, .. } if radius > 0.0)
}

fn path(verbs: &[PathVerb]) -> BezPath {
    let p = |[x, y]: [f32; 2]| (f64::from(x), f64::from(y));
    let mut path = BezPath::new();
    for verb in verbs {
        match *verb {
            PathVerb::Move(a) => path.move_to(p(a)),
            PathVerb::Line(a) => path.line_to(p(a)),
            PathVerb::Quad(a, b) => path.quad_to(p(a), p(b)),
            PathVerb::Cubic(a, b, c) => path.curve_to(p(a), p(b), p(c)),
            PathVerb::Close => path.close_path(),
        }
    }
    path
}

/// Fills `path`. With `flatten`, its curves are flattened here within that many pixels of its own space first (a
/// group a blur renders at a fraction of its size, see `blur::DECIMATED_FLATTENING`).
fn fill_path(scene: &mut vello_gpu::Scene, path: &BezPath, flatten: Option<f64>) {
    match flatten {
        Some(tolerance) => scene.fill_path(&polyline(path, tolerance)),
        None => scene.fill_path(path),
    }
}

fn polyline(path: &BezPath, tolerance: f64) -> BezPath {
    let mut lines = BezPath::new();
    kurbo::flatten(path.iter(), tolerance, |el| lines.push(el));
    lines
}

fn fill_shape(
    scene: &mut vello_gpu::Scene,
    shape: &TextShape,
    flatten: Option<f64>,
) -> Result<(), String> {
    match shape {
        TextShape::Rect { rect, radius } => {
            let [x, y, w, h] = rect.map(f64::from);
            if *radius > 0.0 {
                let r = f64::from(*radius).min(w / 2.0).min(h / 2.0);
                fill_path(
                    scene,
                    &RoundedRect::new(x, y, x + w, y + h, r).to_path(0.05),
                    flatten,
                );
            } else {
                scene.fill_rect(&Rect::new(x, y, x + w, y + h));
            }
        }
        TextShape::Fill(verbs) => {
            scene.set_fill_rule(Fill::NonZero);
            fill_path(scene, &path(verbs), flatten);
        }
        TextShape::FillEvenOdd(verbs) => {
            scene.set_fill_rule(Fill::EvenOdd);
            fill_path(scene, &path(verbs), flatten);
            scene.set_fill_rule(Fill::NonZero);
        }
        TextShape::LinearGradientFill {
            path: verbs,
            start,
            end,
            start_color,
            end_color,
        } => {
            let gradient = Gradient::new_linear(
                (f64::from(start[0]), f64::from(start[1])),
                (f64::from(end[0]), f64::from(end[1])),
            )
            .with_stops([
                ColorStop::from((0.0f32, color(*start_color))),
                ColorStop::from((1.0f32, color(*end_color))),
            ]);
            scene.set_fill_rule(Fill::NonZero);
            scene.set_paint(gradient);
            fill_path(scene, &path(verbs), flatten);
        }
        TextShape::Bold { path: verbs, width } => {
            scene.set_fill_rule(Fill::NonZero);
            let outline = path(verbs);
            fill_path(scene, &outline, flatten);
            let style = Stroke::new(f64::from(*width))
                .with_join(Join::Miter)
                .with_miter_limit(4.0)
                .with_caps(Cap::Butt);
            fill_path(
                scene,
                &kurbo::stroke(outline, &style, &StrokeOpts::default(), 0.01),
                flatten,
            );
        }
        TextShape::Stroke { path: verbs, width } => {
            // expanded here, within a hundredth of a pixel, and filled: vello's own stroker works within a quarter of a
            // pixel
            scene.set_fill_rule(Fill::NonZero);
            let style = Stroke::new(f64::from(*width)).with_join(Join::Round);
            let outline = kurbo::stroke(path(verbs), &style, &StrokeOpts::default(), 0.01);
            fill_path(scene, &outline, flatten);
        }
        TextShape::VectorStroke {
            path: verbs,
            width,
            cap,
            join,
            miter_limit,
            dash,
        } => {
            scene.set_fill_rule(Fill::NonZero);
            let base = path(verbs);
            let stroked_src: BezPath = if let Some(([on, off], offset)) = dash {
                if *on <= 0.0 {
                    return Ok(());
                }
                if *off <= 0.0 {
                    base
                } else {
                    let mut dashed = BezPath::new();
                    for el in kurbo::dash(
                        base.elements().iter().copied(),
                        f64::from(*offset),
                        &[f64::from(*on), f64::from(*off)],
                    ) {
                        dashed.push(el);
                    }
                    dashed
                }
            } else {
                base
            };
            let style = Stroke::new(f64::from(*width))
                .with_caps(match cap {
                    StrokeCap::Butt => Cap::Butt,
                    StrokeCap::Round => Cap::Round,
                    StrokeCap::Square => Cap::Square,
                })
                .with_join(match join {
                    StrokeJoin::Miter => Join::Miter,
                    StrokeJoin::Round => Join::Round,
                    StrokeJoin::Bevel => Join::Bevel,
                })
                .with_miter_limit(f64::from(*miter_limit));
            let outline = kurbo::stroke(stroked_src, &style, &StrokeOpts::default(), 0.05);
            fill_path(scene, &outline, flatten);
        }
        // their own paint: `draw_shape` draws them
        TextShape::Color(_) | TextShape::Image { .. } | TextShape::Blur { .. } => {}
    }
    Ok(())
}

fn blur_passes(shadow: &Shadow) -> Vec<[f32; 4]> {
    if shadow.blur <= 0.0 {
        return vec![[0.0, 1.0, 1.0, 0.0]];
    }
    let sigma = (shadow.blur / 2.0).max(0.01);
    let radius = (3.0 * sigma).ceil();
    vec![[0.0, 0.0, sigma, radius], [1.0, 0.0, sigma, radius]]
}

impl TextPainter {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let pool = TexturePool::with_budget_bytes(64 * 1024 * 1024);
        let pass = |label: &str, wgsl: &str, uniform: bool, target: wgpu::ColorTargetState| {
            let mut entries = vec![wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }];
            if uniform {
                entries.push(wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                });
            }
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &entries,
            });
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(format!("{FULLSCREEN_WGSL}{wgsl}").into()),
            });
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            });
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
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
                    targets: &[Some(target)],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
            Pass { layout, pipeline }
        };
        let plain = |format| wgpu::ColorTargetState {
            format,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        };
        let over = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        Self {
            format,
            straighten: pass("text straighten", STRAIGHTEN_WGSL, false, plain(format)),
            shadow_blur: pass(
                "text shadow blur",
                SHADOW_BLUR_WGSL,
                true,
                plain(wgpu::TextureFormat::R32Float),
            ),
            lay: pass(
                "text shadow",
                SHADOW_LAY_WGSL,
                true,
                wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: Some(wgpu::BlendState {
                        color: over,
                        alpha: over,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                },
            ),
            blur: blur::BlurPasses::new(device),
            masks: MaskRaster::new(device),
            pool,
            blur_pool: TexturePool::with_budget_bytes(BLUR_POOL_BYTES),
            images: image::ImageCache::default(),
            vello: None,
            depths: Vec::new(),
            cache: Vec::new(),
            cache_bytes: 0,
            #[cfg(test)]
            timer: None,
        }
    }

    pub fn clear_cache(&mut self) {
        self.cache.clear();
        self.cache_bytes = 0;
        self.images.clear();
        self.blur_pool.clear();
    }

    fn cache_get(&mut self, key: u64) -> Option<Picture> {
        let pos = self.cache.iter().position(|e| e.key == key)?;
        let entry = self.cache.remove(pos);
        let pic = entry.picture.clone();
        self.cache.push(entry);
        Some(pic)
    }

    fn cache_insert(&mut self, key: u64, bytes: usize, picture: Picture) {
        if bytes > MAX_CACHE_BYTES {
            return;
        }
        if let Some(pos) = self.cache.iter().position(|e| e.key == key) {
            let old = self.cache.remove(pos);
            self.cache_bytes -= old.bytes;
        }
        while !self.cache.is_empty()
            && (self.cache.len() >= MAX_CACHE_ENTRIES || self.cache_bytes + bytes > MAX_CACHE_BYTES)
        {
            let evicted = self.cache.remove(0);
            self.cache_bytes -= evicted.bytes;
        }
        self.cache_bytes += bytes;
        self.cache.push(CachedPicture {
            key,
            bytes,
            picture,
        });
    }

    pub fn warm(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        self.vello(device, queue);
    }

    fn vello(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> &mut Vello {
        self.vello.get_or_insert_with(|| {
            let (renderer, resources) = vello_gpu::Renderer::new(
                device,
                queue,
                &vello_gpu::RenderTargetConfig {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    width: 1,
                    height: 1,
                },
            );
            Vello {
                renderer,
                resources,
            }
        })
    }

    fn depth(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        (w, h): (u16, u16),
    ) -> wgpu::TextureView {
        if let Some(pos) = self.depths.iter().position(|(k, _)| *k == (w, h)) {
            let entry = self.depths.remove(pos);
            let view = entry.1.clone();
            self.depths.push(entry);
            view
        } else {
            if self.depths.len() >= MAX_DEPTHS {
                self.depths.remove(0);
            }
            let depth = self
                .vello(device, queue)
                .renderer
                .create_depth_texture_view(&vello_gpu::RenderSize {
                    width: w,
                    height: h,
                });
            self.depths.push(((w, h), depth.clone()));
            depth
        }
    }

    fn encoder(&mut self, device: &wgpu::Device) -> wgpu::CommandEncoder {
        #[allow(unused_mut)]
        let mut encoder = device.create_command_encoder(&Default::default());
        #[cfg(test)]
        if let Some(timer) = &mut self.timer {
            timer.mark(&mut encoder, false);
        }
        encoder
    }

    #[allow(unused_mut)]
    fn submit(&mut self, queue: &wgpu::Queue, mut encoder: wgpu::CommandEncoder) {
        #[cfg(test)]
        if let Some(timer) = &mut self.timer {
            timer.mark(&mut encoder, true);
        }
        queue.submit([encoder.finish()]);
    }

    /// Records the render of `scene` onto `target` into `encoder`. Vello writes its buffers through the queue, so the
    /// encoder is submitted before the next render.
    #[allow(clippy::too_many_arguments)]
    fn render_into(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene: &vello_gpu::Scene,
        size: (u16, u16),
        target: &wgpu::TextureView,
        clear: bool,
        bindings: &vello_gpu::TextureBindings,
    ) -> Result<(), String> {
        let depth = self.depth(device, queue, size);
        let vello = self.vello(device, queue);
        let mut options = vello_gpu::RenderOptions::default();
        if !clear {
            options.target_init = vello_gpu::TargetInit::SrcOver;
        }
        vello
            .renderer
            .render(
                scene,
                &mut vello.resources,
                encoder,
                vello_gpu::RenderTarget {
                    view: target,
                    depth_view: Some(&depth),
                },
                bindings,
                options,
            )
            .map_err(|e| format!("vello: {e:?}"))
    }

    #[allow(clippy::too_many_arguments)]
    fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &vello_gpu::Scene,
        size: (u16, u16),
        target: &wgpu::TextureView,
        clear: bool,
        bindings: &vello_gpu::TextureBindings,
    ) -> Result<(), String> {
        let mut encoder = self.encoder(device);
        self.render_into(
            device,
            queue,
            &mut encoder,
            scene,
            size,
            target,
            clear,
            bindings,
        )?;
        self.submit(queue, encoder);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn fullscreen(
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pass: &Pass,
        source: &wgpu::TextureView,
        uniform: Option<&wgpu::Buffer>,
        target: &wgpu::TextureView,
        load: wgpu::LoadOp<wgpu::Color>,
    ) {
        let mut entries = vec![wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(source),
        }];
        if let Some(buffer) = uniform {
            entries.push(wgpu::BindGroupEntry {
                binding: 1,
                resource: buffer.as_entire_binding(),
            });
        }
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pass.layout,
            entries: &entries,
        });
        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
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
        rp.set_pipeline(&pass.pipeline);
        rp.set_bind_group(0, &group, &[]);
        rp.draw(0..3, 0..1);
    }

    fn uniform(device: &wgpu::Device, queue: &wgpu::Queue, values: &[f32; 8]) -> wgpu::Buffer {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("text shadow uniform"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        queue.write_buffer(&buffer, 0, &bytes);
        buffer
    }

    fn uniform4(device: &wgpu::Device, queue: &wgpu::Queue, values: [f32; 4]) -> wgpu::Buffer {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("text uniform"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        queue.write_buffer(&buffer, 0, &bytes);
        buffer
    }

    #[allow(clippy::too_many_arguments)]
    fn shadow_batch(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        draws: &[&TextDraw],
        shadow: &Shadow,
        (width, height): (u32, u32),
        drawn: &wgpu::TextureView,
        clear: bool,
    ) -> Result<(), String> {
        let ox = shadow.offset[0].abs().ceil() as u32;
        let oy = shadow.offset[1].abs().ceil() as u32;
        let reach = ox.max(oy) + (2.0 * shadow.blur).ceil() as u32 + 4;
        let (pw, ph) = (width + 2 * reach, height + 2 * reach);
        let qsize = (
            quantize_64(u16::try_from(pw).map_err(|_| format!("a text shadow {pw} wide"))?),
            quantize_64(u16::try_from(ph).map_err(|_| format!("a text shadow {ph} high"))?),
        );
        let qdim = (u32::from(qsize.0), u32::from(qsize.1));
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let coverage = self.pool.take(
            device,
            "text shadow coverage",
            qdim,
            wgpu::TextureFormat::Rgba8Unorm,
            usage,
        );
        let mut scene = vello_gpu::Scene::new(qsize.0, qsize.1);
        scene.set_fill_rule(Fill::NonZero);
        let base = Affine::translate((f64::from(reach), f64::from(reach)));
        scene.set_transform(base);
        let reach_px = f64::from(reach);
        let mut ctx = SceneCtx {
            images: &mut self.images,
            device,
            queue,
            bindings: vello_gpu::TextureBindings::new(),
            flatten: None,
            canvas: Rect::new(
                -reach_px,
                -reach_px,
                f64::from(width) + reach_px,
                f64::from(height) + reach_px,
            ),
        };
        // a silhouette: a colour or bitmap glyph's own alpha, a blurred group's draws in their own alpha
        let white = [1.0, 1.0, 1.0, 1.0];
        let first_a = draws[0].color[3];
        let uniform_alpha = draws.iter().all(|d| (d.color[3] - first_a).abs() <= 1e-6);
        if uniform_alpha {
            for draw in draws {
                draw_shape(&mut scene, &draw.shape, white, base, &mut ctx)?;
            }
        } else {
            let mut idx = 0usize;
            while idx < draws.len() {
                let group_a = draws[idx].color[3];
                let mut end = idx + 1;
                while end < draws.len() && (draws[end].color[3] - group_a).abs() <= 1e-6 {
                    end += 1;
                }
                if group_a < 1.0 {
                    scene.push_opacity_layer(group_a);
                }
                for draw in &draws[idx..end] {
                    draw_shape(&mut scene, &draw.shape, white, base, &mut ctx)?;
                }
                if group_a < 1.0 {
                    scene.pop_layer();
                }
                idx = end;
            }
        }
        let bindings = ctx.bindings;
        self.render(
            device,
            queue,
            &scene,
            qsize,
            coverage.view(),
            true,
            &bindings,
        )?;
        let ping = [
            self.pool.take(
                device,
                "text shadow blur a",
                qdim,
                wgpu::TextureFormat::R32Float,
                usage,
            ),
            self.pool.take(
                device,
                "text shadow blur b",
                qdim,
                wgpu::TextureFormat::R32Float,
                usage,
            ),
        ];
        let mut encoder = self.encoder(device);
        let passes = blur_passes(shadow);
        let mut buffers = Vec::new();
        for (k, p) in passes.iter().enumerate() {
            let channel = if k == 0 { 1.0 } else { 0.0 };
            buffers.push(Self::uniform(
                device,
                queue,
                &[p[0], p[1], p[2], p[3], channel, 0.0, 0.0, 0.0],
            ));
        }
        for (k, buffer) in buffers.iter().enumerate() {
            let source = if k == 0 {
                coverage.view()
            } else {
                ping[(k + 1) % 2].view()
            };
            Self::fullscreen(
                device,
                &mut encoder,
                &self.shadow_blur,
                source,
                Some(buffer),
                ping[k % 2].view(),
                wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
            );
        }
        let blurred = ping[(passes.len() + 1) % 2].view();
        let [r, g, b, _] = draws[0].color;
        let a = if uniform_alpha { first_a } else { 1.0 };
        let lay = Self::uniform(
            device,
            queue,
            &[
                r * a,
                g * a,
                b * a,
                a,
                reach as f32 - shadow.offset[0],
                reach as f32 - shadow.offset[1],
                pw as f32,
                ph as f32,
            ],
        );
        let load = if clear {
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
        } else {
            wgpu::LoadOp::Load
        };
        Self::fullscreen(
            device,
            &mut encoder,
            &self.lay,
            blurred,
            Some(&lay),
            drawn,
            load,
        );
        self.submit(queue, encoder);
        Ok(())
    }

    pub fn paint(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        paint: &TextPaint,
        (width, height): (u32, u32),
    ) -> Result<Picture, String> {
        let key = hash_paint(paint, width, height, self.format);
        if let Some(cached) = self.cache_get(key) {
            return Ok(cached);
        }
        let size = (
            u16::try_from(width).map_err(|_| format!("a text picture {width} wide"))?,
            u16::try_from(height).map_err(|_| format!("a text picture {height} high"))?,
        );
        let qsize = (quantize_64(size.0), quantize_64(size.1));
        let qdim = (u32::from(qsize.0), u32::from(qsize.1));
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let drawn = self.pool.take(
            device,
            "text drawn",
            qdim,
            wgpu::TextureFormat::Rgba8Unorm,
            usage,
        );
        let mut drawn_once = false;
        let mut batch: Vec<&TextDraw> = Vec::new();
        let canvas = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
        let flush =
            |painter: &mut Self, batch: &mut Vec<&TextDraw>, force: bool, drawn_once: &mut bool| {
                if batch.is_empty() && !force {
                    return Ok::<(), String>(());
                }
                let mut scene = vello_gpu::Scene::new(qsize.0, qsize.1);
                scene.set_fill_rule(Fill::NonZero);
                let mut ctx = SceneCtx {
                    images: &mut painter.images,
                    device,
                    queue,
                    bindings: vello_gpu::TextureBindings::new(),
                    canvas,
                    flatten: None,
                };
                for draw in batch.drain(..) {
                    draw_shape(
                        &mut scene,
                        &draw.shape,
                        draw.color,
                        Affine::IDENTITY,
                        &mut ctx,
                    )?;
                }
                let bindings = ctx.bindings;
                painter.render(
                    device,
                    queue,
                    &scene,
                    qsize,
                    drawn.view(),
                    !*drawn_once,
                    &bindings,
                )?;
                *drawn_once = true;
                Ok(())
            };
        // in order: runs of draws with the same shadow and colour, runs of blurred groups, and the plain draws between
        let draws = &paint.draws;
        let mut i = 0usize;
        while i < draws.len() {
            let draw = &draws[i];
            if let Some(shadow) = shadow_of(draw) {
                flush(self, &mut batch, false, &mut drawn_once)?;
                let rgb = [draw.color[0], draw.color[1], draw.color[2]];
                let mut group = vec![draw];
                i += 1;
                while i < draws.len() {
                    let next = &draws[i];
                    if shadow_of(next) == Some(shadow)
                        && [next.color[0], next.color[1], next.color[2]] == rgb
                    {
                        group.push(next);
                        i += 1;
                    } else {
                        break;
                    }
                }
                self.shadow_batch(
                    device,
                    queue,
                    &group,
                    &shadow,
                    (width, height),
                    drawn.view(),
                    !drawn_once,
                )?;
                drawn_once = true;
            } else if blurred(draw) {
                flush(self, &mut batch, false, &mut drawn_once)?;
                let start = i;
                while i < draws.len() && blurred(&draws[i]) {
                    i += 1;
                }
                self.blur_run(
                    device,
                    queue,
                    &draws[start..i],
                    (width, height),
                    drawn.view(),
                    qdim,
                    &mut drawn_once,
                )?;
            } else {
                batch.push(draw);
                i += 1;
            }
        }
        let force = !drawn_once;
        flush(self, &mut batch, force, &mut drawn_once)?;
        let picture_usage = usage | wgpu::TextureUsages::COPY_SRC;
        let picture = self.pool.take(
            device,
            "text picture",
            (width, height),
            self.format,
            picture_usage,
        );
        let mut encoder = self.encoder(device);
        Self::fullscreen(
            device,
            &mut encoder,
            &self.straighten,
            drawn.view(),
            None,
            picture.view(),
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
        );
        self.submit(queue, encoder);
        let out = Picture::from_pooled(picture);
        let bytes = (width as usize) * (height as usize) * bytes_per_pixel(self.format);
        self.cache_insert(key, bytes, out.clone());
        Ok(out)
    }

    /// The combined coverage of the masks of `masks` the layer pass does not cut inline ([`MaskRaster`]), at canvas
    /// `size`, cached; `None` when it cuts them all.
    pub fn rasterize_masks(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        masks: &MaskSet,
        (width, height): (u32, u32),
    ) -> Result<Option<Picture>, String> {
        if !masks.rasterized() || width == 0 || height == 0 {
            return Ok(None);
        }
        let key = crate::compositing::masks::key(masks, (width, height));
        if let Some(cached) = self.cache_get(key) {
            return Ok(Some(cached));
        }
        let mut encoder = device.create_command_encoder(&Default::default());
        let picture = self
            .masks
            .encode(device, &mut encoder, &self.pool, masks, (width, height));
        queue.submit([encoder.finish()]);
        if let Some(picture) = &picture {
            let bytes = (width as usize) * (height as usize) * 4;
            self.cache_insert(key, bytes, picture.clone());
        }
        Ok(picture)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::Gpu;
    use editor_types::compose::{MaskCoverage, MaskShape};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn bounds_depths_and_caches_static_pictures_with_gaussian_shadows() {
        let gpu = Gpu::new(true).expect("GPU");
        let errors = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&errors);
        gpu.device.on_uncaptured_error(Arc::new(move |e| {
            eprintln!("wgpu error: {e}");
            count.fetch_add(1, Ordering::Relaxed);
        }));
        let mut painter = TextPainter::new(&gpu.device, wgpu::TextureFormat::Rgba16Float);
        let paint = TextPaint {
            draws: vec![
                TextDraw {
                    shape: TextShape::Rect {
                        rect: [12.0, 12.0, 48.0, 32.0],
                        radius: 6.0,
                    },
                    color: [0.0, 0.0, 0.0, 0.6],
                    shadow: Some(Shadow {
                        blur: 6.0,
                        offset: [1.5, -2.25],
                    }),
                },
                TextDraw {
                    shape: TextShape::Rect {
                        rect: [12.0, 12.0, 48.0, 32.0],
                        radius: 6.0,
                    },
                    color: [1.0, 0.5, 0.25, 1.0],
                    shadow: None,
                },
            ],
        };

        for i in 0..15u32 {
            let w = 100 + i * 70;
            let h = 100 + i * 70;
            let _ = painter
                .paint(&gpu.device, &gpu.queue, &paint, (w, h))
                .expect("paint");
        }
        assert!(
            painter.depths.len() <= MAX_DEPTHS,
            "depth buffers should be bounded to {MAX_DEPTHS}, got {}",
            painter.depths.len()
        );

        let before_entries = painter.cache.len();
        let before_bytes = painter.cache_bytes;
        let _ = painter
            .paint(&gpu.device, &gpu.queue, &paint, (100, 100))
            .expect("cached hit");
        assert_eq!(painter.cache.len(), before_entries);
        assert_eq!(painter.cache_bytes, before_bytes);

        painter.clear_cache();
        assert_eq!(painter.cache.len(), 0);
        assert_eq!(painter.cache_bytes, 0);

        let rect_only = MaskSet {
            count: 1,
            masks: {
                let mut m = [MaskShape::default(); editor_types::compose::MAX_MASKS];
                m[0] = MaskShape {
                    coverage: MaskCoverage::Rect,
                    rect: [10.0, 10.0, 90.0, 90.0],
                    ..Default::default()
                };
                m
            },
            segments: Vec::new(),
        };
        assert!(
            painter
                .rasterize_masks(&gpu.device, &gpu.queue, &rect_only, (128, 128))
                .expect("analytic")
                .is_none()
        );
        let star_mask = MaskSet {
            count: 1,
            masks: {
                let mut m = [MaskShape::default(); editor_types::compose::MAX_MASKS];
                m[0] = MaskShape {
                    coverage: MaskCoverage::FillOutline,
                    rect: [20.0, 20.0, 100.0, 100.0],
                    outline: [0, 3],
                    invert: false,
                    opacity: 0.85,
                    feather: 3.0,
                    ..Default::default()
                };
                m
            },
            segments: vec![
                [60.0, 20.0, 100.0, 100.0],
                [100.0, 100.0, 20.0, 100.0],
                [20.0, 100.0, 60.0, 20.0],
            ],
        };
        let star_pic = painter
            .rasterize_masks(&gpu.device, &gpu.queue, &star_mask, (128, 128))
            .expect("polygon feathered mask")
            .expect("some pic");
        let read_r = |pic: &Picture, x: u32, y: u32| read_coverage(&gpu, pic, x, y);
        let outside_r = read_r(&star_pic, 0, 0);
        let inside_r = read_r(&star_pic, 60, 70);
        assert!(
            outside_r < 0.05 && inside_r > 0.7,
            "expected star mask outside~0 and inside~0.85, got outside={outside_r}, inside={inside_r}"
        );

        let inv_mask = MaskSet {
            count: 1,
            masks: {
                let mut m = [MaskShape {
                    coverage: MaskCoverage::Outline,
                    rect: [20.0, 20.0, 100.0, 100.0],
                    outline: [0, 3],
                    invert: true,
                    opacity: 0.9,
                    feather: 3.0,
                    ..Default::default()
                }; editor_types::compose::MAX_MASKS];
                m[1..].fill(MaskShape::default());
                m
            },
            segments: star_mask.segments.clone(),
        };
        let inv_pic = painter
            .rasterize_masks(&gpu.device, &gpu.queue, &inv_mask, (128, 128))
            .expect("inverted feathered mask")
            .expect("some pic");
        let inv_out = read_r(&inv_pic, 0, 0);
        let inv_in = read_r(&inv_pic, 60, 70);
        assert!(
            inv_out > 0.7 && inv_in < 0.1,
            "expected inverted star mask outside~0.9 and inside<0.1, got outside={inv_out}, inside={inv_in}"
        );
        assert_eq!(painter.cache.len(), 2);
        assert!(
            painter
                .rasterize_masks(&gpu.device, &gpu.queue, &star_mask, (128, 128))
                .expect("cached mask hit")
                .is_some()
        );
        assert_eq!(painter.cache.len(), 2);
        painter.clear_cache();
        assert_eq!(errors.load(Ordering::Relaxed), 0);
    }

    /// One texel of a mask coverage picture (`R16Float`, as the mask raster draws it).
    fn read_coverage(gpu: &Gpu, pic: &Picture, x: u32, y: u32) -> f32 {
        let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("coverage readback"),
            size: 256,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: pic.level(0).texture(),
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: Some(1),
                },
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit([enc.finish()]);
        let s = buf.slice(..4);
        s.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        let bytes = s.get_mapped_range().expect("range").to_vec();
        assert_eq!(
            pic.level(0).texture().format(),
            wgpu::TextureFormat::R16Float
        );
        let h = u16::from_le_bytes([bytes[0], bytes[1]]);
        let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
        let exp = i32::from((h >> 10) & 0x1f);
        let frac = f32::from(h & 0x3ff);
        sign * match exp {
            0 => frac * 2f32.powi(-24),
            31 => f32::INFINITY,
            _ => (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
        }
    }

    fn read_rgba8(gpu: &Gpu, pic: &Picture, x: u32, y: u32) -> [u8; 4] {
        let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rgba8 readback"),
            size: 256,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: pic.level(0).texture(),
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: Some(1),
                },
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit([enc.finish()]);
        let s = buf.slice(..4);
        s.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        let bytes = s.get_mapped_range().expect("range").to_vec();
        [bytes[0], bytes[1], bytes[2], bytes[3]]
    }

    #[test]
    fn text2_shadow_batch_no_double_blend_on_overlapping_uniform_alpha() {
        let gpu = Gpu::new(true).expect("GPU");
        let mut painter = TextPainter::new(&gpu.device, wgpu::TextureFormat::Rgba8Unorm);
        let shadow = Shadow {
            blur: 0.0,
            offset: [0.0, 0.0],
        };
        let rect = TextShape::Rect {
            rect: [16.0, 16.0, 32.0, 32.0],
            radius: 0.0,
        };
        // Two overlapping shadow shapes with uniform alpha 0.5 (e.g. stroke shadow + fill shadow)
        let paint = TextPaint {
            draws: vec![
                TextDraw {
                    shape: rect.clone(),
                    color: [0.0, 0.0, 0.0, 0.5],
                    shadow: Some(shadow),
                },
                TextDraw {
                    shape: rect,
                    color: [0.0, 0.0, 0.0, 0.5],
                    shadow: Some(shadow),
                },
            ],
        };
        let pic = painter
            .paint(&gpu.device, &gpu.queue, &paint, (64, 64))
            .expect("paint");
        let rgba = read_rgba8(&gpu, &pic, 32, 32);
        let alpha = f32::from(rgba[3]) / 255.0;
        assert!(
            (alpha - 0.5).abs() < 0.04,
            "overlapping uniform-alpha shadows must not double-blend (~0.5, not ~0.75), got {alpha} ({rgba:?})"
        );

        // Bold shadow (fill + stroke inside fill_shape) with non-uniform batch alpha must not double-blend
        let square = vec![
            PathVerb::Move([16.0, 16.0]),
            PathVerb::Line([48.0, 16.0]),
            PathVerb::Line([48.0, 48.0]),
            PathVerb::Line([16.0, 48.0]),
            PathVerb::Close,
        ];
        let other = vec![
            PathVerb::Move([2.0, 2.0]),
            PathVerb::Line([8.0, 2.0]),
            PathVerb::Line([8.0, 8.0]),
            PathVerb::Line([2.0, 8.0]),
            PathVerb::Close,
        ];
        let bold_paint = TextPaint {
            draws: vec![
                TextDraw {
                    shape: TextShape::Bold {
                        path: square,
                        width: 4.0,
                    },
                    color: [0.0, 0.0, 0.0, 0.5],
                    shadow: Some(shadow),
                },
                TextDraw {
                    shape: TextShape::Fill(other),
                    color: [0.0, 0.0, 0.0, 0.8],
                    shadow: Some(shadow),
                },
            ],
        };
        let bold_pic = painter
            .paint(&gpu.device, &gpu.queue, &bold_paint, (64, 64))
            .expect("bold shadow paint");
        let edge_rgba = read_rgba8(&gpu, &bold_pic, 16, 32);
        let edge_alpha = f32::from(edge_rgba[3]) / 255.0;
        assert!(
            (edge_alpha - 0.5).abs() < 0.05,
            "Bold shadow stroke+fill overlap must not double-blend (~0.5), got {edge_alpha} ({edge_rgba:?})"
        );
    }

    #[test]
    fn xform5_feathered_mask_reaching_canvas_borders_stays_opaque() {
        let gpu = Gpu::new(true).expect("GPU");
        let mut painter = TextPainter::new(&gpu.device, wgpu::TextureFormat::Rgba16Float);
        // Half-canvas rect [0, 0, 64, 128] touching left, top, and bottom borders with feather=10
        let left_half = MaskSet {
            count: 1,
            masks: {
                let mut m = [MaskShape::default(); editor_types::compose::MAX_MASKS];
                m[0] = MaskShape {
                    coverage: MaskCoverage::FillRect,
                    rect: [0.0, 0.0, 64.0, 128.0],
                    outline: [0, 0],
                    invert: false,
                    opacity: 1.0,
                    feather: 10.0,
                    ..Default::default()
                };
                m
            },
            segments: Vec::new(),
        };
        let pic = painter
            .rasterize_masks(&gpu.device, &gpu.queue, &left_half, (128, 128))
            .expect("left half feathered mask")
            .expect("some pic");
        let corner = read_coverage(&gpu, &pic, 0, 0);
        let left_mid = read_coverage(&gpu, &pic, 0, 64);
        let seam = read_coverage(&gpu, &pic, 64, 64);
        let right_mid = read_coverage(&gpu, &pic, 127, 64);
        assert!(
            corner > 0.98 && left_mid > 0.98,
            "mask reaching canvas borders must stay ~1.0 (not fade inward), got corner={corner}, left_mid={left_mid}"
        );
        assert!(
            (0.35..=0.65).contains(&seam) && right_mid < 0.02,
            "interior seam should feather (~0.5) and right border ~0.0, got seam={seam}, right_mid={right_mid}"
        );

        // Non-64-aligned canvas (100x100) with oversized mask extending past all 4 borders
        let full_100 = MaskSet {
            count: 1,
            masks: {
                let mut m = [MaskShape::default(); editor_types::compose::MAX_MASKS];
                m[0] = MaskShape {
                    coverage: MaskCoverage::FillRect,
                    rect: [-40.0, -40.0, 140.0, 140.0],
                    outline: [0, 0],
                    invert: false,
                    opacity: 1.0,
                    feather: 10.0,
                    ..Default::default()
                };
                m
            },
            segments: Vec::new(),
        };
        let pic100 = painter
            .rasterize_masks(&gpu.device, &gpu.queue, &full_100, (100, 100))
            .expect("oversized feathered mask")
            .expect("some pic");
        for (x, y) in [(0, 0), (99, 0), (0, 99), (99, 99), (50, 50)] {
            let v = read_coverage(&gpu, &pic100, x, y);
            assert!(
                v > 0.98,
                "oversized feathered mask on 100x100 canvas must stay ~1.0 at ({x}, {y}), got {v}"
            );
        }
    }
}
