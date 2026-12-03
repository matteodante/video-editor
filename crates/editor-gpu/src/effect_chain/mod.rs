//! A layer's effect chain (Gate C, effects; `v2/gates/c1-layer/README.md`, "Effects"): 0.1.11's GPU effects, each
//! module exactly as its pipeline compiles it (`wgsl/`, written by `v2/tools/effect-fixture.mjs wgsl` from studio/'s
//! registry: the common prelude with its fullscreen quad, then the shader; never edited here), the colour batch and the
//! canvas blit, run as 0.1.11's canvas route runs them (`EffectsPipeline.applyEffectsToCanvas`): the layer's 8-bit
//! premultiplied canvas copied un-premultiplied (`copyExternalImageToTexture` with `premultipliedAlpha: false`), every
//! pass in `rgba8unorm` ping-pong with a linear clamped sampler and six vertices, the blit premultiplying into an 8-bit
//! canvas, then stored straight in the compositor's format. The passes come planned and packed
//! (`editor_core::effects::passes`).

use crate::compositing::Picture;
use crate::input_color::{ColorSpaceRegistry, InputColorPass, InputColorSpace};
use crate::pool::TexturePool;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

/// Optional `@binding(3)` texture dimension required by lookup effects (`gpu-curves`, `gpu-gradient-map`, `gpu-lut`, `gpu-ascii`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataBinding {
    D2,
    D3,
}

/// One of 0.1.11's / v2's GPU effects.
pub struct EffectShader {
    pub id: &'static str,
    pub source: &'static str,
    pub entry: &'static str,
    /// Its uniform buffer's size in bytes (`uniformSize`; 0: none bound).
    pub uniform_size: u64,
    /// Optional `@binding(3)` data texture dimension.
    pub data: Option<DataBinding>,
    /// True when the shader uses a compute entry point instead of a fragment pass.
    pub compute: bool,
}

const fn simple(
    id: &'static str,
    source: &'static str,
    entry: &'static str,
    uniform_size: u64,
) -> EffectShader {
    EffectShader {
        id,
        source,
        entry,
        uniform_size,
        data: None,
        compute: false,
    }
}

const fn data_fx(
    id: &'static str,
    source: &'static str,
    entry: &'static str,
    uniform_size: u64,
    data: DataBinding,
) -> EffectShader {
    EffectShader {
        id,
        source,
        entry,
        uniform_size,
        data: Some(data),
        compute: false,
    }
}

const fn compute_fx(
    id: &'static str,
    source: &'static str,
    entry: &'static str,
    uniform_size: u64,
) -> EffectShader {
    EffectShader {
        id,
        source,
        entry,
        uniform_size,
        data: None,
        compute: true,
    }
}

/// The effects v2 draws.
pub const EFFECT_SHADERS: &[EffectShader] = &[
    simple(
        "gpu-brightness",
        include_str!("wgsl/gpu-brightness.wgsl"),
        "brightnessFragment",
        16,
    ),
    simple(
        "gpu-contrast",
        include_str!("wgsl/gpu-contrast.wgsl"),
        "contrastFragment",
        16,
    ),
    simple(
        "gpu-exposure",
        include_str!("wgsl/gpu-exposure.wgsl"),
        "exposureFragment",
        16,
    ),
    simple(
        "gpu-hue-shift",
        include_str!("wgsl/gpu-hue-shift.wgsl"),
        "hueShiftFragment",
        16,
    ),
    simple(
        "gpu-invert",
        include_str!("wgsl/gpu-invert.wgsl"),
        "invertFragment",
        0,
    ),
    simple(
        "gpu-levels",
        include_str!("wgsl/gpu-levels.wgsl"),
        "levelsFragment",
        32,
    ),
    simple(
        "gpu-saturation",
        include_str!("wgsl/gpu-saturation.wgsl"),
        "saturationFragment",
        16,
    ),
    simple(
        "gpu-temperature",
        include_str!("wgsl/gpu-temperature.wgsl"),
        "temperatureFragment",
        16,
    ),
    simple(
        "gpu-grayscale",
        include_str!("wgsl/gpu-grayscale.wgsl"),
        "grayscaleFragment",
        16,
    ),
    simple(
        "gpu-sepia",
        include_str!("wgsl/gpu-sepia.wgsl"),
        "sepiaFragment",
        16,
    ),
    simple(
        "gpu-vibrance",
        include_str!("wgsl/gpu-vibrance.wgsl"),
        "vibranceFragment",
        16,
    ),
    simple(
        "gpu-posterize",
        include_str!("wgsl/gpu-posterize.wgsl"),
        "posterizeFragment",
        16,
    ),
    simple(
        "gpu-threshold",
        include_str!("wgsl/gpu-threshold.wgsl"),
        "thresholdFragment",
        16,
    ),
    data_fx(
        "gpu-curves",
        include_str!("wgsl/gpu-curves.wgsl"),
        "curvesFragment",
        0,
        DataBinding::D2,
    ),
    simple(
        "gpu-color-wheels",
        include_str!("wgsl/gpu-color-wheels.wgsl"),
        "colorWheelsFragment",
        112,
    ),
    simple(
        "gpu-secondary-qualifier",
        include_str!("wgsl/gpu-secondary-qualifier.wgsl"),
        "secondaryQualifierFragment",
        64,
    ),
    simple(
        "gpu-power-window",
        include_str!("wgsl/gpu-power-window.wgsl"),
        "powerWindowFragment",
        64,
    ),
    data_fx(
        "gpu-gradient-map",
        include_str!("wgsl/gpu-gradient-map.wgsl"),
        "gradientMapFragment",
        16,
        DataBinding::D2,
    ),
    data_fx(
        "gpu-lut",
        include_str!("wgsl/gpu-lut.wgsl"),
        "lutFragment",
        16,
        DataBinding::D3,
    ),
    simple(
        "gpu-sky",
        include_str!("wgsl/gpu-sky.wgsl"),
        "skyFragment",
        64,
    ),
    simple(
        "gpu-gaussian-blur",
        include_str!("wgsl/gpu-gaussian-blur.wgsl"),
        "gaussianBlurFragment",
        16,
    ),
    simple(
        "gpu-box-blur",
        include_str!("wgsl/gpu-box-blur.wgsl"),
        "boxBlurFragment",
        16,
    ),
    simple(
        "gpu-motion-blur",
        include_str!("wgsl/gpu-motion-blur.wgsl"),
        "motionBlurFragment",
        32,
    ),
    simple(
        "gpu-radial-blur",
        include_str!("wgsl/gpu-radial-blur.wgsl"),
        "radialBlurFragment",
        16,
    ),
    simple(
        "gpu-zoom-blur",
        include_str!("wgsl/gpu-zoom-blur.wgsl"),
        "zoomBlurFragment",
        16,
    ),
    simple(
        "gpu-glow",
        include_str!("wgsl/gpu-glow.wgsl"),
        "glowFragment",
        32,
    ),
    simple(
        "gpu-vignette",
        include_str!("wgsl/gpu-vignette.wgsl"),
        "vignetteFragment",
        16,
    ),
    simple(
        "gpu-sharpen",
        include_str!("wgsl/gpu-sharpen.wgsl"),
        "sharpenFragment",
        16,
    ),
    simple(
        "gpu-edge-detect",
        include_str!("wgsl/gpu-edge-detect.wgsl"),
        "edgeDetectFragment",
        16,
    ),
    simple(
        "gpu-grain",
        include_str!("wgsl/gpu-grain.wgsl"),
        "grainFragment",
        16,
    ),
    simple(
        "gpu-scanlines",
        include_str!("wgsl/gpu-scanlines.wgsl"),
        "scanlinesFragment",
        16,
    ),
    simple(
        "gpu-pixelate",
        include_str!("wgsl/gpu-pixelate.wgsl"),
        "pixelateFragment",
        16,
    ),
    simple(
        "gpu-rgb-split",
        include_str!("wgsl/gpu-rgb-split.wgsl"),
        "rgbSplitFragment",
        16,
    ),
    simple(
        "gpu-twirl",
        include_str!("wgsl/gpu-twirl.wgsl"),
        "twirlFragment",
        16,
    ),
    simple(
        "gpu-wave",
        include_str!("wgsl/gpu-wave.wgsl"),
        "waveFragment",
        16,
    ),
    simple(
        "gpu-bulge",
        include_str!("wgsl/gpu-bulge.wgsl"),
        "bulgeFragment",
        16,
    ),
    simple(
        "gpu-kaleidoscope",
        include_str!("wgsl/gpu-kaleidoscope.wgsl"),
        "kaleidoscopeFragment",
        16,
    ),
    simple(
        "gpu-mirror",
        include_str!("wgsl/gpu-mirror.wgsl"),
        "mirrorFragment",
        16,
    ),
    simple(
        "gpu-chroma-key",
        include_str!("wgsl/gpu-chroma-key.wgsl"),
        "chromaKeyFragment",
        32,
    ),
    simple(
        "gpu-trigger-wave",
        include_str!("wgsl/gpu-trigger-wave.wgsl"),
        "triggerWaveFragment",
        64,
    ),
    simple(
        "gpu-fluted-glass",
        include_str!("wgsl/gpu-fluted-glass.wgsl"),
        "flutedGlassFragment",
        128,
    ),
    simple(
        "gpu-ripple-glass",
        include_str!("wgsl/gpu-ripple-glass.wgsl"),
        "rippleGlassFragment",
        80,
    ),
    simple(
        "gpu-glass-mosaic",
        include_str!("wgsl/gpu-glass-mosaic.wgsl"),
        "glassMosaicFragment",
        64,
    ),
    simple(
        "gpu-blocks",
        include_str!("wgsl/gpu-blocks.wgsl"),
        "blocksFragment",
        32,
    ),
    simple(
        "gpu-droste",
        include_str!("wgsl/gpu-droste.wgsl"),
        "drosteFragment",
        32,
    ),
    simple(
        "gpu-color-glitch",
        include_str!("wgsl/gpu-color-glitch.wgsl"),
        "colorGlitchFragment",
        16,
    ),
    simple(
        "gpu-block-glitch",
        include_str!("wgsl/gpu-block-glitch.wgsl"),
        "blockGlitchFragment",
        32,
    ),
    simple(
        "gpu-crt",
        include_str!("wgsl/gpu-crt.wgsl"),
        "crtFragment",
        32,
    ),
    simple(
        "gpu-halftone",
        include_str!("wgsl/gpu-halftone.wgsl"),
        "halftoneFragment",
        80,
    ),
    simple(
        "gpu-dither",
        include_str!("wgsl/gpu-dither.wgsl"),
        "ditherFragment",
        48,
    ),
    data_fx(
        "gpu-ascii",
        include_str!("wgsl/gpu-ascii.wgsl"),
        "asciiFragment",
        96,
        DataBinding::D2,
    ),
    simple(
        "gpu-vhs",
        include_str!("wgsl/gpu-vhs.wgsl"),
        "vhsFragment",
        32,
    ),
    simple(
        "gpu-ink",
        include_str!("wgsl/gpu-ink.wgsl"),
        "inkFragment",
        64,
    ),
    simple(
        "gpu-pixel-sort",
        include_str!("wgsl/gpu-pixel-sort.wgsl"),
        "pixelSortFragment",
        32,
    ),
    compute_fx(
        "gpu-pixel-sort-hq",
        include_str!("wgsl/gpu-pixel-sort-hq.wgsl"),
        "pixelSortHqMain",
        32,
    ),
];

/// The colour batch (`COLOR_BATCH_SHADER`, with the common prelude), 2 to 12 colour effects in one pass.
const COLOR_BATCH: &str = include_str!("wgsl/color-batch.wgsl");
/// Tetrahedral `.cube` 3D LUT + optional 1D shaper pass (`VideoItem.look`).
const LOOK_PASS: &str = include_str!("wgsl/look-pass.wgsl");

/// Zeroes RGB when alpha is zero so transparent pixels never bleed into neighbours during
/// subsequent bilinear sampling, keeping full half-float precision.
const SANITIZE_WGSL: &str = r"
@group(0) @binding(0) var picture: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn sanitize(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let c = textureLoad(picture, vec2<i32>(at.xy), 0);
    if (c.a <= 1.0e-6) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(c.rgb, clamp(c.a, 0.0, 1.0));
}
";

/// CPU-prepared `Rgba16Float` data texture bound at `@binding(3)` (`gpu-curves`, `gpu-gradient-map`, `gpu-lut`, `gpu-ascii`, `.cube` look).
pub struct ChainDataTexture<'a> {
    pub dimension: DataBinding,
    pub key: &'a str,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    /// `Rgba16Float` IEEE half-float words (`width * height * depth * 4`).
    pub rgba16f: &'a [u16],
}

/// A pass of a chain, as `editor_core::effects::Pass` plans it.
pub enum ChainPass<'a> {
    Single {
        kind: &'a str,
        uniforms: &'a [u8],
    },
    Batch {
        uniforms: &'a [u8],
    },
    Data {
        kind: &'a str,
        uniforms: &'a [u8],
        data: ChainDataTexture<'a>,
    },
    Compute {
        kind: &'a str,
        uniforms: &'a [u8],
    },
}

struct Stage {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniform_size: u64,
    data: Option<DataBinding>,
}

struct ComputeStage {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    uniform_size: u64,
}

const DATA_CACHE_CAPACITY: usize = 32;

struct CachedDataTexture {
    key: String,
    dimension: DataBinding,
    extent: (u32, u32, u32),
    content_hash: u64,
    _texture: wgpu::Texture,
    view: Arc<wgpu::TextureView>,
}

fn hash_rgba16f(words: &[u16]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    words.hash(&mut hasher);
    hasher.finish()
}

struct DataTextureCache {
    entries: VecDeque<CachedDataTexture>,
}

impl DataTextureCache {
    fn new() -> Self {
        Self {
            entries: VecDeque::with_capacity(DATA_CACHE_CAPACITY),
        }
    }

    fn get_or_upload(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        data: &ChainDataTexture<'_>,
    ) -> Result<Arc<wgpu::TextureView>, String> {
        let extent = (data.width.max(1), data.height.max(1), data.depth.max(1));
        let content_hash = hash_rgba16f(data.rgba16f);
        if let Some(pos) = self.entries.iter().position(|e| {
            e.key == data.key
                && e.dimension == data.dimension
                && e.extent == extent
                && e.content_hash == content_hash
        }) {
            let entry = self.entries.remove(pos).expect("valid index");
            let view = Arc::clone(&entry.view);
            self.entries.push_back(entry);
            return Ok(view);
        }

        let expected = extent.0 as usize * extent.1 as usize * extent.2 as usize * 4;
        if data.rgba16f.len() != expected {
            return Err(format!(
                "data texture `{}` expects {expected} f16 words ({:?} {:?}), got {}",
                data.key,
                data.dimension,
                extent,
                data.rgba16f.len()
            ));
        }

        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(data.key),
            size: wgpu::Extent3d {
                width: extent.0,
                height: extent.1,
                depth_or_array_layers: extent.2,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: match data.dimension {
                DataBinding::D2 => wgpu::TextureDimension::D2,
                DataBinding::D3 => wgpu::TextureDimension::D3,
            },
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });

        let row_bytes = extent.0 as usize * 8;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize;
        let padded_row_bytes = row_bytes.div_ceil(align) * align;
        let total_rows = extent.1 as usize * extent.2 as usize;
        let buffer_size = (padded_row_bytes * total_rows) as u64;
        let mut raw = vec![0u8; buffer_size as usize];
        let words_per_row = extent.0 as usize * 4;
        for r in 0..total_rows {
            let dst = &mut raw[r * padded_row_bytes..r * padded_row_bytes + row_bytes];
            let src = &data.rgba16f[r * words_per_row..(r + 1) * words_per_row];
            for (i, &w) in src.iter().enumerate() {
                dst[i * 2..i * 2 + 2].copy_from_slice(&w.to_le_bytes());
            }
        }
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("effect data staging"),
            size: buffer_size,
            usage: wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: true,
        });
        staging
            .slice(..)
            .get_mapped_range_mut()
            .expect("staging buffer mapped at creation")
            .copy_from_slice(&raw);
        staging.unmap();

        encoder.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row_bytes as u32),
                    rows_per_image: Some(extent.1),
                },
            },
            tex.as_image_copy(),
            wgpu::Extent3d {
                width: extent.0,
                height: extent.1,
                depth_or_array_layers: extent.2,
            },
        );

        let view = Arc::new(tex.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(match data.dimension {
                DataBinding::D2 => wgpu::TextureViewDimension::D2,
                DataBinding::D3 => wgpu::TextureViewDimension::D3,
            }),
            ..Default::default()
        }));

        if self.entries.len() >= DATA_CACHE_CAPACITY {
            self.entries.pop_front();
        }
        self.entries.push_back(CachedDataTexture {
            key: data.key.to_owned(),
            dimension: data.dimension,
            extent,
            content_hash,
            _texture: tex,
            view: Arc::clone(&view),
        });
        Ok(view)
    }
}

struct LookStage {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

/// Runs effect chains for canvases of one format (full 16-bit half-float precision).
pub struct EffectChain {
    format: wgpu::TextureFormat,
    sampler: wgpu::Sampler,
    effects: HashMap<&'static str, Stage>,
    compute_effects: HashMap<&'static str, ComputeStage>,
    batch: Stage,
    look: LookStage,
    input_color: InputColorPass,
    color_spaces: Arc<ColorSpaceRegistry>,
    load_layout: wgpu::BindGroupLayout,
    sanitize_in: wgpu::RenderPipeline,
    sanitize: wgpu::RenderPipeline,
    data_cache: Mutex<DataTextureCache>,
    pool: TexturePool,
}

fn stage(
    device: &wgpu::Device,
    label: &str,
    source: &str,
    entry: &str,
    uniform_size: u64,
    data: Option<DataBinding>,
    format: wgpu::TextureFormat,
) -> Result<Stage, String> {
    let mut entries = vec![
        wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        },
    ];
    if uniform_size > 0 {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 2,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
    }
    if let Some(dim) = data {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 3,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: match dim {
                    DataBinding::D2 => wgpu::TextureViewDimension::D2,
                    DataBinding::D3 => wgpu::TextureViewDimension::D3,
                },
                multisampled: false,
            },
            count: None,
        });
    }
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &entries,
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vertexMain"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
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
        return Err(format!("the effect shader `{label}` does not compile: {e}"));
    }
    Ok(Stage {
        pipeline,
        layout,
        uniform_size,
        data,
    })
}

fn compute_stage(
    device: &wgpu::Device,
    label: &str,
    source: &str,
    entry: &str,
    uniform_size: u64,
) -> Result<ComputeStage, String> {
    let mut entries = vec![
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
                format: wgpu::TextureFormat::Rgba16Float,
                view_dimension: wgpu::TextureViewDimension::D2,
            },
            count: None,
        },
    ];
    if uniform_size > 0 {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 2,
            visibility: wgpu::ShaderStages::COMPUTE,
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
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(label),
        layout: Some(&pipeline_layout),
        module: &module,
        entry_point: Some(entry),
        compilation_options: Default::default(),
        cache: None,
    });
    if let Some(e) = pollster::block_on(scope.pop()) {
        return Err(format!(
            "the compute shader `{label}` does not compile: {e}"
        ));
    }
    Ok(ComputeStage {
        pipeline,
        layout,
        uniform_size,
    })
}

fn look_stage(device: &wgpu::Device) -> Result<LookStage, String> {
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("look pass"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D3,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("look pass"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("look pass"),
        source: wgpu::ShaderSource::Wgsl(LOOK_PASS.into()),
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("look pass"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fragmentMain"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba16Float,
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
        return Err(format!("the look pass shader does not compile: {e}"));
    }
    Ok(LookStage { pipeline, layout })
}

fn convert_pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    entry: &str,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(entry),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

impl EffectChain {
    /// A chain whose results are in `format` (the compositor's half-float working space).
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Result<Self, String> {
        Self::with_pool(device, format, TexturePool::default())
    }

    /// A chain sharing `pool` for its intermediate ping-pong and output textures.
    pub fn with_pool(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        pool: TexturePool,
    ) -> Result<Self, String> {
        Self::with_pool_and_color_spaces(
            device,
            format,
            pool,
            Arc::new(ColorSpaceRegistry::with_defaults()),
        )
    }

    /// A chain sharing `pool` and an explicit [`ColorSpaceRegistry`].
    pub fn with_pool_and_color_spaces(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        pool: TexturePool,
        color_spaces: Arc<ColorSpaceRegistry>,
    ) -> Result<Self, String> {
        enum Built {
            Render(Stage),
            Compute(ComputeStage),
        }
        let built = crate::compile::build_each(EFFECT_SHADERS, |s| {
            if s.compute {
                compute_stage(device, s.id, s.source, s.entry, s.uniform_size).map(Built::Compute)
            } else {
                stage(
                    device,
                    s.id,
                    s.source,
                    s.entry,
                    s.uniform_size,
                    s.data,
                    wgpu::TextureFormat::Rgba16Float,
                )
                .map(Built::Render)
            }
        });
        let mut effects = HashMap::new();
        let mut compute_effects = HashMap::new();
        for (s, built) in EFFECT_SHADERS.iter().zip(built) {
            match built? {
                Built::Render(stage) => {
                    effects.insert(s.id, stage);
                }
                Built::Compute(stage) => {
                    compute_effects.insert(s.id, stage);
                }
            }
        }
        let batch = stage(
            device,
            "colour batch",
            COLOR_BATCH,
            "colorBatchFragment",
            BATCH_UNIFORM_SIZE,
            None,
            wgpu::TextureFormat::Rgba16Float,
        )?;
        let look = look_stage(device)?;
        let input_color = InputColorPass::new(device);
        let load_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("effect chain load"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let load_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("effect chain load"),
            bind_group_layouts: &[Some(&load_layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("effect chain load"),
            source: wgpu::ShaderSource::Wgsl(SANITIZE_WGSL.into()),
        });
        let sanitize_in = convert_pipeline(
            device,
            &module,
            &load_pipeline_layout,
            "sanitize",
            wgpu::TextureFormat::Rgba16Float,
        );
        let sanitize = convert_pipeline(device, &module, &load_pipeline_layout, "sanitize", format);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("effect chain"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Ok(Self {
            format,
            sampler,
            effects,
            compute_effects,
            batch,
            look,
            input_color,
            color_spaces,
            load_layout,
            sanitize_in,
            sanitize,
            data_cache: Mutex::new(DataTextureCache::new()),
            pool,
        })
    }

    /// The registry used to resolve `VideoItem.inputColor` transforms.
    pub fn color_spaces(&self) -> &Arc<ColorSpaceRegistry> {
        &self.color_spaces
    }

    /// Resolves `VideoItem.inputColor` with `color_spaces` from now on (the chain's shaders serving another project).
    pub fn set_color_spaces(&mut self, color_spaces: Arc<ColorSpaceRegistry>) {
        self.color_spaces = color_spaces;
    }

    /// Lets go of the data textures uploaded for the pictures drawn so far (a closed project's LUTs).
    pub fn clear_data_cache(&mut self) {
        self.data_cache
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .clear();
    }

    /// Apply a registered [`InputColorSpace`] transform into a pooled `Rgba16Float` [`Picture`].
    pub fn apply_input_color(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        source: &Picture,
        size: (u32, u32),
        space: &dyn InputColorSpace,
    ) -> Result<Picture, String> {
        self.input_color
            .apply(device, encoder, &self.pool, source, size, space)
    }

    /// Whether v2 draws effect `kind`.
    pub fn has(&self, kind: &str) -> bool {
        self.effects.contains_key(kind) || self.compute_effects.contains_key(kind)
    }

    /// Apply a tetrahedral 3D `.cube` LUT + optional 1D shaper pass (`VideoItem.look`) into a pooled `Rgba16Float` [`Picture`].
    #[allow(clippy::too_many_arguments)]
    pub fn apply_look(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        source: &Picture,
        size: (u32, u32),
        uniforms: &[f32; 16],
        grid_3d: ChainDataTexture<'_>,
        shaper_2d: Option<ChainDataTexture<'_>>,
    ) -> Result<Picture, String> {
        let mut cache = self.data_cache.lock().map_err(|_| "data cache poisoned")?;
        let grid_view = cache.get_or_upload(device, encoder, &grid_3d)?;
        let shaper_view = match shaper_2d {
            Some(ref sh) => cache.get_or_upload(device, encoder, sh)?,
            None => {
                let dummy = vec![0x3c00u16; 1024 * 4];
                cache.get_or_upload(
                    device,
                    encoder,
                    &ChainDataTexture {
                        dimension: DataBinding::D2,
                        key: "look:dummy-shaper:1024",
                        width: 1024,
                        height: 1,
                        depth: 1,
                        rgba16f: &dummy,
                    },
                )?
            }
        };
        drop(cache);

        let uniform_bytes: Vec<u8> = uniforms.iter().flat_map(|v| v.to_le_bytes()).collect();
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("look uniforms"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: true,
        });
        buffer
            .slice(..)
            .get_mapped_range_mut()
            .expect("mapped")
            .copy_from_slice(&uniform_bytes);
        buffer.unmap();

        let out = self.pool.take(
            device,
            "look picture",
            size,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("look pass"),
            layout: &self.look.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(source.level(0)),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(grid_view.as_ref()),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(shaper_view.as_ref()),
                },
            ],
        });
        Self::pass(encoder, out.view(), &self.look.pipeline, &group, 3);
        Ok(Picture::from_pooled(out))
    }

    fn pass(
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        pipeline: &wgpu::RenderPipeline,
        group: &wgpu::BindGroup,
        vertices: u32,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("effect chain"),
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
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..vertices, 0..1);
    }

    /// Records the chain of `passes` over straight-alpha `source` (`size`) into `encoder`,
    /// returning a straight half-float [`Picture`] backed by `self.pool`.
    pub fn paint(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        source: &Picture,
        size: (u32, u32),
        passes: &[ChainPass<'_>],
    ) -> Result<Picture, String> {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let has_compute = passes
            .iter()
            .any(|p| matches!(p, ChainPass::Compute { .. }));
        let work_usage = if has_compute {
            usage | wgpu::TextureUsages::STORAGE_BINDING
        } else {
            usage
        };
        let load = |view: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("effect chain load"),
                layout: &self.load_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                }],
            })
        };
        if passes.is_empty() {
            let out = self
                .pool
                .take(device, "effect picture", size, self.format, usage);
            Self::pass(
                encoder,
                out.view(),
                &self.sanitize,
                &load(source.level(0)),
                3,
            );
            return Ok(Picture::from_pooled(out));
        }
        let work_fmt = wgpu::TextureFormat::Rgba16Float;
        let mut ping = self
            .pool
            .take(device, "effect ping", size, work_fmt, work_usage);
        let mut pong = self
            .pool
            .take(device, "effect pong", size, work_fmt, work_usage);
        let need_convert_in = self.format != work_fmt;
        if need_convert_in {
            Self::pass(
                encoder,
                ping.view(),
                &self.sanitize_in,
                &load(source.level(0)),
                3,
            );
        }
        for (idx, p) in passes.iter().enumerate() {
            let input_view = if idx == 0 && !need_convert_in {
                source.level(0)
            } else {
                ping.view()
            };
            if let ChainPass::Compute { kind, uniforms } = p {
                let cstage = self.compute_effects.get(kind).ok_or_else(|| {
                    format!("the compute effect `{kind}`, which v2 does not draw yet")
                })?;
                if uniforms.len() as u64 != cstage.uniform_size {
                    return Err(format!(
                        "{} bytes of uniforms where compute `{kind}` takes {}",
                        uniforms.len(),
                        cstage.uniform_size
                    ));
                }
                let buffer = (!uniforms.is_empty()).then(|| {
                    let b = device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("compute effect uniforms"),
                        size: uniforms.len() as u64,
                        usage: wgpu::BufferUsages::UNIFORM,
                        mapped_at_creation: true,
                    });
                    b.slice(..)
                        .get_mapped_range_mut()
                        .expect("mapped")
                        .copy_from_slice(uniforms);
                    b.unmap();
                    b
                });
                let mut entries = vec![
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(input_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(pong.view()),
                    },
                ];
                if let Some(b) = &buffer {
                    entries.push(wgpu::BindGroupEntry {
                        binding: 2,
                        resource: b.as_entire_binding(),
                    });
                }
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("compute effect"),
                    layout: &cstage.layout,
                    entries: &entries,
                });
                {
                    let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some("compute effect"),
                        timestamp_writes: None,
                    });
                    cpass.set_pipeline(&cstage.pipeline);
                    cpass.set_bind_group(0, &group, &[]);
                    cpass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
                }
                std::mem::swap(&mut ping, &mut pong);
                continue;
            }

            let (stage, uniforms, data_view) = match p {
                ChainPass::Single { kind, uniforms } => {
                    let s = self.effects.get(kind).ok_or_else(|| {
                        format!("the effect `{kind}`, which v2 does not draw yet")
                    })?;
                    if s.data.is_some() {
                        return Err(format!("the effect `{kind}` requires a data texture"));
                    }
                    (s, *uniforms, None)
                }
                ChainPass::Batch { uniforms } => (&self.batch, *uniforms, None),
                ChainPass::Data {
                    kind,
                    uniforms,
                    data,
                } => {
                    let s = self.effects.get(kind).ok_or_else(|| {
                        format!("the effect `{kind}`, which v2 does not draw yet")
                    })?;
                    if s.data != Some(data.dimension) {
                        return Err(format!("data texture dimension mismatch for `{kind}`"));
                    }
                    let view = self
                        .data_cache
                        .lock()
                        .map_err(|_| "data cache poisoned")?
                        .get_or_upload(device, encoder, data)?;
                    (s, *uniforms, Some(view))
                }
                ChainPass::Compute { .. } => unreachable!(),
            };
            if uniforms.len() as u64 != stage.uniform_size {
                return Err(format!(
                    "{} bytes of uniforms where the shader takes {}",
                    uniforms.len(),
                    stage.uniform_size
                ));
            }
            let buffer = (!uniforms.is_empty()).then(|| {
                let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("effect uniforms"),
                    size: uniforms.len() as u64,
                    usage: wgpu::BufferUsages::UNIFORM,
                    mapped_at_creation: true,
                });
                buffer
                    .slice(..)
                    .get_mapped_range_mut()
                    .expect("a buffer mapped at creation")
                    .copy_from_slice(uniforms);
                buffer.unmap();
                buffer
            });
            let mut entries = vec![
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(input_view),
                },
            ];
            if let Some(b) = &buffer {
                entries.push(wgpu::BindGroupEntry {
                    binding: 2,
                    resource: b.as_entire_binding(),
                });
            }
            if let Some(dv) = &data_view {
                entries.push(wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(dv.as_ref()),
                });
            }
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("effect"),
                layout: &stage.layout,
                entries: &entries,
            });
            Self::pass(encoder, pong.view(), &stage.pipeline, &group, 6);
            std::mem::swap(&mut ping, &mut pong);
        }
        if self.format == work_fmt {
            Self::pass(encoder, pong.view(), &self.sanitize, &load(ping.view()), 3);
            Ok(Picture::from_pooled(pong))
        } else {
            let out = self
                .pool
                .take(device, "effect picture", size, self.format, usage);
            Self::pass(encoder, out.view(), &self.sanitize, &load(ping.view()), 3);
            Ok(Picture::from_pooled(out))
        }
    }
}

/// The colour batch's uniform size (`COLOR_BATCH_UNIFORM_SIZE`: a header and 12 operations of 48 bytes).
const BATCH_UNIFORM_SIZE: u64 = 16 + 12 * 48;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::Gpu;

    #[test]
    fn every_effect_shader_compiles() {
        let gpu = Gpu::new(true).expect("the GPU");
        let chain = EffectChain::new(&gpu.device, wgpu::TextureFormat::Rgba32Float)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(EFFECT_SHADERS.len(), 55);
        assert!(EFFECT_SHADERS.iter().all(|s| chain.has(s.id)));
    }

    #[test]
    fn half_float_effect_chain_preserves_sub_8bit_precision_and_reuses_pool() {
        let gpu = Gpu::new(true).expect("the GPU");
        let pool = TexturePool::default();
        let chain =
            EffectChain::with_pool(&gpu.device, wgpu::TextureFormat::Rgba16Float, pool.clone())
                .expect("chain");
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("src"),
            size: wgpu::Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        fn f32_to_f16(v: f32) -> [u8; 2] {
            if v == 0.0 {
                return [0, 0];
            }
            let bits = v.to_bits();
            let sign = ((bits >> 16) & 0x8000) as u16;
            let exp = ((bits >> 23) & 0xff) as i32 - 127 + 15;
            let mant = ((bits >> 13) & 0x3ff) as u16;
            (sign | ((exp as u16) << 10) | mant).to_le_bytes()
        }
        fn f16_to_f32(bytes: [u8; 2]) -> f32 {
            let h = u16::from_le_bytes(bytes);
            let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
            let exp = i32::from((h >> 10) & 0x1f);
            let frac = f32::from(h & 0x3ff);
            sign * match exp {
                0 => frac * 2f32.powi(-24),
                31 => f32::INFINITY,
                _ => (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
            }
        }
        let v = 0.5f32;
        let h = f32_to_f16(v);
        let one = f32_to_f16(1.0);
        let mut bytes = Vec::with_capacity(4 * 4 * 8);
        for _ in 0..16 {
            bytes.extend_from_slice(&h);
            bytes.extend_from_slice(&h);
            bytes.extend_from_slice(&h);
            bytes.extend_from_slice(&one);
        }
        gpu.queue.write_texture(
            tex.as_image_copy(),
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(32),
                rows_per_image: Some(4),
            },
            tex.size(),
        );
        let src = Picture::from_view(tex.create_view(&Default::default()));
        // brightness amount = +1/1024 -> output 0.5 + 1/1024 (falls strictly between 8-bit 127 and 128)
        let delta = 1.0f32 / 1024.0;
        let uniforms: Vec<u8> = [delta, 0.0, 0.0, 0.0]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        let passes = [ChainPass::Single {
            kind: "gpu-brightness",
            uniforms: &uniforms,
        }];
        let mut out_pic = None;
        for _ in 0..3 {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            out_pic = Some(
                chain
                    .paint(&gpu.device, &mut enc, &src, (4, 4), &passes)
                    .expect("paint"),
            );
            gpu.queue.submit([enc.finish()]);
        }
        let made_after_steady = pool.made();
        {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let _ = chain
                .paint(&gpu.device, &mut enc, &src, (4, 4), &passes)
                .expect("paint");
            gpu.queue.submit([enc.finish()]);
        }
        assert_eq!(pool.made(), made_after_steady, "steady-state pool reuse");

        let pic = out_pic.unwrap();
        let comp =
            crate::compositing::Compositor::new(&gpu.device, wgpu::TextureFormat::Rgba16Float);
        let out_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("out"),
            size: wgpu::Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let placement = crate::compositing::LayerPlacement {
            to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            media: [0.0, 0.0, 4.0, 4.0],
            viewport: [0.0, 0.0, 4.0, 4.0],
            opacity: 1.0,
            blend_mode: 0,
            rounded: None,
            mip_level: 0,
            feather: [0.0; 4],
            masks: Default::default(),
        };
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: 256 * 4,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        comp.encode_picture(&gpu.device, &mut enc, &out_tex, &[(placement, &pic)]);
        enc.copy_texture_to_buffer(
            out_tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: Some(4),
                },
            },
            out_tex.size(),
        );
        gpu.queue.submit([enc.finish()]);
        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let raw = slice.get_mapped_range().unwrap();
        let got = f16_to_f32([raw[0], raw[1]]);
        let expected = v + delta;
        assert!(
            (got - expected).abs() < 0.0006,
            "expected ~{expected}, got {got}"
        );
        assert!((got - (127.0 / 255.0)).abs() > 0.0008 && (got - (128.0 / 255.0)).abs() > 0.0008);
        assert!(pool.reused() > 0);
    }

    fn f32_to_f16_word(v: f32) -> u16 {
        let bits = v.to_bits();
        let sign = ((bits >> 16) & 0x8000) as u16;
        let exp = ((bits >> 23) & 0xff) as i32 - 127 + 15;
        if exp <= 0 {
            return sign;
        }
        if exp >= 31 {
            return sign | 0x7c00;
        }
        sign | ((exp as u16) << 10) | (((bits >> 13) & 0x3ff) as u16)
    }

    fn f16_words_to_f32(lo: u8, hi: u8) -> f32 {
        let h = u16::from_le_bytes([lo, hi]);
        let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
        let exp = ((h >> 10) & 0x1f) as i32;
        let frac = f32::from(h & 0x3ff);
        sign * match exp {
            0 => frac * 2f32.powi(-24),
            31 => f32::INFINITY,
            _ => (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
        }
    }

    fn upload_rgba16f_picture(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        w: u32,
        h: u32,
        pixels: &[[f32; 4]],
    ) -> (wgpu::Texture, Picture) {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test src"),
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
        let align = 256usize;
        let padded = row_bytes.div_ceil(align) * align;
        let mut raw = vec![0u8; padded * h as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let p = pixels[y * w as usize + x];
                for (c, &v) in p.iter().enumerate() {
                    let off = y * padded + x * 8 + c * 2;
                    raw[off..off + 2].copy_from_slice(&f32_to_f16_word(v).to_le_bytes());
                }
            }
        }
        queue.write_texture(
            tex.as_image_copy(),
            &raw,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded as u32),
                rows_per_image: Some(h),
            },
            tex.size(),
        );
        let pic = Picture::from_view(tex.create_view(&Default::default()));
        (tex, pic)
    }

    fn read_picture_rgba(gpu: &crate::device::Gpu, pic: &Picture, w: u32, h: u32) -> Vec<[f32; 4]> {
        let comp =
            crate::compositing::Compositor::new(&gpu.device, wgpu::TextureFormat::Rgba16Float);
        let out_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test out"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let placement = crate::compositing::LayerPlacement {
            to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            media: [0.0, 0.0, w as f32, h as f32],
            viewport: [0.0, 0.0, w as f32, h as f32],
            opacity: 1.0,
            blend_mode: 0,
            rounded: None,
            mip_level: 0,
            feather: [0.0; 4],
            masks: Default::default(),
        };
        let row_bytes = (w as usize) * 8;
        let padded = row_bytes.div_ceil(256) * 256;
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test readback"),
            size: (padded * h as usize) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        comp.encode_picture(&gpu.device, &mut enc, &out_tex, &[(placement, pic)]);
        enc.copy_texture_to_buffer(
            out_tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded as u32),
                    rows_per_image: Some(h),
                },
            },
            out_tex.size(),
        );
        gpu.queue.submit([enc.finish()]);
        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let mapped = slice.get_mapped_range().unwrap();
        let mut out = Vec::with_capacity((w * h) as usize);
        for y in 0..h as usize {
            for x in 0..w as usize {
                let off = y * padded + x * 8;
                out.push([
                    f16_words_to_f32(mapped[off], mapped[off + 1]),
                    f16_words_to_f32(mapped[off + 2], mapped[off + 3]),
                    f16_words_to_f32(mapped[off + 4], mapped[off + 5]),
                    f16_words_to_f32(mapped[off + 6], mapped[off + 7]),
                ]);
            }
        }
        out
    }

    #[test]
    fn wave7a_analytical_gpu_passes_and_tetrahedral_look() {
        let gpu = Gpu::new(true).expect("the GPU");
        let chain = EffectChain::new(&gpu.device, wgpu::TextureFormat::Rgba16Float).expect("chain");
        let words =
            |vals: &[f32]| -> Vec<u8> { vals.iter().flat_map(|v| v.to_le_bytes()).collect() };

        // 1. Curves: 256x1 squared ramp (x^2) lifts dark/mid non-linearly: input 0.5 -> ~0.25
        let mut curve_words = Vec::with_capacity(256 * 4);
        for i in 0..256 {
            let t = i as f32 / 255.0;
            let v = f32_to_f16_word(t * t);
            let one = f32_to_f16_word(1.0);
            curve_words.extend_from_slice(&[v, v, v, one]);
        }
        let (_tex, src) =
            upload_rgba16f_picture(&gpu.device, &gpu.queue, 4, 4, &[[0.5, 0.5, 0.5, 1.0]; 16]);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let curves_pic = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src,
                (4, 4),
                &[ChainPass::Data {
                    kind: "gpu-curves",
                    uniforms: &[],
                    data: ChainDataTexture {
                        dimension: DataBinding::D2,
                        key: "test:sq-curve",
                        width: 256,
                        height: 1,
                        depth: 1,
                        rgba16f: &curve_words,
                    },
                }],
            )
            .expect("curves");
        gpu.queue.submit([enc.finish()]);
        let got = read_picture_rgba(&gpu, &curves_pic, 4, 4);
        assert!(
            (got[0][0] - 0.25).abs() < 0.01,
            "curves x^2 at 0.5 expected ~0.25, got {}",
            got[0][0]
        );

        // 2. Color wheels: gain 2.0 on 0.7 preserves >1.0 highlight headroom
        let mut wheels = [0.0f32; 28];
        wheels[10] = 1.0; // contrast
        wheels[11] = 0.5; // pivot
        wheels[13] = 1.0; // gamma
        wheels[14] = 2.0; // gain
        wheels[17] = 1.0; // whitePoint
        wheels[24] = 50.0; // hue
        wheels[25] = 100.0; // lumMix
        let (_tex, src_hl) =
            upload_rgba16f_picture(&gpu.device, &gpu.queue, 4, 4, &[[0.7, 0.7, 0.7, 1.0]; 16]);
        let u_wheels = words(&wheels);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let cw_pic = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src_hl,
                (4, 4),
                &[ChainPass::Single {
                    kind: "gpu-color-wheels",
                    uniforms: &u_wheels,
                }],
            )
            .expect("color wheels");
        gpu.queue.submit([enc.finish()]);
        let got = read_picture_rgba(&gpu, &cw_pic, 4, 4);
        assert!(
            got[0][0] > 1.35 && got[0][0] < 1.45,
            "color-wheels must preserve >1.0 headroom, got {}",
            got[0][0]
        );

        // 3. Inline 3D LUT + Tetrahedral LookPass (swapping R and B)
        let mut swap_lut = Vec::with_capacity(8 * 4);
        for b in 0..2 {
            for g in 0..2 {
                for r in 0..2 {
                    swap_lut.extend_from_slice(&[
                        f32_to_f16_word(b as f32),
                        f32_to_f16_word(g as f32),
                        f32_to_f16_word(r as f32),
                        f32_to_f16_word(1.0),
                    ]);
                }
            }
        }
        let (_tex, src_rgb) =
            upload_rgba16f_picture(&gpu.device, &gpu.queue, 4, 4, &[[0.3, 0.6, 0.8, 1.0]; 16]);
        let u_lut = words(&[1.0, 2.0, 0.0, 0.0]);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let lut_pic = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src_rgb,
                (4, 4),
                &[ChainPass::Data {
                    kind: "gpu-lut",
                    uniforms: &u_lut,
                    data: ChainDataTexture {
                        dimension: DataBinding::D3,
                        key: "test:swap-rb",
                        width: 2,
                        height: 2,
                        depth: 2,
                        rgba16f: &swap_lut,
                    },
                }],
            )
            .expect("gpu-lut");
        gpu.queue.submit([enc.finish()]);
        let got = read_picture_rgba(&gpu, &lut_pic, 4, 4);
        assert!((got[0][0] - 0.8).abs() < 0.02 && (got[0][2] - 0.3).abs() < 0.02);

        let look_u: [f32; 16] = [
            0.0, 0.0, 0.0, 1.0, // gridMin + intensity=1
            1.0, 1.0, 1.0, 2.0, // gridMax + size=2
            0.0, 0.0, 0.0, 0.0, // no shaper
            1.0, 1.0, 1.0, 0.0,
        ];
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let look_pic = chain
            .apply_look(
                &gpu.device,
                &mut enc,
                &src_rgb,
                (4, 4),
                &look_u,
                ChainDataTexture {
                    dimension: DataBinding::D3,
                    key: "test:look-swap-rb",
                    width: 2,
                    height: 2,
                    depth: 2,
                    rgba16f: &swap_lut,
                },
                None,
            )
            .expect("apply_look");
        gpu.queue.submit([enc.finish()]);
        let got = read_picture_rgba(&gpu, &look_pic, 4, 4);
        assert!(
            (got[0][0] - 0.8).abs() < 0.01 && (got[0][2] - 0.3).abs() < 0.01,
            "tetrahedral look swap failed: {:?}",
            got[0]
        );

        // 4. Secondary Qualifier (showMask isolates red top row vs cyan bottom row)
        let mut split_pixels = [[0.0f32; 4]; 16];
        for y in 0..4 {
            for x in 0..4 {
                split_pixels[y * 4 + x] = if y < 2 {
                    [0.9, 0.1, 0.1, 1.0]
                } else {
                    [0.1, 0.9, 0.9, 1.0]
                };
            }
        }
        let (_tex, src_split) =
            upload_rgba16f_picture(&gpu.device, &gpu.queue, 4, 4, &split_pixels);
        let u_sq = words(&[
            0.0, 35.0, 20.0, 0.2, 1.0, 0.05, 0.0, 1.0, 0.05, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ]);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let sq_pic = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src_split,
                (4, 4),
                &[ChainPass::Single {
                    kind: "gpu-secondary-qualifier",
                    uniforms: &u_sq,
                }],
            )
            .expect("secondary qualifier");
        gpu.queue.submit([enc.finish()]);
        let got = read_picture_rgba(&gpu, &sq_pic, 4, 4);
        assert!(got[0][0] > 0.9 && got[3 * 4][0] < 0.05);

        // 5. Power Window + Glow + Gradient Map + Sky + Blurs (left bright half, right dark half)
        let mut step_pixels = [[0.0f32; 4]; 64];
        for y in 0..8 {
            for x in 0..8 {
                step_pixels[y * 8 + x] = if x == 3 && y == 3 {
                    [1.0, 1.0, 1.0, 1.0]
                } else {
                    [0.0, 0.0, 0.0, 1.0]
                };
            }
        }
        let (_tex, src_dot) = upload_rgba16f_picture(&gpu.device, &gpu.queue, 8, 8, &step_pixels);
        let u_glow = words(&[1.5, 0.5, 0.12, 0.5, 8.0, 8.0, 4.0, 16.0]);
        let u_motion = words(&[0.2, 0.0, 360.0, 16.0, 0.2, 0.0, 0.0, 0.0]);
        let u_radial = words(&[0.5, 0.5, 0.5, 16.0]);
        let u_zoom = words(&[0.4, 0.5, 0.5, 16.0]);
        let u_pw = words(&[
            0.0, 0.5, 0.5, 0.4, 0.4, 0.0, 0.2, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 8.0, 8.0,
        ]);
        let u_sky = words(&[
            0.2, 0.5, 0.9, 0.5, 0.8, 0.9, 1.0, 0.0, 0.1, 1.0, 0.6, 0.4, 0.5, 0.8, 1.0, 1.0,
        ]);
        let mut grad_lut = Vec::with_capacity(256 * 4);
        for i in 0..256 {
            let v = f32_to_f16_word(i as f32 / 255.0);
            grad_lut.extend_from_slice(&[v, 0, f32_to_f16_word(1.0), f32_to_f16_word(1.0)]);
        }
        let u_grad = words(&[1.0, 0.0, 0.0, 0.0]);

        for (kind, u) in [
            ("gpu-glow", u_glow.as_slice()),
            ("gpu-motion-blur", u_motion.as_slice()),
            ("gpu-radial-blur", u_radial.as_slice()),
            ("gpu-zoom-blur", u_zoom.as_slice()),
            ("gpu-power-window", u_pw.as_slice()),
            ("gpu-sky", u_sky.as_slice()),
        ] {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let pic = chain
                .paint(
                    &gpu.device,
                    &mut enc,
                    &src_dot,
                    (8, 8),
                    &[ChainPass::Single { kind, uniforms: u }],
                )
                .unwrap_or_else(|e| panic!("{kind}: {e}"));
            gpu.queue.submit([enc.finish()]);
            let out = read_picture_rgba(&gpu, &pic, 8, 8);
            let sum: f32 = out.iter().map(|p| p[0]).sum();
            assert!(sum > 0.01, "{kind} produced zero energy");
            if kind == "gpu-glow" {
                assert!(out[3 * 8 + 4][0] > 0.01, "glow did not bloom neighbor");
            }
            if kind == "gpu-power-window" {
                assert!(out[4 * 8 + 4][0] > 0.9 && out[0][0] < 0.05);
            }
        }
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let grad_pic = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src_dot,
                (8, 8),
                &[ChainPass::Data {
                    kind: "gpu-gradient-map",
                    uniforms: &u_grad,
                    data: ChainDataTexture {
                        dimension: DataBinding::D2,
                        key: "test:grad-red",
                        width: 256,
                        height: 1,
                        depth: 1,
                        rgba16f: &grad_lut,
                    },
                }],
            )
            .expect("gradient map");
        gpu.queue.submit([enc.finish()]);
        let out = read_picture_rgba(&gpu, &grad_pic, 8, 8);
        assert!(out[3 * 8 + 3][0] > 0.9 && out[3 * 8 + 3][1] < 0.01);
    }

    #[test]
    fn wave7b_distort_and_stylize_compute_and_atlas_passes() {
        let gpu = Gpu::new(true).expect("the GPU");
        let chain = EffectChain::new(&gpu.device, wgpu::TextureFormat::Rgba16Float).expect("chain");
        let words =
            |vals: &[f32]| -> Vec<u8> { vals.iter().flat_map(|v| v.to_le_bytes()).collect() };

        // Compute shader: gpu-pixel-sort-hq sorts horizontal span [0.8, 0.3, 0.6, 0.4] -> [0.3, 0.4, 0.6, 0.8]
        let mut row_pixels = [[0.0f32; 4]; 16];
        for y in 0..4 {
            row_pixels[y * 4] = [0.8, 0.8, 0.8, 1.0];
            row_pixels[y * 4 + 1] = [0.3, 0.3, 0.3, 1.0];
            row_pixels[y * 4 + 2] = [0.6, 0.6, 0.6, 1.0];
            row_pixels[y * 4 + 3] = [0.4, 0.4, 0.4, 1.0];
        }
        let (_tex, src) = upload_rgba16f_picture(&gpu.device, &gpu.queue, 4, 4, &row_pixels);
        let u_sort = words(&[0.2, 0.9, 0.0, 0.0, 4.0, 4.0, 0.0, 0.0]);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let sorted_pic = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src,
                (4, 4),
                &[ChainPass::Compute {
                    kind: "gpu-pixel-sort-hq",
                    uniforms: &u_sort,
                }],
            )
            .expect("gpu-pixel-sort-hq");
        gpu.queue.submit([enc.finish()]);
        let got = read_picture_rgba(&gpu, &sorted_pic, 4, 4);
        assert!(
            got[0][0] < got[1][0] && got[1][0] < got[2][0] && got[2][0] < got[3][0],
            "pixel-sort-hq failed to sort ascending: {:?}",
            &got[0..4]
        );

        // Ascii data texture: 48x24 strip with 2 glyphs (blank at idx 0, filled white at idx 1)
        let mut atlas = vec![0u16; 48 * 24 * 4];
        let one = f32_to_f16_word(1.0);
        for y in 0..24 {
            for x in 24..48 {
                let idx = (y * 48 + x) * 4;
                atlas[idx..idx + 4].copy_from_slice(&[one, one, one, one]);
            }
        }
        let u_ascii = words(&[
            8.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 16.0, 16.0, 0.0, 0.0, 2.0, 1.0,
            1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0,
        ]);
        let (_tex, src_16) = upload_rgba16f_picture(
            &gpu.device,
            &gpu.queue,
            16,
            16,
            &[[0.8, 0.6, 0.2, 1.0]; 256],
        );
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let ascii_pic = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src_16,
                (16, 16),
                &[ChainPass::Data {
                    kind: "gpu-ascii",
                    uniforms: &u_ascii,
                    data: ChainDataTexture {
                        dimension: DataBinding::D2,
                        key: "test:ascii-2",
                        width: 48,
                        height: 24,
                        depth: 1,
                        rgba16f: &atlas,
                    },
                }],
            )
            .expect("gpu-ascii");
        gpu.queue.submit([enc.finish()]);
        let got = read_picture_rgba(&gpu, &ascii_pic, 16, 16);
        assert!(
            got[8 * 16 + 8][0] > 0.5,
            "ascii filled cell should draw glyph color"
        );

        // Remaining Wave 7B render passes execute cleanly on GPU
        let u_halftone = words(&[
            0.2, 0.2, 0.2, 1.0, 0.9, 0.9, 0.9, 1.0, 0.5, 1.25, 0.4, 1.0, 0.0, 0.0, 0.2, 0.2, 0.5,
            1.0, 1.0, 0.0,
        ]);
        let u_fluted = words(&[
            0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.5, 0.25, 0.0, 0.0, 1.0,
            0.5, 0.1, 1.0, 0.0, 0.0, 0.25, 0.0, 0.0, 16.0, 16.0, 1.0, 0.0, 0.0, 0.0, 0.0,
        ]);
        let u_dither = words(&[
            8.0, 45.0, 100.0, 16.0, 16.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0,
        ]);
        let u_droste = words(&[1.0, 2.0, 0.5, 0.5, 0.0, 16.0, 16.0, 0.0]);
        let u_ink = words(&[
            1.0, 6.0, 1.2, 1.5, 1.0, 16.0, 16.0, 0.0, 0.08, 0.08, 0.08, 0.96, 0.95, 0.91, 0.0, 0.0,
        ]);
        for (kind, u) in [
            ("gpu-halftone", u_halftone.as_slice()),
            ("gpu-fluted-glass", u_fluted.as_slice()),
            ("gpu-dither", u_dither.as_slice()),
            ("gpu-droste", u_droste.as_slice()),
            ("gpu-ink", u_ink.as_slice()),
        ] {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let pic = chain
                .paint(
                    &gpu.device,
                    &mut enc,
                    &src_16,
                    (16, 16),
                    &[ChainPass::Single { kind, uniforms: u }],
                )
                .unwrap_or_else(|e| panic!("{kind}: {e}"));
            gpu.queue.submit([enc.finish()]);
            let out = read_picture_rgba(&gpu, &pic, 16, 16);
            assert!(
                out.iter().map(|p| p[3]).sum::<f32>() > 1.0,
                "{kind} empty alpha"
            );
        }
    }

    #[test]
    fn data_cache_distinguishes_different_lut_contents_with_same_key_and_extent() {
        let gpu = Gpu::new(true).expect("GPU");
        let chain = EffectChain::new(&gpu.device, wgpu::TextureFormat::Rgba16Float).expect("chain");
        let (_tex, src) =
            upload_rgba16f_picture(&gpu.device, &gpu.queue, 2, 2, &[[0.8, 0.4, 0.2, 1.0]; 4]);
        let uniforms: [f32; 16] = [
            0.0, 0.0, 0.0, 1.0, //
            1.0, 1.0, 1.0, 2.0, //
            0.0, 0.0, 0.0, 0.0, //
            1.0, 1.0, 1.0, 0.0,
        ];
        // Build two 2x2x2 LUTs with identical key & extent: identity vs inverted output.
        let mut identity = Vec::with_capacity(8 * 4);
        let mut inverted = Vec::with_capacity(8 * 4);
        for b in 0..2 {
            for g in 0..2 {
                for r in 0..2 {
                    identity.extend_from_slice(&[
                        f32_to_f16_word(r as f32),
                        f32_to_f16_word(g as f32),
                        f32_to_f16_word(b as f32),
                        f32_to_f16_word(1.0),
                    ]);
                    inverted.extend_from_slice(&[
                        f32_to_f16_word(1.0 - r as f32),
                        f32_to_f16_word(1.0 - g as f32),
                        f32_to_f16_word(1.0 - b as f32),
                        f32_to_f16_word(1.0),
                    ]);
                }
            }
        }

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let p1 = chain
            .apply_look(
                &gpu.device,
                &mut enc,
                &src,
                (2, 2),
                &uniforms,
                ChainDataTexture {
                    dimension: DataBinding::D3,
                    key: "look:same-id:false:100:3d",
                    width: 2,
                    height: 2,
                    depth: 2,
                    rgba16f: &identity,
                },
                None,
            )
            .expect("apply_look 1");
        gpu.queue.submit([enc.finish()]);
        let out1 = read_picture_rgba(&gpu, &p1, 2, 2);

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let p2 = chain
            .apply_look(
                &gpu.device,
                &mut enc,
                &src,
                (2, 2),
                &uniforms,
                ChainDataTexture {
                    dimension: DataBinding::D3,
                    key: "look:same-id:false:100:3d",
                    width: 2,
                    height: 2,
                    depth: 2,
                    rgba16f: &inverted,
                },
                None,
            )
            .expect("apply_look 2");
        gpu.queue.submit([enc.finish()]);
        let out2 = read_picture_rgba(&gpu, &p2, 2, 2);

        assert!(
            (out1[0][0] - 0.8).abs() < 0.02,
            "expected ~0.8, got {:?}",
            out1[0]
        );
        assert!(
            (out2[0][0] - 0.2).abs() < 0.02,
            "expected ~0.2, got {:?}",
            out2[0]
        );
    }
}
