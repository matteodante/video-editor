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
    /// Lower half holds a grayscale matte. Preserve luma across colour conversion and the chroma seam.
    pub stacked_alpha: bool,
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
            stacked_alpha: false,
        })
    }

    pub fn with_chroma(mut self, chroma: ChromaFilter) -> Self {
        self.chroma = chroma;
        self
    }

    pub fn display_referred(format: PixelFormat, mut color: ColorInfo) -> Result<Self, ColorError> {
        if matches!(color.transfer, Transfer::Pq | Transfer::Hlg) {
            return Self::hdr_for_sdr_display(format, color);
        }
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

    /// A PQ or HLG stream shown on the SDR display (`crate::hdr::hdr_to_sdr`): the BT.2390 tone map of its light,
    /// converted to BT.709 and sRGB-encoded, the same display-referred code values as any SDR picture.
    fn hdr_for_sdr_display(format: PixelFormat, mut color: ColorInfo) -> Result<Self, ColorError> {
        let transfer = color.transfer;
        let source = match color.primaries {
            Primaries::Bt2020 | Primaries::Unspecified => BT2020,
            Primaries::Bt709 => BT709,
            Primaries::DisplayP3 => P3_D65,
            other => return Err(ColorError(format!("primaries {other:?} are not handled"))),
        };
        if color.range == Range::Unspecified {
            color.range = Range::Limited;
        }
        if color.matrix == Matrix::Unspecified {
            color.matrix = Matrix::Bt2020Ncl;
        }
        (color.transfer, color.primaries) = (Transfer::Linear, Primaries::Bt709);
        let mut conv = Self::for_frame(format, color)?.with_chroma(ChromaFilter::Bilinear);
        conv.transfer = transfer;
        conv.to_bt2020 = mul(&invert(&rgb_to_xyz(BT709)), &rgb_to_xyz(source));
        conv.clamp = true;
        Ok(conv)
    }

    /// The stream's own R'G'B' code values, its YCbCr matrix and range undone and nothing else: transfer and primaries
    /// stay as the stream has them, for a colour-managed project's input transform to read. Unspecified tags read as
    /// limited range and the matrix of the stream's primaries.
    pub fn source_codes(format: PixelFormat, mut color: ColorInfo) -> Result<Self, ColorError> {
        if color.range == Range::Unspecified {
            color.range = Range::Limited;
        }
        if color.matrix == Matrix::Unspecified {
            color.matrix = if color.primaries == Primaries::Bt2020
                || matches!(color.transfer, Transfer::Pq | Transfer::Hlg)
            {
                Matrix::Bt2020Ncl
            } else {
                Matrix::Bt709
            };
        }
        (color.transfer, color.primaries) = (Transfer::Linear, Primaries::Bt709);
        let mut conv = Self::for_frame(format, color)?.with_chroma(ChromaFilter::Bilinear);
        conv.to_bt2020 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        Ok(conv)
    }
}

type Chromaticities = [[f64; 2]; 4];
const D65: [f64; 2] = [0.3127, 0.3290];
const BT709: Chromaticities = [[0.640, 0.330], [0.300, 0.600], [0.150, 0.060], D65];
const BT2020: Chromaticities = [[0.708, 0.292], [0.170, 0.797], [0.131, 0.046], D65];
const P3_D65: Chromaticities = [[0.680, 0.320], [0.265, 0.690], [0.150, 0.060], D65];

/// Linear BT.2020 to linear BT.709 (both D65).
pub fn bt2020_to_bt709() -> [[f64; 3]; 3] {
    mul(&invert(&rgb_to_xyz(BT709)), &rgb_to_xyz(BT2020))
}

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
    if matches!(conv.transfer, Transfer::Pq | Transfer::Hlg) {
        return crate::hdr::hdr_to_sdr(rgb_prime, conv.transfer == Transfer::Hlg, conv.to_bt2020);
    }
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
    let y = (to_code(yv) - p.range.x) / p.range.y;
    if p.extra.z > 0.5 && id.y >= lsize.y / 2u { return vec3<f32>(y); }
    var cc: vec2<f32>;
    if p.code.w < 0.5 {
        let cv = load_chroma(vec2<i32>(i32(id.x / 2u), i32(id.y / sub_y)));
        cc = vec2<f32>(to_code(cv.x), to_code(cv.y));
    } else {
        // Horizontally always 2:1 (chroma i sits at luma 2i + 0.5). Vertically 2:1 for 4:2:0 or 1:1 for 4:2:2.
        let last_y = select(i32(csize.y) - 1, max(i32(csize.y / 2u) - 1, 0), p.extra.z > 0.5);
        let last = vec2<i32>(i32(csize.x) - 1, last_y);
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

/// The line of `SHADER_BODY` the HDR variant replaces: PQ and HLG streams (transfer 3 and 4) go through
/// `crate::hdr::hdr_to_sdr` with the gamut rows as its BT.2020 to BT.709 matrix. The SDR shader stays as it was.
const GAMUT_LINE: &str =
    "let out = vec3<f32>(dot(p.gamut0.xyz, lin), dot(p.gamut1.xyz, lin), dot(p.gamut2.xyz, lin));";
const HDR_LINE: &str =
    "let out = hdr_to_sdr(rgb_prime, p.code.z > 3.5, p.gamut0.xyz, p.gamut1.xyz, p.gamut2.xyz);";

fn yuv_to_linear_wgsl(uint16_inputs: bool, hdr: bool) -> String {
    let inputs = if uint16_inputs {
        SHADER_UINT16_INPUTS
    } else {
        SHADER_FLOAT_INPUTS
    };
    if hdr {
        let body = SHADER_BODY.replace(GAMUT_LINE, HDR_LINE);
        format!("{inputs}\n{}\n{body}", crate::hdr::HDR_WGSL)
    } else {
        format!("{inputs}\n{SHADER_BODY}")
    }
}

type Variant = (
    wgpu::ComputePipeline,
    wgpu::ComputePipeline,
    wgpu::BindGroupLayout,
);

pub struct YuvToLinear {
    working: WorkingFormat,
    pipeline: wgpu::ComputePipeline,
    reduced: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    uint_fallback: std::sync::OnceLock<Variant>,
    /// The PQ and HLG variants, float and uint16 inputs, built on the first HDR stream.
    hdr: [std::sync::OnceLock<Variant>; 2],
}

impl YuvToLinear {
    fn build_variant(
        device: &wgpu::Device,
        working: WorkingFormat,
        uint16_inputs: bool,
        hdr: bool,
    ) -> Variant {
        let label = match (uint16_inputs, hdr) {
            (false, false) => "yuv to linear bt2020",
            (true, false) => "yuv to linear bt2020 (uint16)",
            (false, true) => "yuv hdr to sdr display",
            (true, true) => "yuv hdr to sdr display (uint16)",
        };
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(
                working::shader_source(working, &yuv_to_linear_wgsl(uint16_inputs, hdr))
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
        let (pipeline, reduced, layout) = Self::build_variant(device, working, false, false);
        let uint_fallback = std::sync::OnceLock::new();
        if !device
            .features()
            .contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM)
        {
            let _ = uint_fallback.set(Self::build_variant(device, working, true, false));
        }
        Self {
            working,
            pipeline,
            reduced,
            layout,
            uint_fallback,
            hdr: Default::default(),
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
            Transfer::Pq => 3.0,
            Transfer::Hlg => 4.0,
            _ => 2.0,
        };
        let hdr = matches!(conv.transfer, Transfer::Pq | Transfer::Hlg);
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
                if conv.stacked_alpha { 1.0 } else { 0.0 },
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
        let (layout, pipeline, reduced) = if hdr {
            let (hdr_pipeline, hdr_reduced, hdr_layout) = self.hdr[usize::from(use_uint16)]
                .get_or_init(|| Self::build_variant(device, self.working, use_uint16, true));
            (hdr_layout, hdr_pipeline, hdr_reduced)
        } else if use_uint16 {
            let (uint_pipeline, uint_reduced, uint_layout) = self
                .uint_fallback
                .get_or_init(|| Self::build_variant(device, self.working, true, false));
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
    return vec3<f32>(p.range.x + p.range.y * ycc.x, p.range.z + p.range.w * ycc.y, p.range.z + p.range.w * ycc.z);
}

// A code as the word the plane stores (P010: the 10-bit code in the high bits, code << 6).
fn word(code: f32) -> u32 {
    return u32(clamp(floor(code + 0.5), 0.0, p.code.w)) * u32(p.code.y);
}

@fragment
fn luma(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<u32> {
    let c = ycbcr_codes(vec2<i32>(pos.xy));
    return vec4<u32>(word(c.x), 0u, 0u, 1u);
}

@fragment
fn chroma(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<u32> {
    let xy = vec2<i32>(pos.xy) * vec2<i32>(p.step.xy);
    var c = ycbcr_codes(xy).yz;
    // Left-sited 4:2:0 samples lie between rows. Average before quantisation, keeping a lone last row.
    if p.step.y > 1.0 && xy.y + 1 < i32(textureDimensions(linear_image).y) {
        c = 0.5 * (c + ycbcr_codes(xy + vec2<i32>(0, 1)).yz);
    }
    return vec4<u32>(word(c.x), word(c.y), 0u, 1u);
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

/// How a LUT's input axis is laid out (the GPU side of `editor_color::Shaper`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LutShaper {
    /// Input in [0, 1], evenly spaced.
    Identity,
    /// Input in `[min, max]`, evenly spaced (preserves SDR headroom/footroom in float32).
    Linear { min: f32, max: f32 },
    /// Scene-linear input from 0 to about `2^max`, laid out by `log2(x + 2^min)`.
    Log2 { min: f32, max: f32 },
}

/// A colour transform baked into a 3D LUT (`editor_color::Processor::bake`), on the GPU as an `Rgba32Float` volume.
pub struct Lut3dTexture {
    view: wgpu::TextureView,
    size: u32,
    shaper: LutShaper,
}

impl Lut3dTexture {
    /// `rgb[r + g * size + b * size * size]` is the output at lattice point `(r, g, b)`.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: u32,
        shaper: LutShaper,
        rgb: &[[f32; 3]],
    ) -> Result<Self, ColorError> {
        let n = size as usize;
        if size < 2 || rgb.len() != n * n * n {
            return Err(ColorError(format!(
                "a {size}³ LUT needs {} entries, not {}",
                n * n * n,
                rgb.len()
            )));
        }
        let extent = wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: size,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("colour lut"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let bytes: Vec<u8> = rgb
            .iter()
            .flat_map(|c| [c[0], c[1], c[2], 1.0])
            .flat_map(f32::to_le_bytes)
            .collect();
        queue.write_texture(
            texture.as_image_copy(),
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size * 16),
                rows_per_image: Some(size),
            },
            extent,
        );
        Ok(Self {
            view: texture.create_view(&Default::default()),
            size,
            shaper,
        })
    }
}

const LUT_SHADER: &str = r#"
struct Params {
    // x: shaper (0 identity/linear, 1 log2), y: min, z: max, w: lattice size
    shaper: vec4<f32>,
}
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var lut: texture_3d<f32>;
@group(0) @binding(2) var<uniform> p: Params;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let c = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(c * 2.0 - 1.0, 0.0, 1.0);
}

fn shape(x: f32) -> f32 {
    if p.shaper.x < 0.5 { return clamp((x - p.shaper.y) / (p.shaper.z - p.shaper.y), 0.0, 1.0); }
    let lo = p.shaper.y;
    return clamp((log2(max(x, 0.0) + exp2(lo)) - lo) / (p.shaper.z - lo), 0.0, 1.0);
}

fn at(i: vec3<i32>) -> vec3<f32> {
    return textureLoad(lut, i, 0).rgb;
}

// Tetrahedral interpolation, as `editor_color::Lut3d::sample` computes it.
fn lookup(c: vec3<f32>) -> vec3<f32> {
    let last = p.shaper.w - 1.0;
    let pos = vec3<f32>(shape(c.r), shape(c.g), shape(c.b)) * last;
    let cell = min(floor(pos), vec3<f32>(last - 1.0));
    let f = pos - cell;
    let i0 = vec3<i32>(cell);
    var w: vec4<f32>;
    var o1: vec3<i32>;
    var o2: vec3<i32>;
    if f.r > f.g {
        if f.g > f.b {
            w = vec4<f32>(1.0 - f.r, f.r - f.g, f.g - f.b, f.b); o1 = vec3<i32>(1, 0, 0); o2 = vec3<i32>(1, 1, 0);
        } else if f.r > f.b {
            w = vec4<f32>(1.0 - f.r, f.r - f.b, f.b - f.g, f.g); o1 = vec3<i32>(1, 0, 0); o2 = vec3<i32>(1, 0, 1);
        } else {
            w = vec4<f32>(1.0 - f.b, f.b - f.r, f.r - f.g, f.g); o1 = vec3<i32>(0, 0, 1); o2 = vec3<i32>(1, 0, 1);
        }
    } else if f.b > f.g {
        w = vec4<f32>(1.0 - f.b, f.b - f.g, f.g - f.r, f.r); o1 = vec3<i32>(0, 0, 1); o2 = vec3<i32>(0, 1, 1);
    } else if f.b > f.r {
        w = vec4<f32>(1.0 - f.g, f.g - f.b, f.b - f.r, f.r); o1 = vec3<i32>(0, 1, 0); o2 = vec3<i32>(0, 1, 1);
    } else {
        w = vec4<f32>(1.0 - f.g, f.g - f.r, f.r - f.b, f.b); o1 = vec3<i32>(0, 1, 0); o2 = vec3<i32>(1, 1, 0);
    }
    return w.x * at(i0) + w.y * at(i0 + o1) + w.z * at(i0 + o2) + w.w * at(i0 + vec3<i32>(1));
}

// Pictures hold straight colour: the transform reads it as it is and keeps the alpha.
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let c = textureLoad(src, vec2<i32>(pos.xy), 0);
    return vec4<f32>(lookup(c.rgb), c.a);
}
"#;

/// Renders a picture through a [`Lut3dTexture`] into a texture of the same size (any float render format).
pub struct Lut3dPass {
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    module: wgpu::ShaderModule,
    pipelines: std::sync::Mutex<Vec<(wgpu::TextureFormat, wgpu::RenderPipeline)>>,
}

impl Lut3dPass {
    pub fn new(device: &wgpu::Device) -> Self {
        let texture = |binding, view_dimension| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("colour lut"),
            entries: &[
                texture(0, wgpu::TextureViewDimension::D2),
                texture(1, wgpu::TextureViewDimension::D3),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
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
            label: Some("colour lut"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("colour lut"),
            source: wgpu::ShaderSource::Wgsl(LUT_SHADER.into()),
        });
        Self {
            layout,
            pipeline_layout,
            module,
            pipelines: std::sync::Mutex::new(Vec::new()),
        }
    }

    fn pipeline(&self, device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
        let mut pipelines = self.pipelines.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, p)) = pipelines.iter().find(|(f, _)| *f == format) {
            return p.clone();
        }
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("colour lut"),
            layout: Some(&self.pipeline_layout),
            vertex: wgpu::VertexState {
                module: &self.module,
                entry_point: Some("vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &self.module,
                entry_point: Some("fs"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        pipelines.push((format, pipeline.clone()));
        pipeline
    }

    pub fn encode(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        src: &wgpu::TextureView,
        dst: &wgpu::Texture,
        lut: &Lut3dTexture,
    ) {
        let (kind, lo, hi) = match lut.shaper {
            LutShaper::Identity => (0.0, 0.0, 1.0),
            LutShaper::Linear { min, max } => (0.0, min, max),
            LutShaper::Log2 { min, max } => (1.0, min, max),
        };
        let params = [kind, lo, hi, lut.size as f32];
        let bytes: Vec<u8> = params.iter().flat_map(|v| v.to_ne_bytes()).collect();
        let uniforms = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("colour lut params"),
            contents: &bytes,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("colour lut"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(src),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&lut.view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: uniforms.as_entire_binding(),
                },
            ],
        });
        let pipeline = self.pipeline(device, dst.format());
        let view = dst.create_view(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("colour lut"),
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
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..3, 0..1);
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
            for hdr in [false, true] {
                let src = yuv_to_linear_wgsl(uint16_inputs, hdr);
                wgpu::naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| {
                    panic!("WGSL parse failed (uint16={uint16_inputs}, hdr={hdr}): {e:?}")
                });
            }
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
    fn display_referred_shows_an_untagged_stream_as_bt709_and_refuses_what_it_cannot_show() {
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
            (Transfer::Pq, Primaries::Other(99)),
            (Transfer::Hlg, Primaries::Other(99)),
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
        assert_chroma_rows(PixelFormat::P210, &[[300, 700], [760, 260], [400, 600]]);
    }

    #[test]
    fn left_sited_420_averages_row_pairs_and_preserves_an_unpaired_last_row() {
        assert_chroma_rows(PixelFormat::P010, &[[530, 480], [400, 600]]);
        assert_chroma_rows(PixelFormat::Nv12, &[[133, 120], [100, 150]]);
    }

    fn assert_chroma_rows(format: PixelFormat, expected: &[[u16; 2]]) {
        let gpu = crate::device::Gpu::new(true).expect("the GPU");
        let importer = crate::interop::Importer::new(&gpu).unwrap();
        let yuv_to_lin = YuvToLinear::new(&gpu.device, WorkingFormat::Float16);
        let lin_to_yuv = LinearToYuv::new(&gpu.device);

        // P210 input gives the two adjacent rows independent, sharply different chroma.
        let (w, h) = (3u32, 3u32);
        let info = FrameInfo {
            pts: 0,
            time_base: editor_types::Rational::new(1, 30).unwrap(),
            width: w,
            height: h,
            format: PixelFormat::P210,
            color: bt709_limited(),
        };
        let conv = Conversion::for_frame(PixelFormat::P210, info.color).unwrap();
        let word = |code: u16| (code << 6).to_le_bytes();
        let luma_in = word(500).repeat((w * h) as usize);
        let chroma_in = [[300, 700], [760, 260], [400, 600]]
            .into_iter()
            .flat_map(|row| row.repeat(w.div_ceil(2) as usize))
            .flat_map(word)
            .collect();
        let lease = importer
            .upload(&gpu.device, &gpu.queue, &[luma_in, chroma_in], info)
            .unwrap();
        let linear = YuvToLinear::output_texture(
            &gpu.device,
            &info,
            WorkingFormat::Float16,
            wgpu::TextureUsages::TEXTURE_BINDING,
        );

        let plane = |width, height, format| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("chroma edge test"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        };
        use wgpu::TextureFormat as F;
        let (luma, chroma) = match format {
            PixelFormat::Nv12 => (F::R8Uint, F::Rg8Uint),
            PixelFormat::P010 | PixelFormat::P210 => (F::R16Uint, F::Rg16Uint),
        };
        let rows = format.chroma_height(h);
        assert_eq!(rows as usize, expected.len());
        let out_chroma = plane(w.div_ceil(2), rows, chroma);
        let out_planes = crate::interop::Planes {
            luma: crate::interop::Plane::whole(plane(w, h, luma)),
            chroma: crate::interop::Plane::whole(out_chroma.clone()),
        };

        let bytes_per_row = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("chroma readback"),
            size: (bytes_per_row * rows) as u64,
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
            format,
            &Conversion::for_frame(format, info.color).unwrap(),
        );
        enc.copy_texture_to_buffer(
            out_chroma.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(rows),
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
        let bytes = format.bytes_per_sample() as usize;
        let tolerance = if format == PixelFormat::Nv12 { 1 } else { 2 };
        for (y, target) in expected.iter().enumerate() {
            for x in 0..w.div_ceil(2) as usize {
                for (i, &want) in target.iter().enumerate() {
                    let idx = y * bytes_per_row as usize + (2 * x + i) * bytes;
                    let got = if bytes == 1 {
                        u16::from(mapped[idx])
                    } else {
                        u16::from_le_bytes([mapped[idx], mapped[idx + 1]]) >> 6
                    };
                    assert!(
                        got.abs_diff(want) <= tolerance,
                        "{format:?} ({x},{y}) channel {i}: got {got}, expected {want}"
                    );
                }
            }
        }
        drop(mapped);
        readback.unmap();
        lease.retire(&gpu.queue);
    }

    #[test]
    fn the_hdr_variant_replaces_only_the_gamut_line() {
        assert_eq!(SHADER_BODY.matches(GAMUT_LINE).count(), 1);
        let sdr = yuv_to_linear_wgsl(false, false);
        let hdr = yuv_to_linear_wgsl(false, true);
        assert!(!sdr.contains("hdr_to_sdr"));
        assert!(hdr.contains(HDR_LINE) && !hdr.contains(GAMUT_LINE));
        assert_eq!(sdr, format!("{SHADER_FLOAT_INPUTS}\n{SHADER_BODY}"));
    }

    fn pq_bt2020() -> ColorInfo {
        ColorInfo {
            primaries: Primaries::Bt2020,
            transfer: Transfer::Pq,
            matrix: Matrix::Bt2020Ncl,
            range: Range::Limited,
        }
    }

    #[test]
    fn source_codes_keep_the_signal_and_refuse_nothing_they_can_read() {
        for transfer in [
            Transfer::Pq,
            Transfer::Hlg,
            Transfer::Bt709,
            Transfer::Linear,
        ] {
            let mut color = pq_bt2020();
            color.transfer = transfer;
            let conv = Conversion::source_codes(PixelFormat::P010, color).unwrap();
            let white = reference_pixel(&conv, 940 << 6, 512 << 6, 512 << 6);
            let black = reference_pixel(&conv, 64 << 6, 512 << 6, 512 << 6);
            assert!(
                white.iter().all(|c| (c - 1.0).abs() < 1e-12),
                "{transfer:?} {white:?}"
            );
            assert!(
                black.iter().all(|c| c.abs() < 1e-12),
                "{transfer:?} {black:?}"
            );
        }
        let mut untagged = pq_bt2020();
        untagged.matrix = Matrix::Unspecified;
        untagged.range = Range::Unspecified;
        let a = Conversion::source_codes(PixelFormat::P010, untagged).unwrap();
        let b = Conversion::source_codes(PixelFormat::P010, pq_bt2020()).unwrap();
        assert_eq!(
            reference_pixel(&a, 500 << 6, 300 << 6, 700 << 6),
            reference_pixel(&b, 500 << 6, 300 << 6, 700 << 6)
        );
    }

    #[test]
    fn a_pq_stream_shows_tone_mapped_on_the_sdr_display() {
        let conv = Conversion::display_referred(PixelFormat::P010, pq_bt2020()).unwrap();
        let peak = (64.0 + 876.0 * crate::hdr::pq_inverse_eotf(0.1)).round() as u16;
        let white = reference_pixel(&conv, peak << 6, 512 << 6, 512 << 6);
        assert!(white.iter().all(|c| (c - 1.0).abs() < 2e-3), "{white:?}");
        let hlg = ColorInfo {
            transfer: Transfer::Hlg,
            ..pq_bt2020()
        };
        let conv = Conversion::display_referred(PixelFormat::P010, hlg).unwrap();
        let grey = reference_pixel(&conv, (64 + 657) << 6, 512 << 6, 512 << 6);
        assert!(grey[0] > 0.85 && grey[0] < 0.95, "75% HLG {grey:?}");
    }

    /// Decodes a 10-bit frame with `conv` on the GPU into an `Rgba32Float` picture and reads it back.
    fn decode_on_gpu(
        gpu: &crate::device::Gpu,
        conv: &Conversion,
        color: ColorInfo,
        words: &[(u16, u16, u16)],
    ) -> Vec<[f32; 4]> {
        let importer = crate::interop::Importer::new(gpu).unwrap();
        let yuv = YuvToLinear::new(&gpu.device, WorkingFormat::Float32);
        // Four luma columns and two equal chroma samples per colour, read at column 1: bilinear chroma there mixes
        // two equal samples, so each read pixel is the colour its words give.
        let (w, h) = (words.len() as u32 * 4, 2u32);
        let info = FrameInfo {
            pts: 0,
            time_base: editor_types::Rational::new(1, 30).unwrap(),
            width: w,
            height: h,
            format: PixelFormat::P010,
            color,
        };
        let mut luma = Vec::new();
        for _ in 0..h {
            for (y, _, _) in words {
                for _ in 0..4 {
                    luma.extend_from_slice(&(y << 6).to_le_bytes());
                }
            }
        }
        let mut chroma = Vec::new();
        for (_, cb, cr) in words {
            for _ in 0..2 {
                chroma.extend_from_slice(&(cb << 6).to_le_bytes());
                chroma.extend_from_slice(&(cr << 6).to_le_bytes());
            }
        }
        let lease = importer
            .upload(&gpu.device, &gpu.queue, &[luma, chroma], info)
            .unwrap();
        let out = YuvToLinear::output_texture(
            &gpu.device,
            &info,
            WorkingFormat::Float32,
            wgpu::TextureUsages::COPY_SRC,
        );
        let bytes_per_row = (w * 16).div_ceil(256) * 256;
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("decode readback"),
            size: u64::from(bytes_per_row * h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        yuv.encode(&gpu.device, &mut enc, &lease.planes, conv, &out);
        enc.copy_texture_to_buffer(
            out.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(h),
                },
            },
            out.size(),
        );
        gpu.queue.submit([enc.finish()]);
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, |r| r.unwrap());
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        let mapped = readback.slice(..).get_mapped_range().unwrap();
        let px = (0..words.len())
            .map(|i| {
                let o = (i * 4 + 1) * 16;
                [0, 1, 2, 3].map(|k| {
                    f32::from_le_bytes(mapped[o + k * 4..o + k * 4 + 4].try_into().unwrap())
                })
            })
            .collect();
        drop(mapped);
        lease.retire(&gpu.queue);
        px
    }

    #[test]
    fn the_gpu_renders_pq_and_hlg_for_the_sdr_display_as_the_f64_reference_does() {
        let gpu = crate::device::Gpu::new(true).expect("the GPU");
        let words: Vec<(u16, u16, u16)> = (0..24)
            .map(|i| {
                (
                    64 + i * 38,
                    512 + (i % 5) * 40 - 80,
                    512 + (i % 7) * 30 - 90,
                )
            })
            .collect();
        for transfer in [Transfer::Pq, Transfer::Hlg] {
            let color = ColorInfo {
                transfer,
                ..pq_bt2020()
            };
            let conv = Conversion::display_referred(PixelFormat::P010, color).unwrap();
            let px = decode_on_gpu(&gpu, &conv, color, &words);
            let mut worst: f64 = 0.0;
            for (p, (y, cb, cr)) in px.iter().zip(&words) {
                let r = reference_pixel(&conv, y << 6, cb << 6, cr << 6);
                for k in 0..3 {
                    worst = worst.max((f64::from(p[k]) - r[k]).abs());
                }
            }
            assert!(worst < 1e-4, "{transfer:?}: worst error {worst}");
            let codes = Conversion::source_codes(PixelFormat::P010, color).unwrap();
            let px = decode_on_gpu(&gpu, &codes, color, &words);
            for (p, (y, cb, cr)) in px.iter().zip(&words) {
                let r = reference_pixel(&codes, y << 6, cb << 6, cr << 6);
                for k in 0..3 {
                    assert!(
                        (f64::from(p[k]) - r[k]).abs() < 1e-5,
                        "{transfer:?} codes {p:?} against {r:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_lut_pass_interpolates_a_linear_lattice_exactly() {
        let gpu = crate::device::Gpu::new(true).expect("the GPU");
        let pass = Lut3dPass::new(&gpu.device);
        for (shaper, values) in [
            (LutShaper::Identity, [0.0f32, 0.25, 0.5, 0.75, 1.0, 0.1]),
            (
                LutShaper::Linear {
                    min: -0.1,
                    max: 1.1,
                },
                [-0.08f32, 0.0, 0.5, 1.0, 1.08, 0.2],
            ),
            (
                LutShaper::Log2 {
                    min: -8.0,
                    max: 4.0,
                },
                [0.01f32, 0.18, 1.0, 4.0, 12.0, 0.5],
            ),
        ] {
            // Each lattice point holds its own position along the shaped axes, a function tetrahedral interpolation
            // reproduces exactly: the pass must return each input where its shaper places it.
            let n = 9usize;
            let mut rgb = Vec::new();
            for b in 0..n {
                for g in 0..n {
                    for r in 0..n {
                        rgb.push([r, g, b].map(|i| i as f32 / (n - 1) as f32));
                    }
                }
            }
            let shape = |x: f32| match shaper {
                LutShaper::Identity => x.clamp(0.0, 1.0),
                LutShaper::Linear { min, max } => ((x - min) / (max - min)).clamp(0.0, 1.0),
                LutShaper::Log2 { min, max } => {
                    (((x.max(0.0) + min.exp2()).log2() - min) / (max - min)).clamp(0.0, 1.0)
                }
            };
            let lut = Lut3dTexture::new(&gpu.device, &gpu.queue, n as u32, shaper, &rgb).unwrap();
            let src = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("lut src"),
                size: wgpu::Extent3d {
                    width: 2,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let texels = [
                values[0], values[1], values[2], 0.5, values[3], values[4], values[5], 1.0,
            ];
            let bytes: Vec<u8> = texels.iter().flat_map(|v| v.to_le_bytes()).collect();
            gpu.queue.write_texture(
                src.as_image_copy(),
                &bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(32),
                    rows_per_image: Some(1),
                },
                src.size(),
            );
            let dst = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("lut dst"),
                size: src.size(),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba32Float,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lut readback"),
                size: 256,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            pass.encode(
                &gpu.device,
                &mut enc,
                &src.create_view(&Default::default()),
                &dst,
                &lut,
            );
            enc.copy_texture_to_buffer(
                dst.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(256),
                        rows_per_image: Some(1),
                    },
                },
                dst.size(),
            );
            gpu.queue.submit([enc.finish()]);
            readback
                .slice(..)
                .map_async(wgpu::MapMode::Read, |r| r.unwrap());
            let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
            let mapped = readback.slice(..).get_mapped_range().unwrap();
            let out: Vec<f32> = mapped[..32]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes(*c))
                .collect();
            for (i, (got, input)) in out.iter().zip(texels).enumerate() {
                let want = if i % 4 == 3 { input } else { shape(input) };
                assert!(
                    (got - want).abs() <= 1e-5,
                    "{shaper:?} texel component {i}: {got} against {want}"
                );
            }
        }
    }
}
