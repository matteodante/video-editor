pub use crate::input_color::{ColorSpaceRegistry, InputColorPass, InputColorSpace};
use crate::interop::Planes;
use crate::working::{self, WorkingFormat};
use editor_types::{ColorInfo, FrameInfo, Matrix, PixelFormat, Primaries, Range, Transfer};
use wgpu::util::DeviceExt;

#[derive(Clone, Copy, Debug)]
pub struct Conversion {
    pub y_offset: f64,
    pub y_scale: f64,
    pub c_offset: f64,
    pub c_scale: f64,
    pub code_max: f64,
    pub code_shift: f64,
    pub ycbcr_to_rgb: [[f64; 3]; 3],
    pub transfer: Transfer,
    pub to_bt2020: [[f64; 3]; 3],
    pub chroma: ChromaFilter,
    pub clamp: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChromaFilter {
    Nearest,
    Bilinear,
}

#[derive(Debug)]
pub struct ColorError(pub String);

impl std::fmt::Display for ColorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ColorError {}

impl Conversion {
    pub fn for_frame(format: PixelFormat, color: ColorInfo) -> Result<Self, ColorError> {
        let bits = format.bit_depth() as f64;
        let max_code = 2f64.powf(bits) - 1.0;
        let half = 2f64.powf(bits - 1.0);
        let unit = 2f64.powf(bits - 8.0);
        let (y_offset, y_scale, c_offset, c_scale) = match color.range {
            Range::Limited => (16.0 * unit, 219.0 * unit, 128.0 * unit, 224.0 * unit),
            Range::Full => (0.0, max_code, half, max_code),
            Range::Unspecified => {
                return Err(ColorError("the stream does not say its range".into()));
            }
        };
        let (code_max, code_shift) = match format {
            PixelFormat::Nv12 => (255.0, 1.0),
            PixelFormat::P010 | PixelFormat::P210 => (65535.0, 64.0),
        };
        let (kr, kb) = match color.matrix {
            Matrix::Bt709 => (0.2126, 0.0722),
            Matrix::Bt601 => (0.299, 0.114),
            Matrix::Bt2020Ncl => (0.2627, 0.0593),
            other => return Err(ColorError(format!("YCbCr matrix {other:?} is not handled"))),
        };
        let kg = 1.0 - kr - kb;
        let ycbcr_to_rgb = [
            [1.0, 0.0, 2.0 * (1.0 - kr)],
            [
                1.0,
                -2.0 * kb * (1.0 - kb) / kg,
                -2.0 * kr * (1.0 - kr) / kg,
            ],
            [1.0, 2.0 * (1.0 - kb), 0.0],
        ];
        match color.transfer {
            Transfer::Bt709 | Transfer::Srgb | Transfer::Linear => {}
            other => return Err(ColorError(format!("transfer {other:?} is not handled yet"))),
        }
        let source = match color.primaries {
            Primaries::Bt709 => BT709,
            Primaries::Bt2020 => BT2020,
            Primaries::DisplayP3 => P3_D65,
            other => return Err(ColorError(format!("primaries {other:?} are not handled"))),
        };
        let to_bt2020 = mul(&invert(&rgb_to_xyz(BT2020)), &rgb_to_xyz(source));
        Ok(Self {
            y_offset,
            y_scale,
            c_offset,
            c_scale,
            code_max,
            code_shift,
            ycbcr_to_rgb,
            transfer: color.transfer,
            to_bt2020,
            chroma: ChromaFilter::Nearest,
            clamp: false,
        })
    }

    pub fn with_chroma(mut self, chroma: ChromaFilter) -> Self {
        self.chroma = chroma;
        self
    }

    pub fn display_referred(format: PixelFormat, mut color: ColorInfo) -> Result<Self, ColorError> {
        match color.transfer {
            Transfer::Bt709 | Transfer::Srgb | Transfer::Unspecified => {}
            other => {
                return Err(ColorError(format!(
                    "transfer {other:?}, which 0.1.11 shows converted for the display, is not read yet"
                )));
            }
        }
        match color.primaries {
            Primaries::Bt709 | Primaries::Unspecified => {}
            other => {
                return Err(ColorError(format!(
                    "primaries {other:?}, which 0.1.11 shows converted for the display, are not read yet"
                )));
            }
        }
        color.transfer = Transfer::Bt709;
        color.primaries = Primaries::Bt709;
        if color.range == Range::Unspecified {
            color.range = Range::Limited;
        }
        if color.matrix == Matrix::Unspecified {
            color.matrix = Matrix::Bt709;
        }
        let mut conv = Self::for_frame(format, color)?.with_chroma(ChromaFilter::Bilinear);
        conv.transfer = Transfer::Linear;
        conv.to_bt2020 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        conv.clamp = true;
        Ok(conv)
    }
}

type Chromaticities = [[f64; 2]; 4];
const D65: [f64; 2] = [0.3127, 0.3290];
const BT709: Chromaticities = [[0.640, 0.330], [0.300, 0.600], [0.150, 0.060], D65];
const BT2020: Chromaticities = [[0.708, 0.292], [0.170, 0.797], [0.131, 0.046], D65];
const P3_D65: Chromaticities = [[0.680, 0.320], [0.265, 0.690], [0.150, 0.060], D65];

fn rgb_to_xyz(c: Chromaticities) -> [[f64; 3]; 3] {
    let xyz = |[x, y]: [f64; 2]| [x / y, 1.0, (1.0 - x - y) / y];
    let (r, g, b, w) = (xyz(c[0]), xyz(c[1]), xyz(c[2]), xyz(c[3]));
    let m = [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]];
    let s = apply(&invert(&m), w);
    [
        [m[0][0] * s[0], m[0][1] * s[1], m[0][2] * s[2]],
        [m[1][0] * s[0], m[1][1] * s[1], m[1][2] * s[2]],
        [m[2][0] * s[0], m[2][1] * s[1], m[2][2] * s[2]],
    ]
}

fn mul(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}

fn apply(m: &[[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}

fn invert(m: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let [[a, b, c], [d, e, f], [g, h, i]] = *m;
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    [
        [
            (e * i - f * h) / det,
            (c * h - b * i) / det,
            (b * f - c * e) / det,
        ],
        [
            (f * g - d * i) / det,
            (a * i - c * g) / det,
            (c * d - a * f) / det,
        ],
        [
            (d * h - e * g) / det,
            (b * g - a * h) / det,
            (a * e - b * d) / det,
        ],
    ]
}

pub fn to_linear(transfer: Transfer, v: f64) -> f64 {
    match transfer {
        Transfer::Bt709 => {
            if v < 0.081 {
                v / 4.5
            } else {
                ((v + 0.099) / 1.099).powf(1.0 / 0.45)
            }
        }
        Transfer::Srgb => {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        }
        _ => v,
    }
}

/// Unpacks a 16-bit unsigned integer sample (`0..=65535`) to `[0.0, 1.0]`
/// matching normalized `R16Unorm` / `Rg16Unorm` sampling.
#[inline]
pub fn unpack_unorm16(u: u16) -> f32 {
    f32::from(u) / 65535.0
}

pub fn reference_pixel(conv: &Conversion, y_word: u16, cb_word: u16, cr_word: u16) -> [f64; 3] {
    let code = |w: u16| w as f64 / conv.code_shift;
    let y = (code(y_word) - conv.y_offset) / conv.y_scale;
    let cb = (code(cb_word) - conv.c_offset) / conv.c_scale;
    let cr = (code(cr_word) - conv.c_offset) / conv.c_scale;
    let rgb_prime = apply(&conv.ycbcr_to_rgb, [y, cb, cr]);
    let linear = rgb_prime.map(|v| to_linear(conv.transfer, v));
    let out = apply(&conv.to_bt2020, linear);
    if conv.clamp {
        out.map(|v| v.clamp(0.0, 1.0))
    } else {
        out
    }
}

const SHADER_FLOAT_INPUTS: &str = r#"
@group(0) @binding(0) var luma: texture_2d<f32>;
@group(0) @binding(1) var chroma: texture_2d<f32>;

fn load_luma(xy: vec2<i32>) -> f32 {
    return textureLoad(luma, xy, 0).r;
}

fn load_chroma(xy: vec2<i32>) -> vec2<f32> {
    return textureLoad(chroma, xy, 0).rg;
}
"#;

const SHADER_UINT16_INPUTS: &str = r#"
@group(0) @binding(0) var luma: texture_2d<u32>;
@group(0) @binding(1) var chroma: texture_2d<u32>;

fn load_luma(xy: vec2<i32>) -> f32 {
    return f32(textureLoad(luma, xy, 0).r) / 65535.0;
}

fn load_chroma(xy: vec2<i32>) -> vec2<f32> {
    return vec2<f32>(textureLoad(chroma, xy, 0).rg) / 65535.0;
}
"#;

const SHADER_BODY: &str = r#"
struct Params {
    // y_offset, y_scale, c_offset, c_scale
    range: vec4<f32>,
    // code_max, code_shift, transfer (0 BT.709, 1 sRGB, 2 linear), chroma filter (0 nearest, 1 bilinear)
    code: vec4<f32>,
    ycbcr0: vec4<f32>,
    ycbcr1: vec4<f32>,
    ycbcr2: vec4<f32>,
    gamut0: vec4<f32>,
    gamut1: vec4<f32>,
    gamut2: vec4<f32>,
    // the box reduction of `reduced` (x: the side of the block, unused by `main`); y: 1 to clamp each value to 0..1
    extra: vec4<f32>,
}
@group(0) @binding(2) var out_image: texture_storage_2d<rgba16float, write>; // float32: @group(0) @binding(2) var out_image: texture_storage_2d<rgba32float, write>;
@group(0) @binding(3) var<uniform> p: Params;

fn to_code(v: f32) -> f32 {
    return floor(v * p.code.x + 0.5) / p.code.y;
}

fn to_linear(v: f32) -> f32 {
    let t = u32(p.code.z);
    if t == 0u {
        if v < 0.081 { return v / 4.5; }
        return pow((v + 0.099) / 1.099, 1.0 / 0.45);
    }
    if t == 1u {
        if v <= 0.04045 { return v / 12.92; }
        return pow((v + 0.055) / 1.055, 2.4);
    }
    return v;
}

fn convert(id: vec2<u32>) -> vec3<f32> {
    let lsize = textureDimensions(luma);
    let csize = textureDimensions(chroma);
    let sub_y = select(1u, 2u, lsize.y > csize.y);
    let yv = load_luma(vec2<i32>(id.xy));
    var cc: vec2<f32>;
    if p.code.w < 0.5 {
        let cv = load_chroma(vec2<i32>(i32(id.x / 2u), i32(id.y / sub_y)));
        cc = vec2<f32>(to_code(cv.x), to_code(cv.y));
    } else {
        // Horizontally always 2:1 (chroma i sits at luma 2i + 0.5). Vertically 2:1 for 4:2:0 or 1:1 for 4:2:2.
        let last = vec2<i32>(csize) - vec2<i32>(1);
        let y_scale = select(1.0, 0.5, lsize.y > csize.y);
        let y_off = select(0.0, 0.5, lsize.y > csize.y);
        let f = vec2<f32>((f32(id.x) - 0.5) * 0.5, (f32(id.y) - y_off) * y_scale);
        let base = floor(f);
        let t = f - base;
        let p0 = clamp(vec2<i32>(base), vec2<i32>(0), last);
        let p1 = clamp(vec2<i32>(base) + vec2<i32>(1), vec2<i32>(0), last);
        let c00 = load_chroma(vec2<i32>(p0.x, p0.y));
        let c10 = load_chroma(vec2<i32>(p1.x, p0.y));
        let c01 = load_chroma(vec2<i32>(p0.x, p1.y));
        let c11 = load_chroma(vec2<i32>(p1.x, p1.y));
        let cv = mix(mix(c00, c10, t.x), mix(c01, c11, t.x), t.y);
        cc = cv * p.code.x / p.code.y;
    }
    let y = (to_code(yv) - p.range.x) / p.range.y;
    let cb = (cc.x - p.range.z) / p.range.w;
    let cr = (cc.y - p.range.z) / p.range.w;
    let ycc = vec3<f32>(y, cb, cr);
    let rgb_prime = vec3<f32>(dot(p.ycbcr0.xyz, ycc), dot(p.ycbcr1.xyz, ycc), dot(p.ycbcr2.xyz, ycc));
    let lin = vec3<f32>(to_linear(rgb_prime.x), to_linear(rgb_prime.y), to_linear(rgb_prime.z));
    let out = vec3<f32>(dot(p.gamut0.xyz, lin), dot(p.gamut1.xyz, lin), dot(p.gamut2.xyz, lin));
    if p.extra.y > 0.5 {
        return clamp(out, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    return out;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(luma);
    if id.x >= size.x || id.y >= size.y { return; }
    textureStore(out_image, vec2<i32>(id.xy), vec4<f32>(convert(id.xy), 1.0));
}

// Each output pixel the mean of the converted pixels of its n x n block of the frame.
@compute @workgroup_size(8, 8)
fn reduced(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(out_image);
    if id.x >= size.x || id.y >= size.y { return; }
    let n = u32(p.extra.x);
    var sum = vec3<f32>(0.0);
    for (var y = 0u; y < n; y += 1u) {
        for (var x = 0u; x < n; x += 1u) {
            sum += convert(id.xy * n + vec2<u32>(x, y));
        }
    }
    textureStore(out_image, vec2<i32>(id.xy), vec4<f32>(sum / f32(n * n), 1.0));
}
"#;

fn yuv_to_linear_wgsl(uint16_inputs: bool) -> String {
    let inputs = if uint16_inputs {
        SHADER_UINT16_INPUTS
    } else {
        SHADER_FLOAT_INPUTS
    };
    format!("{inputs}\n{SHADER_BODY}")
}

pub struct YuvToLinear {
    working: WorkingFormat,
    pipeline: wgpu::ComputePipeline,
    reduced: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    uint_fallback: std::sync::OnceLock<(
        wgpu::ComputePipeline,
        wgpu::ComputePipeline,
        wgpu::BindGroupLayout,
    )>,
}

impl YuvToLinear {
    fn build_variant(
        device: &wgpu::Device,
        working: WorkingFormat,
        uint16_inputs: bool,
    ) -> (
        wgpu::ComputePipeline,
        wgpu::ComputePipeline,
        wgpu::BindGroupLayout,
    ) {
        let label = if uint16_inputs {
            "yuv to linear bt2020 (uint16)"
        } else {
            "yuv to linear bt2020"
        };
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(
                working::shader_source(working, &yuv_to_linear_wgsl(uint16_inputs))
                    .into_owned()
                    .into(),
            ),
        });
        let sample_type = if uint16_inputs {
            wgpu::TextureSampleType::Uint
        } else {
            wgpu::TextureSampleType::Float { filterable: false }
        };
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(label),
            entries: &[
                texture(0),
                texture(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: working::texture_format(working),
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(label),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let entry = |name: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        (entry("main"), entry("reduced"), layout)
    }

    /// Converts frames into pictures of the `working` format. A `Float32` converter keeps the values a display-referred
    /// conversion would clamp to 0..1 (super-whites and super-blacks), so they reach the effects.
    pub fn new(device: &wgpu::Device, working: WorkingFormat) -> Self {
        let (pipeline, reduced, layout) = Self::build_variant(device, working, false);
        let uint_fallback = std::sync::OnceLock::new();
        if !device
            .features()
            .contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM)
        {
            let _ = uint_fallback.set(Self::build_variant(device, working, true));
        }
        Self {
            working,
            pipeline,
            reduced,
            layout,
            uint_fallback,
        }
    }

    pub fn output_texture(
        device: &wgpu::Device,
        info: &FrameInfo,
        working: WorkingFormat,
        extra_usage: wgpu::TextureUsages,
    ) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("linear bt2020"),
            size: wgpu::Extent3d {
                width: info.width,
                height: info.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: working::texture_format(working),
            usage: wgpu::TextureUsages::STORAGE_BINDING | extra_usage,
            view_formats: &[],
        })
    }

    pub fn encode(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        planes: &Planes,
        conv: &Conversion,
        output: &wgpu::Texture,
    ) {
        let size = planes.luma.size();
        self.record(
            device,
            encoder,
            planes,
            conv,
            output,
            1,
            (size.width, size.height),
        );
    }

    pub fn encode_reduced(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        planes: &Planes,
        conv: &Conversion,
        output: &wgpu::Texture,
        factor: u32,
    ) -> Result<(), ColorError> {
        let size = planes.luma.size();
        if factor == 0 || !factor.is_multiple_of(2) {
            return Err(ColorError(format!(
                "a reduction by {factor} is not an even box: 0.1.11's preview reduction is a plain mean only for even \
                 factors"
            )));
        }
        if !size.width.is_multiple_of(factor)
            || !size.height.is_multiple_of(factor)
            || output.width() != size.width / factor
            || output.height() != size.height / factor
        {
            return Err(ColorError(format!(
                "a {}x{} frame reduced by {factor} is not a {}x{} picture",
                size.width,
                size.height,
                output.width(),
                output.height()
            )));
        }
        self.record(
            device,
            encoder,
            planes,
            conv,
            output,
            factor,
            (output.width(), output.height()),
        );
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn record(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        planes: &Planes,
        conv: &Conversion,
        output: &wgpu::Texture,
        factor: u32,
        (width, height): (u32, u32),
    ) {
        let row = |r: [f64; 3]| [r[0] as f32, r[1] as f32, r[2] as f32, 0.0];
        let transfer = match conv.transfer {
            Transfer::Bt709 => 0.0,
            Transfer::Srgb => 1.0,
            _ => 2.0,
        };
        let params: [[f32; 4]; 9] = [
            [
                conv.y_offset as f32,
                conv.y_scale as f32,
                conv.c_offset as f32,
                conv.c_scale as f32,
            ],
            [
                conv.code_max as f32,
                conv.code_shift as f32,
                transfer,
                if conv.chroma == ChromaFilter::Bilinear {
                    1.0
                } else {
                    0.0
                },
            ],
            row(conv.ycbcr_to_rgb[0]),
            row(conv.ycbcr_to_rgb[1]),
            row(conv.ycbcr_to_rgb[2]),
            row(conv.to_bt2020[0]),
            row(conv.to_bt2020[1]),
            row(conv.to_bt2020[2]),
            [
                factor as f32,
                if conv.clamp && self.working == WorkingFormat::Float16 {
                    1.0
                } else {
                    0.0
                },
                0.0,
                0.0,
            ],
        ];
        let bytes: Vec<u8> = params
            .iter()
            .flatten()
            .flat_map(|v| v.to_ne_bytes())
            .collect();
        let uniforms = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("yuv to linear params"),
            contents: &bytes,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let use_uint16 = matches!(planes.luma.format, wgpu::TextureFormat::R16Uint)
            || matches!(planes.chroma.format, wgpu::TextureFormat::Rg16Uint);
        let (layout, pipeline, reduced) = if use_uint16 {
            let (uint_pipeline, uint_reduced, uint_layout) = self
                .uint_fallback
                .get_or_init(|| Self::build_variant(device, self.working, true));
            (uint_layout, uint_pipeline, uint_reduced)
        } else {
            (&self.layout, &self.pipeline, &self.reduced)
        };
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let (luma, chroma) = (planes.luma.view(), planes.chroma.view());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("yuv to linear"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&luma),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&chroma),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&view(output)),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: uniforms.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("yuv to linear"),
            timestamp_writes: None,
        });
        pass.set_pipeline(if factor == 1 { pipeline } else { reduced });
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
    }
}

pub struct LinearToYuv {
    luma: [wgpu::RenderPipeline; 2],
    chroma: [wgpu::RenderPipeline; 2],
    layout: wgpu::BindGroupLayout,
}

pub fn from_linear(transfer: Transfer, l: f64) -> f64 {
    match transfer {
        Transfer::Bt709 => {
            if l < 0.018 {
                4.5 * l
            } else {
                1.099 * l.powf(0.45) - 0.099
            }
        }
        Transfer::Srgb => {
            if l <= 0.0031308 {
                12.92 * l
            } else {
                1.055 * l.powf(1.0 / 2.4) - 0.055
            }
        }
        _ => l,
    }
}

const OUT_SHADER: &str = r#"
struct Params {
    range: vec4<f32>,
    // code_max, code_shift, transfer, max code
    code: vec4<f32>,
    rgb_to_ycbcr0: vec4<f32>,
    rgb_to_ycbcr1: vec4<f32>,
    rgb_to_ycbcr2: vec4<f32>,
    from2020_0: vec4<f32>,
    from2020_1: vec4<f32>,
    from2020_2: vec4<f32>,
    // x: chroma step x (2), y: chroma step y (2 for 4:2:0, 1 for 4:2:2)
    step: vec4<f32>,
}
@group(0) @binding(0) var linear_image: texture_2d<f32>;
@group(0) @binding(1) var<uniform> p: Params;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let c = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(c * 2.0 - 1.0, 0.0, 1.0);
}

fn from_linear(l: f32) -> f32 {
    let t = u32(p.code.z);
    if t == 0u {
        if l < 0.018 { return 4.5 * l; }
        return 1.099 * pow(l, 0.45) - 0.099;
    }
    if t == 1u {
        if l <= 0.0031308 { return 12.92 * l; }
        return 1.055 * pow(l, 1.0 / 2.4) - 0.055;
    }
    return l;
}

fn ycbcr_codes(xy: vec2<i32>) -> vec3<f32> {
    let lin2020 = textureLoad(linear_image, xy, 0).rgb;
    let lin = vec3<f32>(dot(p.from2020_0.xyz, lin2020), dot(p.from2020_1.xyz, lin2020), dot(p.from2020_2.xyz, lin2020));
    let rgb_prime = vec3<f32>(from_linear(lin.x), from_linear(lin.y), from_linear(lin.z));
    let ycc = vec3<f32>(dot(p.rgb_to_ycbcr0.xyz, rgb_prime), dot(p.rgb_to_ycbcr1.xyz, rgb_prime), dot(p.rgb_to_ycbcr2.xyz, rgb_prime));
    let codes = vec3<f32>(p.range.x + p.range.y * ycc.x, p.range.z + p.range.w * ycc.y, p.range.z + p.range.w * ycc.z);
    return clamp(floor(codes + vec3<f32>(0.5)), vec3<f32>(0.0), vec3<f32>(p.code.w));
}

// A code as the word the plane stores (P010: the 10-bit code in the high bits, code << 6).
fn word(code: f32) -> u32 {
    return u32(code) * u32(p.code.y);
}

@fragment
fn luma(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<u32> {
    let c = ycbcr_codes(vec2<i32>(pos.xy));
    return vec4<u32>(word(c.x), 0u, 0u, 1u);
}

@fragment
fn chroma(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<u32> {
    let c = ycbcr_codes(vec2<i32>(pos.xy) * vec2<i32>(p.step.xy));
    return vec4<u32>(word(c.y), word(c.z), 0u, 1u);
}
"#;

impl LinearToYuv {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("linear bt2020 to yuv"),
            source: wgpu::ShaderSource::Wgsl(OUT_SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("linear to yuv"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("linear to yuv"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str, format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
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
                    targets: &[Some(format.into())],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            luma: [
                pipeline("luma", wgpu::TextureFormat::R8Uint),
                pipeline("luma", wgpu::TextureFormat::R16Uint),
            ],
            chroma: [
                pipeline("chroma", wgpu::TextureFormat::Rg8Uint),
                pipeline("chroma", wgpu::TextureFormat::Rg16Uint),
            ],
            layout,
        }
    }

    pub fn encode(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        linear: &wgpu::Texture,
        planes: &Planes,
        format: PixelFormat,
        conv: &Conversion,
    ) {
        let row = |r: [f64; 3]| [r[0] as f32, r[1] as f32, r[2] as f32, 0.0];
        let transfer = match conv.transfer {
            Transfer::Bt709 => 0.0,
            Transfer::Srgb => 1.0,
            _ => 2.0,
        };
        let max_code = 2f64.powi(format.bit_depth() as i32) - 1.0;
        let to_ycbcr = invert(&conv.ycbcr_to_rgb);
        let from2020 = invert(&conv.to_bt2020);
        let chroma_step_y = if format == PixelFormat::P210 {
            1.0
        } else {
            2.0
        };
        let params: [[f32; 4]; 9] = [
            [
                conv.y_offset as f32,
                conv.y_scale as f32,
                conv.c_offset as f32,
                conv.c_scale as f32,
            ],
            [
                conv.code_max as f32,
                conv.code_shift as f32,
                transfer,
                max_code as f32,
            ],
            row(to_ycbcr[0]),
            row(to_ycbcr[1]),
            row(to_ycbcr[2]),
            row(from2020[0]),
            row(from2020[1]),
            row(from2020[2]),
            [2.0, chroma_step_y, 0.0, 0.0],
        ];
        let bytes: Vec<u8> = params
            .iter()
            .flatten()
            .flat_map(|v| v.to_ne_bytes())
            .collect();
        let uniforms = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("linear to yuv params"),
            contents: &bytes,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("linear to yuv"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        &linear.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: uniforms.as_entire_binding(),
                },
            ],
        });
        let which = usize::from(format.bytes_per_sample() == 2);
        for (target, pipeline) in [
            (&planes.luma, &self.luma[which]),
            (&planes.chroma, &self.chroma[which]),
        ] {
            let view = target.view();
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("linear to yuv"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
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
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

pub struct LinearToSrgb8 {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

const SRGB8_SHADER: &str = r#"
struct Params { from2020_0: vec4<f32>, from2020_1: vec4<f32>, from2020_2: vec4<f32> }
@group(0) @binding(0) var linear_image: texture_2d<f32>;
@group(0) @binding(1) var out_image: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(2) var<uniform> p: Params;

fn srgb(l: f32) -> f32 {
    let c = clamp(l, 0.0, 1.0);
    if c <= 0.0031308 { return 12.92 * c; }
    return 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(linear_image);
    if id.x >= size.x || id.y >= size.y { return; }
    let l = textureLoad(linear_image, vec2<i32>(id.xy), 0).rgb;
    let lin = vec3<f32>(dot(p.from2020_0.xyz, l), dot(p.from2020_1.xyz, l), dot(p.from2020_2.xyz, l));
    textureStore(out_image, vec2<i32>(id.xy), vec4<f32>(srgb(lin.x), srgb(lin.y), srgb(lin.z), 1.0));
}
"#;

impl LinearToSrgb8 {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("linear bt2020 to srgb8"),
            source: wgpu::ShaderSource::Wgsl(SRGB8_SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("linear to srgb8"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("linear to srgb8"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("linear to srgb8"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self { pipeline, layout }
    }

    pub fn output_texture(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("srgb8"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    }

    pub fn encode(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        linear: &wgpu::Texture,
        output: &wgpu::Texture,
    ) {
        let from2020 = invert(&mul(&invert(&rgb_to_xyz(BT2020)), &rgb_to_xyz(BT709)));
        let row = |r: [f64; 3]| [r[0] as f32, r[1] as f32, r[2] as f32, 0.0];
        let params = [row(from2020[0]), row(from2020[1]), row(from2020[2])];
        let bytes: Vec<u8> = params
            .iter()
            .flatten()
            .flat_map(|v| v.to_ne_bytes())
            .collect();
        let uniforms = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("linear to srgb8 params"),
            contents: &bytes,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("linear to srgb8"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        &linear.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(
                        &output.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: uniforms.as_entire_binding(),
                },
            ],
        });
        let size = linear.size();
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("linear to srgb8"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups(size.width.div_ceil(8), size.height.div_ceil(8), 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bt709_limited() -> ColorInfo {
        ColorInfo {
            primaries: Primaries::Bt709,
            transfer: Transfer::Bt709,
            matrix: Matrix::Bt709,
            range: Range::Limited,
        }
    }

    #[test]
    fn unpack_unorm16_matches_16bit_unorm_within_one_lsb() {
        let one_lsb = 1.0f64 / 65535.0;
        for u in 0u16..=u16::MAX {
            let unpacked = f64::from(unpack_unorm16(u));
            let expected = f64::from(u) / 65535.0;
            assert!(
                (unpacked - expected).abs() <= one_lsb,
                "u={u} unpacked={unpacked} expected={expected}"
            );
            let recovered = (unpacked * 65535.0 + 0.5).floor() as u16;
            assert_eq!(recovered, u, "exact code recovery failed for u={u}");
        }
    }

    #[test]
    fn yuv_to_linear_wgsl_float_and_uint16_shaders_parse_on_cpu() {
        for uint16_inputs in [false, true] {
            let src = yuv_to_linear_wgsl(uint16_inputs);
            wgpu::naga::front::wgsl::parse_str(&src)
                .unwrap_or_else(|e| panic!("WGSL parse failed (uint16={uint16_inputs}): {e:?}"));
        }
    }

    #[test]
    fn limited_range_black_and_white_land_on_zero_and_one() {
        let conv = Conversion::for_frame(PixelFormat::P010, bt709_limited()).unwrap();
        let black = reference_pixel(&conv, 64 << 6, 512 << 6, 512 << 6);
        let white = reference_pixel(&conv, 940 << 6, 512 << 6, 512 << 6);
        for c in 0..3 {
            assert!(black[c].abs() < 1e-12, "{black:?}");
            assert!((white[c] - 1.0).abs() < 1e-9, "{white:?}");
        }
    }

    #[test]
    fn bt709_to_bt2020_matches_bt2087() {
        let conv = Conversion::for_frame(PixelFormat::Nv12, bt709_limited()).unwrap();
        let expected = [
            [0.6274, 0.3293, 0.0433],
            [0.0691, 0.9195, 0.0114],
            [0.0164, 0.0880, 0.8956],
        ];
        for i in 0..3 {
            for j in 0..3 {
                assert!(
                    (conv.to_bt2020[i][j] - expected[i][j]).abs() < 5e-4,
                    "{:?}",
                    conv.to_bt2020
                );
            }
        }
    }

    #[test]
    fn display_referred_shows_an_untagged_stream_as_bt709_and_refuses_what_chrome_converts() {
        let tagged = Conversion::display_referred(PixelFormat::Nv12, bt709_limited()).unwrap();
        let mut untagged = bt709_limited();
        untagged.transfer = Transfer::Unspecified;
        untagged.primaries = Primaries::Unspecified;
        untagged.matrix = Matrix::Unspecified;
        untagged.range = Range::Unspecified;
        let untagged = Conversion::display_referred(PixelFormat::Nv12, untagged).unwrap();
        assert_eq!(
            reference_pixel(&tagged, 180, 60, 200),
            reference_pixel(&untagged, 180, 60, 200)
        );
        for (transfer, primaries) in [
            (Transfer::Pq, Primaries::Bt709),
            (Transfer::Hlg, Primaries::Bt709),
            (Transfer::Linear, Primaries::Bt709),
            (Transfer::Bt709, Primaries::Bt2020),
            (Transfer::Bt709, Primaries::DisplayP3),
        ] {
            let mut color = bt709_limited();
            (color.transfer, color.primaries) = (transfer, primaries);
            assert!(Conversion::display_referred(PixelFormat::Nv12, color).is_err());
        }
        let mut color = bt709_limited();
        color.matrix = Matrix::Other(99);
        assert!(Conversion::display_referred(PixelFormat::Nv12, color).is_err());
    }

    #[test]
    fn an_unspecified_range_is_refused_not_guessed() {
        let mut color = bt709_limited();
        color.range = Range::Unspecified;
        assert!(Conversion::for_frame(PixelFormat::Nv12, color).is_err());
        let mut color = bt709_limited();
        color.transfer = Transfer::Pq;
        assert!(Conversion::for_frame(PixelFormat::Nv12, color).is_err());
    }

    #[test]
    fn p210_422_roundtrip_preserves_chroma() {
        let Ok(gpu) = crate::device::Gpu::new(false) else {
            return;
        };
        let importer = crate::interop::Importer::new(&gpu).unwrap();
        let yuv_to_lin = YuvToLinear::new(&gpu.device, WorkingFormat::Float16);
        let lin_to_yuv = LinearToYuv::new(&gpu.device);

        let (w, h) = (4u32, 2u32);
        let info = FrameInfo {
            pts: 0,
            time_base: editor_types::Rational::new(1, 30).unwrap(),
            width: w,
            height: h,
            format: PixelFormat::P210,
            color: bt709_limited(),
        };
        let conv = Conversion::for_frame(PixelFormat::P210, info.color).unwrap();
        let y_word = (500u16 << 6).to_le_bytes();
        let row0_cb = (300u16 << 6).to_le_bytes();
        let row0_cr = (700u16 << 6).to_le_bytes();
        let row1_cb = (760u16 << 6).to_le_bytes();
        let row1_cr = (260u16 << 6).to_le_bytes();
        let luma_in: Vec<u8> = std::iter::repeat_n(y_word, (w * h) as usize)
            .flatten()
            .collect();
        let mut chroma_in = Vec::with_capacity((w * h * 2) as usize);
        for _ in 0..(w / 2) {
            chroma_in.extend_from_slice(&row0_cb);
            chroma_in.extend_from_slice(&row0_cr);
        }
        for _ in 0..(w / 2) {
            chroma_in.extend_from_slice(&row1_cb);
            chroma_in.extend_from_slice(&row1_cr);
        }
        let lease = importer
            .upload(&gpu.device, &gpu.queue, &[luma_in, chroma_in], info)
            .unwrap();
        let linear = YuvToLinear::output_texture(
            &gpu.device,
            &info,
            WorkingFormat::Float16,
            wgpu::TextureUsages::TEXTURE_BINDING,
        );

        let out_luma = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("p210 out luma"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R16Uint,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let out_chroma = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("p210 out chroma"),
            size: wgpu::Extent3d {
                width: w / 2,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rg16Uint,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let out_planes = crate::interop::Planes {
            luma: crate::interop::Plane::whole(out_luma.clone()),
            chroma: crate::interop::Plane::whole(out_chroma.clone()),
        };

        let bytes_per_row = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("p210 chroma readback"),
            size: (bytes_per_row * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        yuv_to_lin.encode(&gpu.device, &mut enc, &lease.planes, &conv, &linear);
        lin_to_yuv.encode(
            &gpu.device,
            &mut enc,
            &linear,
            &out_planes,
            PixelFormat::P210,
            &conv,
        );
        enc.copy_texture_to_buffer(
            out_chroma.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(h),
                },
            },
            out_chroma.size(),
        );
        gpu.queue.submit([enc.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        readback.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let mapped = readback.slice(..).get_mapped_range().unwrap();
        let row0_out_cb = u16::from_le_bytes([mapped[0], mapped[1]]) >> 6;
        let row0_out_cr = u16::from_le_bytes([mapped[2], mapped[3]]) >> 6;
        let r1 = bytes_per_row as usize;
        let row1_out_cb = u16::from_le_bytes([mapped[r1], mapped[r1 + 1]]) >> 6;
        let row1_out_cr = u16::from_le_bytes([mapped[r1 + 2], mapped[r1 + 3]]) >> 6;
        drop(mapped);
        readback.unmap();
        lease.retire(&gpu.queue);

        assert!(
            (row0_out_cb as i32 - 300).abs() <= 2,
            "row0 Cb={row0_out_cb}"
        );
        assert!(
            (row0_out_cr as i32 - 700).abs() <= 2,
            "row0 Cr={row0_out_cr}"
        );
        assert!(
            (row1_out_cb as i32 - 760).abs() <= 2,
            "row1 Cb={row1_out_cb}"
        );
        assert!(
            (row1_out_cr as i32 - 260).abs() <= 2,
            "row1 Cr={row1_out_cr}"
        );
    }
}
