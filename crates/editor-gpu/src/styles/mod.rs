//! Layer styles drawn from a layer's alpha: Drop Shadow, Inner Shadow, Outer Glow, Inner Glow, Bevel and Stroke.
//!
//! Every length is in canvas pixels and every colour is straight (not premultiplied) RGBA in the pictures' colour
//! space: display codes in 0..1, or a colour-managed project's working space, where the engine converts them. Its
//! alpha multiplies the style's `opacity`.
//!
//! - **Size** is the blur's extent: a Gaussian of sigma `size / 3` (its falloff spans about `±size`). Size 0 is a hard
//!   edge with no blur. Sizes are clamped to 0..[`MAX_SIZE`].
//! - **Spread and choke** remap the blurred alpha: `a' = clamp(a / max(1 - f, 0.01), 0, 1)`.
//! - **Drop Shadow**: `remap(blur(alpha))(x - offset)` times opacity, the colour normal-over behind the layer.
//! - **Outer Glow**: `remap(blur(alpha))(x)` times opacity, normal-over behind the layer, above the drop shadow.
//! - **Inner Shadow**: mask `remap(1 - blur(alpha)(x - offset))`; the layer's colour multiplied by the style's colour,
//!   by mask times opacity, clipped to the layer's alpha. Choke, as on Inner Glow, grows the matte the style draws from,
//!   so it thickens the shadow.
//! - **Inner Glow** (from the edges): mask `remap(1 - blur(alpha))`, glowing inwards from the edges; the colour screened
//!   over the layer's, clipped to the layer's alpha.
//! - **Bevel** (inner, smooth): a height field `blur(alpha)` of sigma `hypot(size, soften) / 3`, its gradient scaled by
//!   `depth * size` into a normal lit from `angle_rad` (0 is light from +x, counter-clockwise, screen y down, so the
//!   light's xy is `(cos a, -sin a)`) at `altitude_rad` (0..pi/2). Where the surface faces the light more than a flat
//!   one, `(dot(n, L) - flat) / (1 - flat)` screens the highlight colour over the layer's; where it faces it less,
//!   `(flat - dot(n, L)) / flat` multiplies in the shadow colour; both times opacity, clipped to the layer's alpha. A
//!   flat interior is left as it is.
//! - **Stroke** follows the layer's 50 % alpha contour with crisp, antialiased (about 1 px) edges and round outer
//!   corners. Outside: the contour grown by `size`, behind the layer, so the layer's own antialiased edge blends over
//!   it. Inside: a band `size` wide inside the contour, normal-over on the layer, clipped to its alpha. Center: half of
//!   each. The part behind reaches only about 1 px inside the contour, under the layer's antialiased edge, so a
//!   translucent layer shows it no deeper than that.
//! - The layer comes in with straight colour, as every picture does, and the styled picture goes out straight. Inner
//!   styles work on that colour; where the layer's alpha is 0 the layer is left as it is. From the bottom up: Drop
//!   Shadow, Outer Glow, the Outside or Center stroke's part behind, the layer, then on it Inner Glow, Inner Shadow,
//!   Bevel, the Inside or Center stroke's part on top.
//! - The canvas is surrounded by alpha 0.
//! - The layer's own opacity scales the whole styled result, so a fading layer never shows its shadow through itself.
//!
//! One pass reads the layer's alpha into an `R16Float` mask at a resolution set by the largest sigma (1/1 below
//! sigma 2, 1/2 below sigma 6, else 1/4), averaging the canvas pixels each mask texel covers. Each distinct sigma is
//! blurred from it by a separable Gaussian of bilinear tap pairs, less the variance the averaging and the bilinear
//! read-back add, which cannot go below that floor: next to a sigma of 6 or more a sigma under about 2 draws as about
//! 2. A stroke seeds the contour's crossings between neighbouring pixel centres and jump-floods the nearest one with
//! jumps of at most half of `next_pow2(size + 2)`. One full-resolution pass then reads the layer, every mask and the
//! stroke's nearest crossings and writes the styled picture.

use crate::compositing::{Picture, StyledPicture};
use crate::pool::{PooledTexture, TexturePool};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrokeAt {
    Outside,
    Inside,
    Center,
}

/// One resolved style: lengths in canvas pixels, colours straight display-referred RGBA in 0..1 (the colour's alpha
/// multiplies `opacity`), `spread`, `choke` and `depth` fractions (1.0 is 100 %), angles in radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CanvasStyle {
    DropShadow {
        color: [f32; 4],
        opacity: f32,
        offset: [f32; 2],
        spread: f32,
        size: f32,
    },
    InnerShadow {
        color: [f32; 4],
        opacity: f32,
        offset: [f32; 2],
        choke: f32,
        size: f32,
    },
    OuterGlow {
        color: [f32; 4],
        opacity: f32,
        spread: f32,
        size: f32,
    },
    InnerGlow {
        color: [f32; 4],
        opacity: f32,
        choke: f32,
        size: f32,
    },
    Bevel {
        highlight: [f32; 4],
        shadow: [f32; 4],
        opacity: f32,
        depth: f32,
        size: f32,
        soften: f32,
        angle_rad: f32,
        altitude_rad: f32,
    },
    Stroke {
        color: [f32; 4],
        opacity: f32,
        size: f32,
        position: StrokeAt,
    },
}

/// The largest size (and soften) a style takes, in canvas pixels; larger ones are drawn at this size.
pub const MAX_SIZE: f32 = 500.0;

pub struct Shader {
    pub id: &'static str,
    pub source: &'static str,
    pub uniform_size: u64,
}

const EXTRACT_WGSL: &str = include_str!("wgsl/extract.wgsl");
const BLUR_WGSL: &str = include_str!("wgsl/blur.wgsl");
/// The styles' composite as a library: its `styled_at` and what that reads, bound as one group. The composite pass
/// ([`COMPOSITE_PASS_WGSL`]) and the compositor's layer pass for a styled picture both draw it.
pub(crate) const COMPOSITE_WGSL: &str = include_str!("wgsl/composite.wgsl");
const COMPOSITE_PASS_WGSL: &str = concat!(
    include_str!("wgsl/composite.wgsl"),
    r#"
@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn composite(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return styled_at(at.xy);
}
"#
);
const STROKE_WGSL: &str = include_str!("wgsl/stroke.wgsl");

const BLUR_TAP_ROWS: usize = 32;
const MAX_TAPS: usize = BLUR_TAP_ROWS * 2;
const MAX_RADIUS: usize = (MAX_TAPS - 1) * 2;
const COMPOSITE_ROWS: usize = 15;

const EXTRACT_UNIFORM_SIZE: u64 = 16;
const BLUR_UNIFORM_SIZE: u64 = 16 * (1 + BLUR_TAP_ROWS as u64);
const COMPOSITE_UNIFORM_SIZE: u64 = 16 * COMPOSITE_ROWS as u64;
const STROKE_UNIFORM_SIZE: u64 = 16;

pub const SHADERS: &[Shader] = &[
    Shader {
        id: "styles-extract",
        source: EXTRACT_WGSL,
        uniform_size: EXTRACT_UNIFORM_SIZE,
    },
    Shader {
        id: "styles-blur",
        source: BLUR_WGSL,
        uniform_size: BLUR_UNIFORM_SIZE,
    },
    Shader {
        id: "styles-composite",
        source: COMPOSITE_WGSL,
        uniform_size: COMPOSITE_UNIFORM_SIZE,
    },
    Shader {
        id: "styles-stroke",
        source: STROKE_WGSL,
        uniform_size: STROKE_UNIFORM_SIZE,
    },
];

const MASK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;
const EDGE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Float;
const MARGIN_STEP: u32 = 64;

#[derive(Clone, Copy)]
enum Kind {
    DropShadow,
    OuterGlow,
    InnerShadow,
    InnerGlow,
    Bevel,
    Stroke,
}

const KINDS: usize = 6;

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::DropShadow => "Drop Shadow",
            Kind::OuterGlow => "Outer Glow",
            Kind::InnerShadow => "Inner Shadow",
            Kind::InnerGlow => "Inner Glow",
            Kind::Bevel => "Bevel",
            Kind::Stroke => "Stroke",
        }
    }
}

/// A style drawn from a blurred mask, with the composite's rows holding its amounts and the row whose w holds its
/// mask's factor.
struct Masked {
    kind: Kind,
    amount_rows: &'static [usize],
    factor_row: usize,
}

/// The masked styles, in the order of their masks' bindings (3 onwards).
const MASKED: [Masked; 5] = [
    Masked {
        kind: Kind::DropShadow,
        amount_rows: &[1],
        factor_row: 2,
    },
    Masked {
        kind: Kind::OuterGlow,
        amount_rows: &[3],
        factor_row: 4,
    },
    Masked {
        kind: Kind::InnerShadow,
        amount_rows: &[5],
        factor_row: 6,
    },
    Masked {
        kind: Kind::InnerGlow,
        amount_rows: &[7],
        factor_row: 8,
    },
    Masked {
        kind: Kind::Bevel,
        amount_rows: &[9, 10],
        factor_row: 12,
    },
];

const STROKE_COLOR_ROW: usize = 13;
const STROKE_SHAPE_ROW: usize = 14;

impl CanvasStyle {
    fn kind(&self) -> Kind {
        match self {
            CanvasStyle::DropShadow { .. } => Kind::DropShadow,
            CanvasStyle::OuterGlow { .. } => Kind::OuterGlow,
            CanvasStyle::InnerShadow { .. } => Kind::InnerShadow,
            CanvasStyle::InnerGlow { .. } => Kind::InnerGlow,
            CanvasStyle::Bevel { .. } => Kind::Bevel,
            CanvasStyle::Stroke { .. } => Kind::Stroke,
        }
    }

    fn numbers(&self) -> Vec<f32> {
        match *self {
            CanvasStyle::DropShadow {
                color,
                opacity,
                offset,
                spread,
                size,
            }
            | CanvasStyle::InnerShadow {
                color,
                opacity,
                offset,
                choke: spread,
                size,
            } => [&color[..], &offset[..], &[opacity, spread, size]].concat(),
            CanvasStyle::OuterGlow {
                color,
                opacity,
                spread,
                size,
            }
            | CanvasStyle::InnerGlow {
                color,
                opacity,
                choke: spread,
                size,
            } => [&color[..], &[opacity, spread, size]].concat(),
            CanvasStyle::Bevel {
                highlight,
                shadow,
                opacity,
                depth,
                size,
                soften,
                angle_rad,
                altitude_rad,
            } => [
                &highlight[..],
                &shadow[..],
                &[opacity, depth, size, soften, angle_rad, altitude_rad],
            ]
            .concat(),
            CanvasStyle::Stroke {
                color,
                opacity,
                size,
                ..
            } => [&color[..], &[opacity, size]].concat(),
        }
    }

    /// Writes the style's rows of the composite's uniforms and returns its blur's sigma in canvas pixels (0 for none).
    fn write(&self, rows: &mut [[f32; 4]; COMPOSITE_ROWS]) -> f32 {
        match *self {
            CanvasStyle::DropShadow {
                color,
                opacity,
                offset,
                spread,
                size,
            } => {
                rows[1] = paint(color, opacity);
                rows[2] = [offset[0], offset[1], gain(spread), 0.0];
                sigma(size)
            }
            CanvasStyle::OuterGlow {
                color,
                opacity,
                spread,
                size,
            } => {
                rows[3] = paint(color, opacity);
                rows[4] = [0.0, 0.0, gain(spread), 0.0];
                sigma(size)
            }
            CanvasStyle::InnerShadow {
                color,
                opacity,
                offset,
                choke,
                size,
            } => {
                rows[5] = paint(color, opacity);
                rows[6] = [offset[0], offset[1], gain(choke), 0.0];
                sigma(size)
            }
            CanvasStyle::InnerGlow {
                color,
                opacity,
                choke,
                size,
            } => {
                rows[7] = paint(color, opacity);
                rows[8] = [0.0, 0.0, gain(choke), 0.0];
                sigma(size)
            }
            CanvasStyle::Bevel {
                highlight,
                shadow,
                opacity,
                depth,
                size,
                soften,
                angle_rad,
                altitude_rad,
            } => {
                let size = size.clamp(0.0, MAX_SIZE);
                let (rise, run) = altitude_rad
                    .clamp(0.0, std::f32::consts::FRAC_PI_2)
                    .sin_cos();
                rows[9] = paint(highlight, opacity);
                rows[10] = paint(shadow, opacity);
                rows[11] = [run * angle_rad.cos(), -run * angle_rad.sin(), rise, rise];
                rows[12] = [depth.max(0.0) * size.max(1.0), 0.0, 0.0, 0.0];
                sigma(size).hypot(sigma(soften)).min(MAX_SIZE / 3.0)
            }
            CanvasStyle::Stroke {
                color,
                opacity,
                size,
                position,
            } => {
                let size = size.clamp(0.0, MAX_SIZE);
                rows[STROKE_COLOR_ROW] = paint(color, opacity);
                rows[STROKE_SHAPE_ROW] = match position {
                    StrokeAt::Outside => [size, 0.0, 0.0, 0.0],
                    StrokeAt::Inside => [0.0, size, 0.0, 0.0],
                    StrokeAt::Center => [size / 2.0, size / 2.0, 0.0, 0.0],
                };
                0.0
            }
        }
    }
}

fn paint(color: [f32; 4], opacity: f32) -> [f32; 4] {
    let amount = opacity.clamp(0.0, 1.0) * color[3].clamp(0.0, 1.0);
    [color[0], color[1], color[2], amount]
}

fn gain(spread: f32) -> f32 {
    1.0 / (1.0 - spread.clamp(0.0, 1.0)).max(0.01)
}

fn sigma(size: f32) -> f32 {
    size.clamp(0.0, MAX_SIZE) / 3.0
}

fn factor_for(sigma: f32) -> u32 {
    if sigma < 2.0 {
        1
    } else if sigma < 6.0 {
        2
    } else {
        4
    }
}

/// The variance, in canvas pixels squared, that averaging `factor` x `factor` pixels into a mask texel and reading it
/// back bilinearly adds to a blur.
fn prefilter_variance(factor: u32) -> f32 {
    if factor == 1 {
        return 0.0;
    }
    let f = factor as f32;
    (f * f - 1.0) / 12.0 + f * f / 6.0
}

/// One side of a normalised Gaussian of `sigma` mask texels, its taps paired so one bilinear read fetches two: tap 0 is
/// the centre, each other is `(offset, weight)` read on both sides.
fn gaussian_taps(sigma: f32) -> Vec<[f32; 2]> {
    let radius = ((3.0 * sigma).ceil() as usize).min(MAX_RADIUS);
    if radius == 0 {
        return vec![[0.0, 1.0]];
    }
    let weights: Vec<f32> = (0..=radius)
        .map(|i| (-((i * i) as f32) / (2.0 * sigma * sigma)).exp())
        .collect();
    let total = weights[0] + 2.0 * weights[1..].iter().sum::<f32>();
    let mut taps = vec![[0.0, weights[0] / total]];
    for i in (1..=radius).step_by(2) {
        let near = weights[i];
        let far = weights.get(i + 1).copied().unwrap_or(0.0);
        let both = near + far;
        let offset = (i as f32 * near + (i + 1) as f32 * far) / both;
        taps.push([offset, both / total]);
    }
    taps
}

struct MaskPlan {
    factor: u32,
    margin: u32,
    size: (u32, u32),
    blurs: Vec<Vec<[f32; 2]>>,
}

struct Plan {
    masks: Option<MaskPlan>,
    /// For each of [`MASKED`], the blur its mask reads, if it reads one.
    mask_blur: [Option<usize>; MASKED.len()],
    /// The stroke's jump-flood jumps, largest first; empty without a stroke.
    jumps: Vec<u32>,
    uniforms: [[f32; 4]; COMPOSITE_ROWS],
}

fn plan(styles: &[CanvasStyle], (width, height): (u32, u32), opacity: f32) -> Result<Plan, String> {
    if styles.is_empty() {
        return Err("no layer styles to apply".into());
    }
    if !opacity.is_finite() {
        return Err("a styled layer whose opacity is not finite".into());
    }
    if width == 0 || height == 0 {
        return Err(format!("a {width}x{height} canvas has no pixels"));
    }
    let mut uniforms = [[0.0f32; 4]; COMPOSITE_ROWS];
    let mut seen = [false; KINDS];
    let mut sigmas = [0.0f32; KINDS];
    for style in styles {
        let kind = style.kind();
        if std::mem::replace(&mut seen[kind as usize], true) {
            return Err(format!(
                "two {} styles on one layer, which takes one of each",
                kind.name()
            ));
        }
        if !style.numbers().iter().all(|v| v.is_finite()) {
            return Err(format!(
                "a {} style has a number that is not finite",
                kind.name()
            ));
        }
        sigmas[kind as usize] = style.write(&mut uniforms);
    }

    let blurred: Vec<(usize, &Masked)> = MASKED
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            sigmas[m.kind as usize] > 0.0 && m.amount_rows.iter().any(|&r| uniforms[r][3] > 0.0)
        })
        .collect();
    let mut mask_blur = [None; MASKED.len()];
    let masks = blurred
        .iter()
        .map(|(_, m)| sigmas[m.kind as usize])
        .reduce(f32::max)
        .map(|largest| {
            let factor = factor_for(largest);
            let mut distinct: Vec<f32> = Vec::new();
            for &(slot, m) in &blurred {
                let s = sigmas[m.kind as usize];
                let index = distinct.iter().position(|&d| d == s).unwrap_or_else(|| {
                    distinct.push(s);
                    distinct.len() - 1
                });
                mask_blur[slot] = Some(index);
                uniforms[m.factor_row][3] = factor as f32;
            }
            let f = factor as f32;
            let blurs: Vec<Vec<[f32; 2]>> = distinct
                .iter()
                .map(|&s| gaussian_taps((s * s - prefilter_variance(factor)).max(0.0).sqrt() / f))
                .collect();
            let radius = blurs.iter().map(|taps| taps.len() * 2).max().unwrap_or(0) as u32;
            let margin = ((radius + 3) * factor).div_ceil(MARGIN_STEP) * MARGIN_STEP;
            MaskPlan {
                factor,
                margin,
                size: (
                    (width + 2 * margin).div_ceil(factor),
                    (height + 2 * margin).div_ceil(factor),
                ),
                blurs,
            }
        });
    uniforms[0] = [
        masks.as_ref().map_or(0.0, |m| m.margin as f32),
        width as f32,
        height as f32,
        opacity.clamp(0.0, 1.0),
    ];
    let [behind, front, ..] = uniforms[STROKE_SHAPE_ROW];
    let width = behind.max(front);
    let jumps = if uniforms[STROKE_COLOR_ROW][3] > 0.0 && width > 0.0 {
        let span = (width.ceil() as u32 + 2).next_power_of_two();
        std::iter::successors(Some(span / 2), |&j| (j > 1).then_some(j / 2)).collect()
    } else {
        // A stroke with no width or no colour draws nothing, so the composite skips it.
        uniforms[STROKE_COLOR_ROW][3] = 0.0;
        Vec::new()
    };
    Ok(Plan {
        masks,
        mask_blur,
        jumps,
        uniforms,
    })
}

#[derive(Clone, Copy)]
enum Binding {
    Load,
    Sample,
    Sampler,
    Uniform,
}

struct Pass {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

struct PassSpec {
    label: &'static str,
    source: &'static str,
    entry: &'static str,
    bindings: &'static [Binding],
    target: Option<wgpu::TextureFormat>,
}

/// The mask factors, each with its own extraction entry point (`extract_<factor>`), in the order of [`SPECS`].
const FACTORS: [u32; 3] = [1, 2, 4];

const SPECS: [PassSpec; 7] = [
    PassSpec {
        label: "layer style alpha 1/1",
        source: EXTRACT_WGSL,
        entry: "extract_1",
        bindings: &[Binding::Load, Binding::Uniform],
        target: Some(MASK_FORMAT),
    },
    PassSpec {
        label: "layer style alpha 1/2",
        source: EXTRACT_WGSL,
        entry: "extract_2",
        bindings: &[Binding::Load, Binding::Uniform],
        target: Some(MASK_FORMAT),
    },
    PassSpec {
        label: "layer style alpha 1/4",
        source: EXTRACT_WGSL,
        entry: "extract_4",
        bindings: &[Binding::Load, Binding::Uniform],
        target: Some(MASK_FORMAT),
    },
    PassSpec {
        label: "layer style blur",
        source: BLUR_WGSL,
        entry: "blur",
        bindings: &[Binding::Sample, Binding::Sampler, Binding::Uniform],
        target: Some(MASK_FORMAT),
    },
    PassSpec {
        label: "layer style composite",
        source: COMPOSITE_PASS_WGSL,
        entry: "composite",
        bindings: &[
            Binding::Load,
            Binding::Sampler,
            Binding::Uniform,
            Binding::Sample,
            Binding::Sample,
            Binding::Sample,
            Binding::Sample,
            Binding::Sample,
            Binding::Load,
        ],
        target: None,
    },
    PassSpec {
        label: "layer style stroke seed",
        source: STROKE_WGSL,
        entry: "seed",
        bindings: &[Binding::Load, Binding::Uniform],
        target: Some(EDGE_FORMAT),
    },
    PassSpec {
        label: "layer style stroke flood",
        source: STROKE_WGSL,
        entry: "flood",
        bindings: &[Binding::Load, Binding::Uniform],
        target: Some(EDGE_FORMAT),
    },
];

/// The composite pass's bindings, which the compositor's layer pass binds as its group 1 for a styled picture: the
/// same entries make the same layout, so a styled picture's group is one the composite pass could bind too.
pub(crate) fn composite_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("layer style composite"),
        entries: &layout_entries(SPECS[COMPOSITE].bindings),
    })
}

/// The index of the composite pass in [`SPECS`].
const COMPOSITE: usize = 4;

fn layout_entries(bindings: &[Binding]) -> Vec<wgpu::BindGroupLayoutEntry> {
    bindings
        .iter()
        .enumerate()
        .map(|(i, binding)| wgpu::BindGroupLayoutEntry {
            binding: i as u32,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: match binding {
                Binding::Load | Binding::Sample => wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float {
                        filterable: matches!(binding, Binding::Sample),
                    },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                Binding::Sampler => wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                Binding::Uniform => wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            },
            count: None,
        })
        .collect()
}

fn build_pass(
    device: &wgpu::Device,
    spec: &PassSpec,
    format: wgpu::TextureFormat,
) -> Result<Pass, String> {
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(spec.label),
        entries: &layout_entries(spec.bindings),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(spec.label),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(spec.label),
        source: wgpu::ShaderSource::Wgsl(spec.source.into()),
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(spec.label),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some(spec.entry),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: spec.target.unwrap_or(format),
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    });
    if let Some(e) = pollster::block_on(scope.pop()) {
        return Err(format!("the shader `{}` does not compile: {e}", spec.label));
    }
    Ok(Pass { pipeline, layout })
}

fn uniform(device: &wgpu::Device, label: &str, rows: &[[f32; 4]]) -> Result<wgpu::Buffer, String> {
    let bytes: Vec<u8> = rows
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: bytes.len() as u64,
        usage: wgpu::BufferUsages::UNIFORM,
        mapped_at_creation: true,
    });
    buffer
        .slice(..)
        .get_mapped_range_mut()
        .map_err(|e| format!("the {label} buffer does not map: {e}"))?
        .copy_from_slice(&bytes);
    buffer.unmap();
    Ok(buffer)
}

/// Writes the first pass's start and the last pass's end into a timestamp query set (indices 0 and 1).
struct Timing<'a> {
    query_set: Option<&'a wgpu::QuerySet>,
    started: bool,
}

impl<'a> Timing<'a> {
    fn writes(&mut self, last: bool) -> Option<wgpu::RenderPassTimestampWrites<'a>> {
        let query_set = self.query_set?;
        let first = !std::mem::replace(&mut self.started, true);
        (first || last).then_some(wgpu::RenderPassTimestampWrites {
            query_set,
            beginning_of_pass_write_index: first.then_some(0),
            end_of_pass_write_index: last.then_some(1),
        })
    }
}

fn draw(
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    pass: &Pass,
    group: &wgpu::BindGroup,
    timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
) {
    let mut render = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("layer styles"),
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
        timestamp_writes: timestamps,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    render.set_pipeline(&pass.pipeline);
    render.set_bind_group(0, group, &[]);
    render.draw(0..3, 0..1);
}

fn group(
    device: &wgpu::Device,
    pass: &Pass,
    resources: &[wgpu::BindingResource<'_>],
) -> wgpu::BindGroup {
    let entries: Vec<wgpu::BindGroupEntry> = resources
        .iter()
        .enumerate()
        .map(|(i, resource)| wgpu::BindGroupEntry {
            binding: i as u32,
            resource: resource.clone(),
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("layer styles"),
        layout: &pass.layout,
        entries: &entries,
    })
}

struct Masks {
    alpha: PooledTexture,
    blurred: Vec<Option<PooledTexture>>,
}

impl Masks {
    fn view(&self, blur: usize) -> &wgpu::TextureView {
        self.blurred
            .get(blur)
            .and_then(Option::as_ref)
            .unwrap_or(&self.alpha)
            .view()
    }
}

/// A styled picture's own resources ([`LayerStyler::defer`]): the composite's bind group and what it binds, held until
/// the picture is drawn so the texture pool does not hand them to another pass first.
pub struct StyledLayer {
    group: wgpu::BindGroup,
    _layer: Picture,
    _masks: Option<Masks>,
    _edges: Option<PooledTexture>,
    _params: wgpu::Buffer,
}

impl StyledLayer {
    pub(crate) fn group(&self) -> &wgpu::BindGroup {
        &self.group
    }
}

pub struct LayerStyler {
    format: wgpu::TextureFormat,
    pool: TexturePool,
    sampler: wgpu::Sampler,
    /// One extraction pass for each of [`FACTORS`].
    extract: [Pass; FACTORS.len()],
    blur: Pass,
    composite: Pass,
    seed: Pass,
    flood: Pass,
    unused: PooledTexture,
    no_edges: PooledTexture,
}

const USAGE: wgpu::TextureUsages =
    wgpu::TextureUsages::RENDER_ATTACHMENT.union(wgpu::TextureUsages::TEXTURE_BINDING);

impl LayerStyler {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        pool: TexturePool,
    ) -> Result<Self, String> {
        let mut built =
            crate::compile::build_each(&SPECS, |spec| build_pass(device, spec, format)).into_iter();
        let mut next = || {
            built
                .next()
                .unwrap_or_else(|| Err("a layer style pass was not built".into()))
        };
        let extract = [next()?, next()?, next()?];
        let (blur, composite, seed, flood) = (next()?, next()?, next()?, next()?);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("layer style masks"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let unused = pool.take(
            device,
            "layer style unused mask",
            (1, 1),
            MASK_FORMAT,
            wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let no_edges = pool.take(
            device,
            "layer style unused stroke edges",
            (1, 1),
            EDGE_FORMAT,
            wgpu::TextureUsages::TEXTURE_BINDING,
        );
        Ok(Self {
            format,
            pool,
            sampler,
            extract,
            blur,
            composite,
            seed,
            flood,
            unused,
            no_edges,
        })
    }

    /// `layer`: a canvas-size picture (straight colour) in the styler's format. Returns a new canvas-size picture
    /// (straight colour) in that format: the shadow, the glow and an Outside or Center stroke behind the layer, the
    /// inner styles and an Inside or Center stroke on it, clipped to its alpha.
    /// `styles` holds at most one style of each kind; a second one, or none at all, is an error. `opacity` (0..1) is the
    /// layer's own opacity, applied to the styled result as a whole.
    pub fn apply(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        layer: &Picture,
        size: (u32, u32),
        styles: &[CanvasStyle],
        opacity: f32,
    ) -> Result<Picture, String> {
        self.encode(device, encoder, layer, size, (styles, opacity), None)
    }

    /// What [`LayerStyler::apply`] draws, left for the compositor to draw: the masks and the stroke's edges are drawn
    /// now, and the returned [`StyledPicture`] carries them so the compositor's layer pass styles it as it draws it,
    /// without the full-resolution styled picture in between. Because [`StyledPicture`] is distinct from [`Picture`],
    /// non-compositor callers cannot accidentally read the unstyled underlying texture.
    pub fn defer(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        layer: &Picture,
        size: (u32, u32),
        styles: &[CanvasStyle],
        opacity: f32,
    ) -> Result<StyledPicture, String> {
        let mut untimed = Timing {
            query_set: None,
            started: false,
        };
        let (plan, masks, edges) = self.prepare(
            device,
            encoder,
            layer,
            size,
            (styles, opacity),
            &mut untimed,
        )?;
        let (group, params) =
            self.composite_group(device, layer, &plan, masks.as_ref(), edges.as_ref())?;
        Ok(StyledPicture::new(
            layer.clone(),
            StyledLayer {
                group,
                _layer: layer.clone(),
                _masks: masks,
                _edges: edges,
                _params: params,
            },
        ))
    }

    fn encode(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        layer: &Picture,
        size: (u32, u32),
        (styles, opacity): (&[CanvasStyle], f32),
        query_set: Option<&wgpu::QuerySet>,
    ) -> Result<Picture, String> {
        let mut timing = Timing {
            query_set,
            started: false,
        };
        let (plan, masks, edges) =
            self.prepare(device, encoder, layer, size, (styles, opacity), &mut timing)?;
        self.draw_composite(
            device,
            encoder,
            layer,
            size,
            &plan,
            masks.as_ref(),
            edges.as_ref(),
            &mut timing,
        )
    }

    /// The one full-resolution pass: reads the layer, the masks and the stroke's edges and writes the styled picture.
    #[allow(clippy::too_many_arguments)]
    fn draw_composite(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        layer: &Picture,
        size: (u32, u32),
        plan: &Plan,
        masks: Option<&Masks>,
        edges: Option<&PooledTexture>,
        timing: &mut Timing<'_>,
    ) -> Result<Picture, String> {
        let (group, _params) = self.composite_group(device, layer, plan, masks, edges)?;
        let out = self
            .pool
            .take(device, "layer style picture", size, self.format, USAGE);
        draw(
            encoder,
            out.view(),
            &self.composite,
            &group,
            timing.writes(true),
        );
        Ok(Picture::from_pooled(out))
    }

    /// The plan of `styles` and the masks and stroke edges it draws from `layer`.
    #[allow(clippy::type_complexity)]
    fn prepare(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        layer: &Picture,
        size: (u32, u32),
        (styles, opacity): (&[CanvasStyle], f32),
        timing: &mut Timing<'_>,
    ) -> Result<(Plan, Option<Masks>, Option<PooledTexture>), String> {
        let plan = plan(styles, size, opacity)?;
        let masks = plan
            .masks
            .as_ref()
            .map(|m| self.draw_masks(device, encoder, layer, size, m, timing))
            .transpose()?;
        let edges = (!plan.jumps.is_empty())
            .then(|| self.draw_edges(device, encoder, layer, size, &plan.jumps, timing))
            .transpose()?;
        Ok((plan, masks, edges))
    }

    /// The composite's bind group over `layer`, the masks and the stroke's edges, and the uniform buffer it binds.
    fn composite_group(
        &self,
        device: &wgpu::Device,
        layer: &Picture,
        plan: &Plan,
        masks: Option<&Masks>,
        edges: Option<&PooledTexture>,
    ) -> Result<(wgpu::BindGroup, wgpu::Buffer), String> {
        let params = uniform(device, "layer style composite", &plan.uniforms)?;
        let mut resources = vec![
            wgpu::BindingResource::TextureView(layer.level(0)),
            wgpu::BindingResource::Sampler(&self.sampler),
            params.as_entire_binding(),
        ];
        resources.extend(plan.mask_blur.iter().map(|blur| {
            wgpu::BindingResource::TextureView(match (masks, blur) {
                (Some(masks), Some(blur)) => masks.view(*blur),
                _ => self.unused.view(),
            })
        }));
        resources.push(wgpu::BindingResource::TextureView(
            edges.unwrap_or(&self.no_edges).view(),
        ));
        let group = group(device, &self.composite, &resources);
        Ok((group, params))
    }

    fn draw_masks(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        layer: &Picture,
        (width, height): (u32, u32),
        plan: &MaskPlan,
        timing: &mut Timing<'_>,
    ) -> Result<Masks, String> {
        let extract = FACTORS
            .iter()
            .position(|&f| f == plan.factor)
            .map(|i| &self.extract[i])
            .ok_or_else(|| format!("no alpha extraction at 1/{}", plan.factor))?;
        let alpha = self
            .pool
            .take(device, "layer style alpha", plan.size, MASK_FORMAT, USAGE);
        let params = uniform(
            device,
            "layer style alpha",
            &[[
                plan.factor as f32,
                plan.margin as f32,
                width as f32,
                height as f32,
            ]],
        )?;
        draw(
            encoder,
            alpha.view(),
            extract,
            &group(
                device,
                extract,
                &[
                    wgpu::BindingResource::TextureView(layer.level(0)),
                    params.as_entire_binding(),
                ],
            ),
            timing.writes(false),
        );
        let texel = [1.0 / plan.size.0 as f32, 1.0 / plan.size.1 as f32];
        let mut blurred = Vec::with_capacity(plan.blurs.len());
        for taps in &plan.blurs {
            if taps.len() <= 1 {
                blurred.push(None);
                continue;
            }
            let across = self
                .pool
                .take(device, "layer style blur", plan.size, MASK_FORMAT, USAGE);
            self.blur_pass(
                device,
                encoder,
                &alpha,
                &across,
                taps,
                [texel[0], 0.0],
                timing,
            )?;
            let mask = self
                .pool
                .take(device, "layer style mask", plan.size, MASK_FORMAT, USAGE);
            self.blur_pass(
                device,
                encoder,
                &across,
                &mask,
                taps,
                [0.0, texel[1]],
                timing,
            )?;
            blurred.push(Some(mask));
        }
        Ok(Masks { alpha, blurred })
    }

    /// Seeds each pixel next to the layer's 50 % alpha contour with its nearest crossing, then jump-floods the
    /// nearest crossing to every pixel within the largest jump's reach.
    fn draw_edges(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        layer: &Picture,
        size: (u32, u32),
        jumps: &[u32],
        timing: &mut Timing<'_>,
    ) -> Result<PooledTexture, String> {
        let canvas = [size.0 as f32, size.1 as f32];
        let mut edges =
            self.pool
                .take(device, "layer style stroke edges", size, EDGE_FORMAT, USAGE);
        let params = uniform(
            device,
            "layer style stroke seed",
            &[[0.0, canvas[0], canvas[1], 0.0]],
        )?;
        draw(
            encoder,
            edges.view(),
            &self.seed,
            &group(
                device,
                &self.seed,
                &[
                    wgpu::BindingResource::TextureView(layer.level(0)),
                    params.as_entire_binding(),
                ],
            ),
            timing.writes(false),
        );
        for &jump in jumps {
            let next = self
                .pool
                .take(device, "layer style stroke edges", size, EDGE_FORMAT, USAGE);
            let params = uniform(
                device,
                "layer style stroke flood",
                &[[jump as f32, canvas[0], canvas[1], 0.0]],
            )?;
            draw(
                encoder,
                next.view(),
                &self.flood,
                &group(
                    device,
                    &self.flood,
                    &[
                        wgpu::BindingResource::TextureView(edges.view()),
                        params.as_entire_binding(),
                    ],
                ),
                timing.writes(false),
            );
            edges = next;
        }
        Ok(edges)
    }

    #[allow(clippy::too_many_arguments)]
    fn blur_pass(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        source: &PooledTexture,
        target: &PooledTexture,
        taps: &[[f32; 2]],
        step: [f32; 2],
        timing: &mut Timing<'_>,
    ) -> Result<(), String> {
        let mut rows = [[0.0f32; 4]; 1 + BLUR_TAP_ROWS];
        rows[0] = [step[0], step[1], taps.len() as f32, 0.0];
        for (i, tap) in taps.iter().enumerate() {
            let row = &mut rows[1 + i / 2];
            row[(i % 2) * 2] = tap[0];
            row[(i % 2) * 2 + 1] = tap[1];
        }
        let params = uniform(device, "layer style blur", &rows)?;
        draw(
            encoder,
            target.view(),
            &self.blur,
            &group(
                device,
                &self.blur,
                &[
                    wgpu::BindingResource::TextureView(source.view()),
                    wgpu::BindingResource::Sampler(&self.sampler),
                    params.as_entire_binding(),
                ],
            ),
            timing.writes(false),
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests;
