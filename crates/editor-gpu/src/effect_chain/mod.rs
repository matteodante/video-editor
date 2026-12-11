use crate::compositing::Picture;
use crate::input_color::{ColorSpaceRegistry, InputColorPass, InputColorSpace};
use crate::pool::TexturePool;
use crate::working::{self, WorkingFormat};
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataBinding {
    D2,
    D3,
    /// Another layer drawn on the effect's canvas, read texel for texel (it may be a non-filterable format).
    Layer,
}

pub struct EffectShader {
    pub id: &'static str,
    pub source: &'static str,
    pub entry: &'static str,
    pub uniform_size: u64,
    pub data: Option<DataBinding>,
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

const fn layer_fx(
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
        data: Some(DataBinding::Layer),
        compute: false,
    }
}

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
    data_fx(
        "gpu-hue-curves",
        include_str!("wgsl/gpu-hue-curves.wgsl"),
        "hueCurvesFragment",
        16,
        DataBinding::D2,
    ),
    simple(
        "gpu-color-match",
        include_str!("wgsl/gpu-color-match.wgsl"),
        "colorMatchFragment",
        64,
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
        "gpu-luma-key",
        include_str!("wgsl/gpu-luma-key.wgsl"),
        "lumaKeyFragment",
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
        112,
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
    layer_fx(
        "gpu-displacement-map",
        include_str!("wgsl/gpu-displacement-map.wgsl"),
        "displacementMapFragment",
        32,
    ),
    layer_fx(
        "gpu-set-matte",
        include_str!("wgsl/gpu-set-matte.wgsl"),
        "setMatteFragment",
        16,
    ),
    layer_fx(
        "gpu-compound-blur",
        include_str!("wgsl/gpu-compound-blur.wgsl"),
        "compoundBlurFragment",
        16,
    ),
    layer_fx(
        "gpu-calculations",
        include_str!("wgsl/gpu-calculations.wgsl"),
        "calculationsFragment",
        16,
    ),
];

const COLOR_BATCH: &str = include_str!("wgsl/color-batch.wgsl");
const LOOK_PASS: &str = include_str!("wgsl/look-pass.wgsl");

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

pub struct ChainDataTexture<'a> {
    pub dimension: DataBinding,
    pub key: &'a str,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub rgba16f: &'a [u16],
}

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
    /// An effect that reads another layer, drawn on the same canvas as the chain's input.
    Layer {
        kind: &'a str,
        uniforms: &'a [u8],
        layer: &'a Picture,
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
        }) && let Some(entry) = self.entries.remove(pos)
        {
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
                DataBinding::D2 | DataBinding::Layer => wgpu::TextureDimension::D2,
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
        if let Ok(mut mapped) = staging.slice(..).get_mapped_range_mut() {
            mapped.copy_from_slice(&raw);
        }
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
                DataBinding::D2 | DataBinding::Layer => wgpu::TextureViewDimension::D2,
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

pub struct EffectChain {
    format: wgpu::TextureFormat,
    working: WorkingFormat,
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
    working: WorkingFormat,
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
                sample_type: wgpu::TextureSampleType::Float {
                    filterable: dim != DataBinding::Layer,
                },
                view_dimension: match dim {
                    DataBinding::D2 | DataBinding::Layer => wgpu::TextureViewDimension::D2,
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
        source: wgpu::ShaderSource::Wgsl(working::shader_source(working, source)),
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
                format: working::texture_format(working),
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
    working: WorkingFormat,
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
                format: working::texture_format(working),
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
        source: wgpu::ShaderSource::Wgsl(working::shader_source(working, source)),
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

fn look_stage(device: &wgpu::Device, working: WorkingFormat) -> Result<LookStage, String> {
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
        source: wgpu::ShaderSource::Wgsl(working::shader_source(working, LOOK_PASS)),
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
                format: working::texture_format(working),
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
    /// `format` is the format of the pictures the chain returns; `working` is the precision it keeps between its
    /// passes.
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        working: WorkingFormat,
    ) -> Result<Self, String> {
        Self::with_pool(device, format, working, TexturePool::default())
    }

    pub fn with_pool(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        working: WorkingFormat,
        pool: TexturePool,
    ) -> Result<Self, String> {
        Self::with_pool_and_color_spaces(
            device,
            format,
            working,
            pool,
            Arc::new(ColorSpaceRegistry::with_defaults()),
        )
    }

    pub fn with_pool_and_color_spaces(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        working: WorkingFormat,
        pool: TexturePool,
        color_spaces: Arc<ColorSpaceRegistry>,
    ) -> Result<Self, String> {
        enum Built {
            Render(Stage),
            Compute(ComputeStage),
        }
        let built = crate::compile::build_each(EFFECT_SHADERS, |s| {
            if s.compute {
                compute_stage(device, s.id, s.source, s.entry, s.uniform_size, working)
                    .map(Built::Compute)
            } else {
                stage(
                    device,
                    s.id,
                    s.source,
                    s.entry,
                    s.uniform_size,
                    s.data,
                    working,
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
            working,
        )?;
        let look = look_stage(device, working)?;
        let input_color = InputColorPass::new(device, working);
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
            working::texture_format(working),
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
            working,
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

    pub fn color_spaces(&self) -> &Arc<ColorSpaceRegistry> {
        &self.color_spaces
    }

    pub fn set_color_spaces(&mut self, color_spaces: Arc<ColorSpaceRegistry>) {
        self.color_spaces = color_spaces;
    }

    pub fn clear_data_cache(&mut self) {
        self.data_cache
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .clear();
    }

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

    pub fn has(&self, kind: &str) -> bool {
        self.effects.contains_key(kind) || self.compute_effects.contains_key(kind)
    }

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
        if let Ok(mut mapped) = buffer.slice(..).get_mapped_range_mut() {
            mapped.copy_from_slice(&uniform_bytes);
        }
        buffer.unmap();

        let out = self.pool.take(
            device,
            "look picture",
            size,
            working::texture_format(self.working),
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
        let work_fmt = working::texture_format(self.working);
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
                    if let Ok(mut mapped) = b.slice(..).get_mapped_range_mut() {
                        mapped.copy_from_slice(uniforms);
                    }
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

            let mut layer_view = None;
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
                ChainPass::Layer {
                    kind,
                    uniforms,
                    layer,
                } => {
                    let s = self.effects.get(kind).ok_or_else(|| {
                        format!("the effect `{kind}`, which v2 does not draw yet")
                    })?;
                    if s.data != Some(DataBinding::Layer) {
                        return Err(format!("the effect `{kind}` does not read another layer"));
                    }
                    if let Some(t) = layer.texture()
                        && (t.width(), t.height()) != size
                    {
                        return Err(format!(
                            "the effect `{kind}` reads a {}x{} layer on a {}x{} canvas",
                            t.width(),
                            t.height(),
                            size.0,
                            size.1
                        ));
                    }
                    layer_view = Some(layer.level(0));
                    (s, *uniforms, None)
                }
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
                if let Ok(mut mapped) = buffer.slice(..).get_mapped_range_mut() {
                    mapped.copy_from_slice(uniforms);
                }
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
            if let Some(view) = layer_view {
                entries.push(wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(view),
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
            // The cross-layer passes write their output already sanitized.
            if matches!(passes.last(), Some(ChainPass::Layer { .. })) {
                return Ok(Picture::from_pooled(ping));
            }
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

const BATCH_UNIFORM_SIZE: u64 = 16 + 12 * 48;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::Gpu;
    use crate::working::pictures::{read_picture_rgba32f, upload_rgba32f_picture};

    #[test]
    fn every_effect_shader_compiles() {
        let gpu = Gpu::new(true).expect("the GPU");
        let chain = EffectChain::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float16,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(EFFECT_SHADERS.len(), 62);
        assert!(EFFECT_SHADERS.iter().all(|s| chain.has(s.id)));
    }

    #[test]
    fn half_float_effect_chain_preserves_sub_8bit_precision_and_reuses_pool() {
        let gpu = Gpu::new(true).expect("the GPU");
        let pool = TexturePool::default();
        let chain = EffectChain::with_pool(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
            pool.clone(),
        )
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
        let comp = crate::compositing::Compositor::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        );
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
        let comp = crate::compositing::Compositor::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        );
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
        let chain = EffectChain::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        )
        .expect("chain");
        let words =
            |vals: &[f32]| -> Vec<u8> { vals.iter().flat_map(|v| v.to_le_bytes()).collect() };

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

        let mut wheels = [0.0f32; 28];
        wheels[10] = 1.0;
        wheels[11] = 0.5;
        wheels[13] = 1.0;
        wheels[14] = 2.0;
        wheels[17] = 1.0;
        wheels[24] = 50.0;
        wheels[25] = 100.0;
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
            0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 2.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0,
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
        let chain = EffectChain::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        )
        .expect("chain");
        let words =
            |vals: &[f32]| -> Vec<u8> { vals.iter().flat_map(|v| v.to_le_bytes()).collect() };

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

        let u_halftone = words(&[
            0.2, 0.2, 0.2, 1.0, 0.9, 0.9, 0.9, 1.0, 0.5, 1.25, 0.4, 1.0, 0.0, 0.0, 0.2, 0.2, 0.5,
            1.0, 1.0, 0.0,
        ]);
        let u_fluted = words(&[
            0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.5, 0.25, 0.0, 0.0, 1.0,
            0.5, 0.1, 1.0, 0.0, 0.0, 0.25, 0.0, 0.0, 16.0, 16.0, 1.0, 0.0, 0.0, 0.0, 0.0,
        ]);
        let u_dither = words(&[
            8.0, 45.0, 100.0, 16.0, 16.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0588, 0.2196,
            0.0588, 0.0, 0.1882, 0.3843, 0.1882, 0.0, 0.5451, 0.6745, 0.0588, 0.0, 0.6078, 0.7373,
            0.0588, 0.0,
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
        let chain = EffectChain::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        )
        .expect("chain");
        let (_tex, src) =
            upload_rgba16f_picture(&gpu.device, &gpu.queue, 2, 2, &[[0.8, 0.4, 0.2, 1.0]; 4]);
        let uniforms: [f32; 16] = [
            0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 2.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0,
        ];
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

    fn build_color_batch_uniforms(ops: &[(u32, [f32; 4], [f32; 4])]) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(BATCH_UNIFORM_SIZE as usize);
        let count = ops.len() as u32;
        for w in [count, 0u32, 0u32, 0u32] {
            bytes.extend_from_slice(&w.to_le_bytes());
        }
        for i in 0..12 {
            let (kind, v0, v1) = ops.get(i).copied().unwrap_or((0, [0.0; 4], [0.0; 4]));
            for w in [kind, 0u32, 0u32, 0u32] {
                bytes.extend_from_slice(&w.to_le_bytes());
            }
            for f in v0 {
                bytes.extend_from_slice(&f.to_le_bytes());
            }
            for f in v1 {
                bytes.extend_from_slice(&f.to_le_bytes());
            }
        }
        assert_eq!(bytes.len() as u64, BATCH_UNIFORM_SIZE);
        bytes
    }

    #[test]
    fn comp3_nan_traps_and_batch_hdr_parity() {
        let gpu = Gpu::new(true).expect("GPU");
        let chain = EffectChain::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        )
        .expect("chain");
        let words =
            |vals: &[f32]| -> Vec<u8> { vals.iter().flat_map(|v| v.to_le_bytes()).collect() };

        // 1. Chroma key softness = 0 must not NaN
        let mut chroma_px = [[0.0f32; 4]; 16];
        for y in 0..4 {
            for x in 0..4 {
                chroma_px[y * 4 + x] = if x < 2 {
                    [0.0, 1.0, 0.0, 1.0]
                } else {
                    [1.0, 0.0, 0.0, 1.0]
                };
            }
        }
        let (_t, src_chroma) = upload_rgba16f_picture(&gpu.device, &gpu.queue, 4, 4, &chroma_px);
        let u_chroma = words(&[0.0, 1.0, 0.0, 0.2, 0.0, 0.5, 0.0, 0.0]);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let p = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src_chroma,
                (4, 4),
                &[ChainPass::Single {
                    kind: "gpu-chroma-key",
                    uniforms: &u_chroma,
                }],
            )
            .expect("chroma key");
        gpu.queue.submit([enc.finish()]);
        let out = read_picture_rgba(&gpu, &p, 4, 4);
        for px in &out {
            assert!(
                px.iter().all(|v| v.is_finite()),
                "chroma-key softness=0 produced NaN/Inf: {:?}",
                px
            );
        }
        assert!(out[0][3] < 0.01, "green should key out, got {:?}", out[0]);
        assert!(out[3][3] > 0.99, "red should stay opaque, got {:?}", out[3]);

        // 2. Vignette softness = 0 must not NaN
        let (_t, src_white) =
            upload_rgba16f_picture(&gpu.device, &gpu.queue, 4, 4, &[[0.8, 0.6, 0.4, 1.0]; 16]);
        let u_vig = words(&[1.0, 0.5, 0.0, 1.0]);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let p = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src_white,
                (4, 4),
                &[ChainPass::Single {
                    kind: "gpu-vignette",
                    uniforms: &u_vig,
                }],
            )
            .expect("vignette");
        gpu.queue.submit([enc.finish()]);
        for px in &read_picture_rgba(&gpu, &p, 4, 4) {
            assert!(
                px.iter().all(|v| v.is_finite()),
                "vignette softness=0 produced NaN/Inf: {:?}",
                px
            );
        }

        // 3. Levels inputBlack==inputWhite & gamma=0, Exposure gamma=0, and Bulge radius=0
        for (kind, u) in [
            (
                "gpu-levels",
                words(&[0.5, 0.5, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]),
            ),
            ("gpu-exposure", words(&[0.0, 0.0, 0.0, 0.0])),
            ("gpu-bulge", words(&[1.0, 0.0, 0.5, 0.5])),
        ] {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let p = chain
                .paint(
                    &gpu.device,
                    &mut enc,
                    &src_white,
                    (4, 4),
                    &[ChainPass::Single { kind, uniforms: &u }],
                )
                .expect(kind);
            gpu.queue.submit([enc.finish()]);
            for px in &read_picture_rgba(&gpu, &p, 4, 4) {
                assert!(
                    px.iter().all(|v| v.is_finite()),
                    "{kind} degenerate params produced NaN/Inf: {:?}",
                    px
                );
            }
        }

        // 4. Batch exposure gamma=0 + levels inputBlack==inputWhite & gamma=0
        let u_batch_deg = build_color_batch_uniforms(&[
            (3, [0.0, 0.0, 0.0, 0.0], [0.0; 4]),
            (6, [0.5, 0.5, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0]),
        ]);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let p = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src_white,
                (4, 4),
                &[ChainPass::Batch {
                    uniforms: &u_batch_deg,
                }],
            )
            .expect("batch degenerate");
        gpu.queue.submit([enc.finish()]);
        for px in &read_picture_rgba(&gpu, &p, 4, 4) {
            assert!(
                px.iter().all(|v| v.is_finite()),
                "color-batch degenerate params produced NaN/Inf: {:?}",
                px
            );
        }

        // 5. Batch vs sequential single-pass parity on HDR Rgba16Float (> 1.0)
        let (_t, src_hdr) =
            upload_rgba16f_picture(&gpu.device, &gpu.queue, 4, 4, &[[1.4, 0.6, 0.2, 1.0]; 16]);
        let u_bright = words(&[0.2, 0.0, 0.0, 0.0]);
        let u_gray = words(&[0.5, 0.0, 0.0, 0.0]);
        let u_batch = build_color_batch_uniforms(&[
            (1, [0.2, 0.0, 0.0, 0.0], [0.0; 4]),
            (9, [0.5, 0.0, 0.0, 0.0], [0.0; 4]),
        ]);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let seq_pic = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src_hdr,
                (4, 4),
                &[
                    ChainPass::Single {
                        kind: "gpu-brightness",
                        uniforms: &u_bright,
                    },
                    ChainPass::Single {
                        kind: "gpu-grayscale",
                        uniforms: &u_gray,
                    },
                ],
            )
            .expect("seq");
        gpu.queue.submit([enc.finish()]);
        let seq_out = read_picture_rgba(&gpu, &seq_pic, 4, 4)[0];

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let batch_pic = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src_hdr,
                (4, 4),
                &[ChainPass::Batch { uniforms: &u_batch }],
            )
            .expect("batch");
        gpu.queue.submit([enc.finish()]);
        let batch_out = read_picture_rgba(&gpu, &batch_pic, 4, 4)[0];

        for c in 0..4 {
            assert!(
                (seq_out[c] - batch_out[c]).abs() < 0.005,
                "HDR batch vs sequential diverged on channel {c}: seq={:?} batch={:?}",
                seq_out,
                batch_out
            );
        }
        assert!(
            batch_out[0] > 1.15,
            "HDR > 1.0 headroom should be preserved in Rgba16Float color passes, got {:?}",
            batch_out
        );

        // Also check grayscale + invert parity on HDR
        let u_batch_gi = build_color_batch_uniforms(&[
            (9, [0.5, 0.0, 0.0, 0.0], [0.0; 4]),
            (5, [0.0; 4], [0.0; 4]),
        ]);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let seq_gi = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src_hdr,
                (4, 4),
                &[
                    ChainPass::Single {
                        kind: "gpu-grayscale",
                        uniforms: &u_gray,
                    },
                    ChainPass::Single {
                        kind: "gpu-invert",
                        uniforms: &[],
                    },
                ],
            )
            .expect("seq gi");
        gpu.queue.submit([enc.finish()]);
        let seq_gi_out = read_picture_rgba(&gpu, &seq_gi, 4, 4)[0];

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let batch_gi = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src_hdr,
                (4, 4),
                &[ChainPass::Batch {
                    uniforms: &u_batch_gi,
                }],
            )
            .expect("batch gi");
        gpu.queue.submit([enc.finish()]);
        let batch_gi_out = read_picture_rgba(&gpu, &batch_gi, 4, 4)[0];

        for c in 0..4 {
            assert!(
                (seq_gi_out[c] - batch_gi_out[c]).abs() < 0.005,
                "HDR grayscale+invert batch vs sequential diverged on channel {c}: seq={:?} batch={:?}",
                seq_gi_out,
                batch_gi_out
            );
        }
    }

    #[test]
    fn comp4_premul_blurs_sharpen_gaussian_units_and_glow_alpha() {
        let gpu = Gpu::new(true).expect("GPU");
        let chain = EffectChain::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        )
        .expect("chain");
        let words =
            |vals: &[f32]| -> Vec<u8> { vals.iter().flat_map(|v| v.to_le_bytes()).collect() };

        // 1. White-on-transparent edge must not produce dark halos in any blur
        let mut half_white = [[0.0f32; 4]; 16 * 16];
        for y in 0..16 {
            for x in 0..16 {
                half_white[y * 16 + x] = if x < 8 {
                    [1.0, 1.0, 1.0, 1.0]
                } else {
                    [0.0, 0.0, 0.0, 0.0]
                };
            }
        }
        let (_t, src_edge) = upload_rgba16f_picture(&gpu.device, &gpu.queue, 16, 16, &half_white);
        let blur_cases: [(&str, Vec<u8>); 5] = [
            ("gpu-gaussian-blur", words(&[3.0, 16.0, 16.0, 3.0])),
            ("gpu-box-blur", words(&[2.0, 16.0, 16.0, 0.0])),
            (
                "gpu-motion-blur",
                words(&[0.25, 0.0, 360.0, 16.0, 0.25, 0.0, 0.0, 0.0]),
            ),
            ("gpu-radial-blur", words(&[0.8, 0.75, 0.5, 16.0])),
            ("gpu-zoom-blur", words(&[0.8, 0.75, 0.5, 16.0])),
        ];
        for (kind, u) in &blur_cases {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let pic = chain
                .paint(
                    &gpu.device,
                    &mut enc,
                    &src_edge,
                    (16, 16),
                    &[ChainPass::Single { kind, uniforms: u }],
                )
                .expect(kind);
            gpu.queue.submit([enc.finish()]);
            let out = read_picture_rgba(&gpu, &pic, 16, 16);
            let mut saw_partial = false;
            for (i, px) in out.iter().enumerate() {
                if px[3] > 0.05 && px[3] < 0.95 {
                    saw_partial = true;
                    assert!(
                        px[0] > 0.95 && px[1] > 0.95 && px[2] > 0.95,
                        "{kind} pixel {i} had dark premul halo: {:?}",
                        px
                    );
                }
            }
            assert!(
                saw_partial,
                "{kind} did not produce any semi-transparent edge pixels"
            );
        }

        // 2. Sharpen on uniform gray over transparent must not create bright edge halo
        let mut half_gray = [[0.0f32; 4]; 16 * 16];
        for y in 0..16 {
            for x in 0..16 {
                half_gray[y * 16 + x] = if x < 8 {
                    [0.5, 0.5, 0.5, 1.0]
                } else {
                    [0.0, 0.0, 0.0, 0.0]
                };
            }
        }
        let (_t, src_gray) = upload_rgba16f_picture(&gpu.device, &gpu.queue, 16, 16, &half_gray);
        let u_sharp = words(&[2.0, 1.0, 16.0, 16.0]);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let sharp_pic = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src_gray,
                (16, 16),
                &[ChainPass::Single {
                    kind: "gpu-sharpen",
                    uniforms: &u_sharp,
                }],
            )
            .expect("sharpen");
        gpu.queue.submit([enc.finish()]);
        let sharp_out = read_picture_rgba(&gpu, &sharp_pic, 16, 16);
        let edge_px = sharp_out[8 * 16 + 7];
        assert!(
            (edge_px[0] - 0.5).abs() < 0.02,
            "sharpen created halo at alpha boundary: {:?}",
            edge_px
        );

        // 3. Gaussian blur distSq must be in pixel units matching sigma = radius / 3
        let mut impulse = [[0.0f32, 0.0, 0.0, 1.0]; 32 * 32];
        impulse[16 * 32 + 16] = [1.0, 1.0, 1.0, 1.0];
        let (_t, src_imp) = upload_rgba16f_picture(&gpu.device, &gpu.queue, 32, 32, &impulse);
        // radius = 12 => sigma = 4 px; samples = 4 => step = 3 px.
        // At 6 px from center (tap x=2), true Gaussian ratio = exp(-36 / 32) ~= 0.325.
        // Broken tap-index distSq gave exp(-4 / 32) ~= 0.882.
        let u_gauss = words(&[12.0, 32.0, 32.0, 4.0]);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let g_pic = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src_imp,
                (32, 32),
                &[ChainPass::Single {
                    kind: "gpu-gaussian-blur",
                    uniforms: &u_gauss,
                }],
            )
            .expect("gaussian");
        gpu.queue.submit([enc.finish()]);
        let g_out = read_picture_rgba(&gpu, &g_pic, 32, 32);
        let center_val = g_out[16 * 32 + 16][0];
        let off6_val = g_out[16 * 32 + 22][0];
        let ratio = off6_val / center_val.max(1e-6);
        let expected_ratio = (-36.0f32 / 32.0).exp();
        assert!(
            (ratio - expected_ratio).abs() < 0.08,
            "gaussian 6px/center ratio expected ~{expected_ratio:.3}, got {ratio:.3} (center={center_val}, off6={off6_val})"
        );

        // 4. Glow over transparency must expand output alpha so outer bloom renders
        let mut dot_trans = [[0.0f32; 4]; 8 * 8];
        dot_trans[3 * 8 + 3] = [1.0, 1.0, 1.0, 1.0];
        let (_t, src_dot_t) = upload_rgba16f_picture(&gpu.device, &gpu.queue, 8, 8, &dot_trans);
        let u_glow = words(&[1.5, 0.5, 0.12, 0.5, 8.0, 8.0, 4.0, 16.0]);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let glow_pic = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src_dot_t,
                (8, 8),
                &[ChainPass::Single {
                    kind: "gpu-glow",
                    uniforms: &u_glow,
                }],
            )
            .expect("glow");
        gpu.queue.submit([enc.finish()]);
        let glow_out = read_picture_rgba(&gpu, &glow_pic, 8, 8);
        let neighbor = glow_out[3 * 8 + 4];
        assert!(
            neighbor[3] > 0.02 && neighbor[0] * neighbor[3] > 0.02,
            "glow outer bloom over transparent pixel was clipped: {:?}",
            neighbor
        );
    }

    #[test]
    fn float32_chains_keep_super_whites_through_blur_and_glow() {
        // 4 + 1/1024 is exact in f32 and rounds to 4.0 in f16 (whose step at 4 is 1/256), so a float32 chain that
        // keeps it to 1e-4 kept its working pictures in Rgba32Float from end to end.
        const SUPER: f32 = 4.0 + 1.0 / 1024.0;
        let gpu = Gpu::new(true).expect("the GPU");
        let (w, h) = (16u32, 8u32);
        let edge: Vec<[f32; 4]> = (0..w * h)
            .map(|i| {
                if i % w < w / 2 {
                    [SUPER, SUPER, SUPER, 1.0]
                } else {
                    [0.0, 0.0, 0.0, 1.0]
                }
            })
            .collect();
        let words =
            |vals: &[f32]| -> Vec<u8> { vals.iter().flat_map(|v| v.to_le_bytes()).collect() };
        // radius 3 (sigma 1 px): pixels 4+ px from the edge only see the plate.
        let blur = words(&[3.0, w as f32, h as f32, 3.0]);
        // Every ring of the glow stays on the plate at x = 0, so the glow there doubles it: plate + plate * amount * 2.
        let glow = words(&[0.5, 0.5, 0.12, 0.5, w as f32, h as f32, 4.0, 16.0]);
        let cases: [(&str, &[u8], f32); 2] = [
            ("gpu-gaussian-blur", &blur, SUPER),
            ("gpu-glow", &glow, 2.0 * SUPER),
        ];

        let float32 = EffectChain::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
        )
        .expect("float32 chain");
        let (_t, src) = upload_rgba32f_picture(&gpu.device, &gpu.queue, w, h, &edge);
        for (kind, uniforms, plate) in cases {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let pic = float32
                .paint(
                    &gpu.device,
                    &mut enc,
                    &src,
                    (w, h),
                    &[ChainPass::Single { kind, uniforms }],
                )
                .expect(kind);
            gpu.queue.submit([enc.finish()]);
            let out = read_picture_rgba32f(&gpu, &pic, w, h);
            for y in 0..h as usize {
                let far = out[y * w as usize];
                assert!(
                    far[..3].iter().all(|c| (c - plate).abs() < 1e-4),
                    "{kind} float32 far pixel row {y}: {far:?}, expected {plate}"
                );
                let spill = out[y * w as usize + w as usize / 2];
                assert!(
                    spill[0] > 1.0 && spill[0] < plate,
                    "{kind} float32 spill past the edge row {y}: {spill:?}"
                );
            }
        }

        // The same plate through the default half-float chain lands on f16's 4.0 (8.0 for the glow), the precision
        // the float32 chain above does not drop.
        let float16 = EffectChain::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        )
        .expect("float16 chain");
        let (_t, src16) = upload_rgba16f_picture(&gpu.device, &gpu.queue, w, h, &edge);
        for (kind, uniforms, plate) in cases {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let pic = float16
                .paint(
                    &gpu.device,
                    &mut enc,
                    &src16,
                    (w, h),
                    &[ChainPass::Single { kind, uniforms }],
                )
                .expect(kind);
            gpu.queue.submit([enc.finish()]);
            let far = read_picture_rgba(&gpu, &pic, w, h)[0];
            let f16_plate = if plate > 5.0 { 8.0 } else { 4.0 };
            assert_eq!(far[0], f16_plate, "{kind} float16 far pixel: {far:?}");
        }
    }

    #[test]
    fn float32_curves_and_levels_carry_values_above_one_where_float16_clips_them() {
        let gpu = Gpu::new(true).expect("the GPU");
        let words =
            |vals: &[f32]| -> Vec<u8> { vals.iter().flat_map(|v| v.to_le_bytes()).collect() };
        // An identity curve whose slopes at 1.0 (alpha of the last three texels: red, green, blue from the end) are
        // 1, 0 and 0.5: a float32 project continues each channel past 1.0 along its own slope.
        let one = f32_to_f16_word(1.0);
        let mut curve = Vec::with_capacity(256 * 4);
        for i in 0..256usize {
            let v = f32_to_f16_word(i as f32 / 255.0);
            let slope = match 255 - i {
                0 => one,
                1 => f32_to_f16_word(0.0),
                2 => f32_to_f16_word(0.5),
                _ => one,
            };
            curve.extend_from_slice(&[v, v, v, slope]);
        }
        let plate = [[2.5f32, 2.5, 2.5, 1.0]; 16];
        let curves = |chain: &EffectChain, src: &Picture| {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let pic = chain
                .paint(
                    &gpu.device,
                    &mut enc,
                    src,
                    (4, 4),
                    &[ChainPass::Data {
                        kind: "gpu-curves",
                        uniforms: &[],
                        data: ChainDataTexture {
                            dimension: DataBinding::D2,
                            key: "test:identity-with-slopes",
                            width: 256,
                            height: 1,
                            depth: 1,
                            rgba16f: &curve,
                        },
                    }],
                )
                .expect("curves");
            gpu.queue.submit([enc.finish()]);
            pic
        };
        // Levels with input white at 0.5 doubles the plate: 5.0 in float32, 1.0 in float16.
        let levels_uniforms = words(&[0.0, 0.5, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
        let levels = |chain: &EffectChain, src: &Picture| {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let pic = chain
                .paint(
                    &gpu.device,
                    &mut enc,
                    src,
                    (4, 4),
                    &[ChainPass::Single {
                        kind: "gpu-levels",
                        uniforms: &levels_uniforms,
                    }],
                )
                .expect("levels");
            gpu.queue.submit([enc.finish()]);
            pic
        };

        let float32 = EffectChain::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
        )
        .expect("float32 chain");
        let (_t, src) = upload_rgba32f_picture(&gpu.device, &gpu.queue, 4, 4, &plate);
        let got = read_picture_rgba32f(&gpu, &curves(&float32, &src), 4, 4)[5];
        let near = |a: f32, b: f32| (a - b).abs() < 2e-3;
        assert!(
            near(got[0], 2.5) && near(got[1], 1.0) && near(got[2], 1.75),
            "float32 curves above 1.0: {got:?}"
        );
        let got = read_picture_rgba32f(&gpu, &levels(&float32, &src), 4, 4)[5];
        assert!(near(got[0], 5.0), "float32 levels above 1.0: {got:?}");

        let float16 = EffectChain::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        )
        .expect("float16 chain");
        let (_t, src16) = upload_rgba16f_picture(&gpu.device, &gpu.queue, 4, 4, &plate);
        let got = read_picture_rgba(&gpu, &curves(&float16, &src16), 4, 4)[5];
        assert!(
            got[..3].iter().all(|c| near(*c, 1.0)),
            "float16 curves clip at 1.0: {got:?}"
        );
        let got = read_picture_rgba(&gpu, &levels(&float16, &src16), 4, 4)[5];
        assert!(near(got[0], 1.0), "float16 levels clip at 1.0: {got:?}");
    }

    #[test]
    fn comp8_look_pass_separates_shaper_and_3d_lut_domains() {
        let gpu = Gpu::new(true).expect("GPU");
        let chain = EffectChain::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        )
        .expect("chain");
        // Linear 1D shaper mapping [0, 2] -> [0, 1] and 2x2x2 identity 3D LUT over [0, 1]
        let mut shaper_words = Vec::with_capacity(1024 * 4);
        for i in 0..1024 {
            let t = i as f32 / 1023.0;
            let v = f32_to_f16_word(t);
            let one = f32_to_f16_word(1.0);
            shaper_words.extend_from_slice(&[v, v, v, one]);
        }
        let mut grid_words = Vec::with_capacity(8 * 4);
        for b in 0..2 {
            for g in 0..2 {
                for r in 0..2 {
                    grid_words.extend_from_slice(&[
                        f32_to_f16_word(r as f32),
                        f32_to_f16_word(g as f32),
                        f32_to_f16_word(b as f32),
                        f32_to_f16_word(1.0),
                    ]);
                }
            }
        }
        let look_u: [f32; 16] = [
            0.0, 0.0, 0.0, 1.0, // gridMin + intensity=1
            1.0, 1.0, 1.0, 2.0, // gridMax + size=2
            0.0, 0.0, 0.0, 1.0, // shaperMin + hasShaper=1
            2.0, 2.0, 2.0, 0.0, // shaperMax
        ];
        let (_t, src) =
            upload_rgba16f_picture(&gpu.device, &gpu.queue, 2, 2, &[[2.0, 1.0, 0.5, 1.0]; 4]);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let out_pic = chain
            .apply_look(
                &gpu.device,
                &mut enc,
                &src,
                (2, 2),
                &look_u,
                ChainDataTexture {
                    dimension: DataBinding::D3,
                    key: "test:comp8-3d",
                    width: 2,
                    height: 2,
                    depth: 2,
                    rgba16f: &grid_words,
                },
                Some(ChainDataTexture {
                    dimension: DataBinding::D2,
                    key: "test:comp8-shaper",
                    width: 1024,
                    height: 1,
                    depth: 1,
                    rgba16f: &shaper_words,
                }),
            )
            .expect("apply_look");
        gpu.queue.submit([enc.finish()]);
        let out = read_picture_rgba(&gpu, &out_pic, 2, 2)[0];
        assert!(
            (out[0] - 1.0).abs() < 0.02
                && (out[1] - 0.5).abs() < 0.02
                && (out[2] - 0.25).abs() < 0.02,
            "expected [1.0, 0.5, 0.25], got {:?}",
            out
        );

        // Zero-range domain must never produce NaN
        let zero_range_u: [f32; 16] = [
            0.5, 0.5, 0.5, 1.0, 0.5, 0.5, 0.5, 2.0, 0.5, 0.5, 0.5, 1.0, 0.5, 0.5, 0.5, 0.0,
        ];
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let out_zero = chain
            .apply_look(
                &gpu.device,
                &mut enc,
                &src,
                (2, 2),
                &zero_range_u,
                ChainDataTexture {
                    dimension: DataBinding::D3,
                    key: "test:comp8-3d",
                    width: 2,
                    height: 2,
                    depth: 2,
                    rgba16f: &grid_words,
                },
                Some(ChainDataTexture {
                    dimension: DataBinding::D2,
                    key: "test:comp8-shaper",
                    width: 1024,
                    height: 1,
                    depth: 1,
                    rgba16f: &shaper_words,
                }),
            )
            .expect("apply_look zero range");
        gpu.queue.submit([enc.finish()]);
        let out_z = read_picture_rgba(&gpu, &out_zero, 2, 2)[0];
        assert!(
            out_z.iter().all(|v| v.is_finite()),
            "zero-range look pass produced non-finite: {:?}",
            out_z
        );
    }

    /// Runs the cross-layer effect `kind` over the `w`x`h` `input`, reading `layer` as its other layer.
    fn cross_layer(
        kind: &str,
        uniforms: &[f32],
        (w, h): (u32, u32),
        input: &[[f32; 4]],
        layer: &[[f32; 4]],
    ) -> Vec<[f32; 4]> {
        let gpu = Gpu::new(true).expect("the GPU");
        let chain = EffectChain::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        )
        .expect("chain");
        let (_input_tex, input) = upload_rgba16f_picture(&gpu.device, &gpu.queue, w, h, input);
        let (_layer_tex, layer) = upload_rgba16f_picture(&gpu.device, &gpu.queue, w, h, layer);
        let uniforms: Vec<u8> = uniforms.iter().flat_map(|v| v.to_le_bytes()).collect();
        let passes = [ChainPass::Layer {
            kind,
            uniforms: &uniforms,
            layer: &layer,
        }];
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let out = chain
            .paint(&gpu.device, &mut enc, &input, (w, h), &passes)
            .unwrap_or_else(|e| panic!("{e}"));
        gpu.queue.submit([enc.finish()]);
        read_picture_rgba(&gpu, &out, w, h)
    }

    fn near(got: [f32; 4], want: [f32; 4], tolerance: f32) -> bool {
        got.iter()
            .zip(want)
            .all(|(g, w)| (g - w).abs() <= tolerance)
    }

    #[test]
    fn a_displacement_map_shifts_by_the_other_layers_luminance_and_reads_transparent_as_no_shift() {
        // A ramp, 16 px wide; the map shifts by (lum - 0.5) * 2 * 2 px horizontally, nothing vertically.
        let ramp: Vec<[f32; 4]> = (0..16 * 2)
            .map(|i| {
                let v = (i % 16) as f32 / 16.0;
                [v, v, v, 1.0]
            })
            .collect();
        let params = |wrap: f32| [0.0, 5.0, 2.0, 2.0, 16.0, 2.0, wrap, 0.0];
        let white = vec![[1.0; 4]; 32];
        let shifted = cross_layer("gpu-displacement-map", &params(0.0), (16, 2), &ramp, &white);
        for x in 0..14 {
            assert!(
                near(shifted[x], ramp[x + 2], 2e-3),
                "x {x}: {:?}",
                shifted[x]
            );
        }
        assert!(
            near(shifted[14], [0.0; 4], 1e-6),
            "past the edge without wrap: transparent"
        );
        let wrapped = cross_layer("gpu-displacement-map", &params(1.0), (16, 2), &ramp, &white);
        assert!(
            near(wrapped[15], ramp[1], 2e-3),
            "wrapped around: {:?}",
            wrapped[15]
        );
        for map in [vec![[0.0; 4]; 32], vec![[0.5, 0.5, 0.5, 1.0]; 32]] {
            let still = cross_layer("gpu-displacement-map", &params(0.0), (16, 2), &ramp, &map);
            assert!(
                (0..16).all(|x| near(still[x], ramp[x], 2e-3)),
                "transparent or 50 % grey: no shift"
            );
        }
    }

    #[test]
    fn set_matte_takes_the_chosen_channel_of_the_other_layer_as_alpha() {
        let red = vec![[1.0, 0.0, 0.0, 1.0]; 4];
        let half: Vec<[f32; 4]> = (0..4)
            .map(|x| if x < 2 { [1.0; 4] } else { [0.0; 4] })
            .collect();
        let alpha = cross_layer("gpu-set-matte", &[0.0, 0.0, 0.0, 0.0], (4, 1), &red, &half);
        assert!(
            near(alpha[0], red[0], 2e-3) && near(alpha[3], [0.0; 4], 1e-6),
            "{alpha:?}"
        );
        let inverted = cross_layer("gpu-set-matte", &[0.0, 1.0, 0.0, 0.0], (4, 1), &red, &half);
        assert!(near(inverted[0], [0.0; 4], 1e-6) && near(inverted[3], red[0], 2e-3));
        let grey = vec![[0.25, 0.25, 0.25, 1.0]; 4];
        let lum = cross_layer("gpu-set-matte", &[1.0, 0.0, 0.0, 0.0], (4, 1), &red, &grey);
        assert!(near(lum[1], [1.0, 0.0, 0.0, 0.25], 2e-3), "{:?}", lum[1]);
        // A translucent matte layer reads premultiplied: white at half alpha is a luminance of 0.5.
        let veil = vec![[1.0, 1.0, 1.0, 0.5]; 4];
        let lum = cross_layer("gpu-set-matte", &[1.0, 0.0, 0.0, 0.0], (4, 1), &red, &veil);
        assert!(near(lum[1], [1.0, 0.0, 0.0, 0.5], 2e-3), "{:?}", lum[1]);
    }

    #[test]
    fn cross_layer_passes_read_and_write_straight_colour() {
        // White at half alpha over 50 % grey is 0.75: a shift of (0.75 - 0.5) * 2 * 2 = 1 px.
        let ramp: Vec<[f32; 4]> = (0..16 * 2)
            .map(|i| {
                let v = (i % 16) as f32 / 16.0;
                [v, v, v, 1.0]
            })
            .collect();
        let veil = vec![[1.0, 1.0, 1.0, 0.5]; 32];
        let params = [0.0, 5.0, 2.0, 2.0, 16.0, 2.0, 0.0, 0.0];
        let shifted = cross_layer("gpu-displacement-map", &params, (16, 2), &ramp, &veil);
        assert!(
            (0..15).all(|x| near(shifted[x], ramp[x + 1], 2e-3)),
            "{:?}",
            &shifted[..4]
        );
        // A white edge on transparent blurs to translucent white, not to a dark fringe.
        let (w, h) = (16, 4);
        let edge: Vec<[f32; 4]> = (0..w * h)
            .map(|i| if i % w < w / 2 { [1.0; 4] } else { [0.0; 4] })
            .collect();
        let bright = vec![[1.0; 4]; (w * h) as usize];
        let blurred = cross_layer(
            "gpu-compound-blur",
            &[3.0, w as f32, h as f32, 0.0],
            (w, h),
            &edge,
            &bright,
        );
        let partial: Vec<_> = blurred
            .iter()
            .filter(|p| p[3] > 0.05 && p[3] < 0.95)
            .collect();
        assert!(!partial.is_empty(), "the edge blurs");
        assert!(
            partial
                .iter()
                .all(|p| p[0] > 0.99 && p[1] > 0.99 && p[2] > 0.99),
            "{partial:?}"
        );
        // Translucent red under translucent blue, Normal: alpha 0.75, colour a third red and two thirds blue.
        let red = vec![[1.0, 0.0, 0.0, 0.5]; 2];
        let blue = vec![[0.0, 0.0, 1.0, 0.5]; 2];
        let over = cross_layer(
            "gpu-calculations",
            &[0.0, 1.0, 0.0, 0.0],
            (2, 1),
            &red,
            &blue,
        );
        assert!(
            near(over[0], [1.0 / 3.0, 0.0, 2.0 / 3.0, 0.75], 2e-3),
            "{:?}",
            over[0]
        );
        let clear = vec![[0.0; 4]; 2];
        let kept = cross_layer(
            "gpu-calculations",
            &[0.0, 1.0, 0.0, 0.0],
            (2, 1),
            &red,
            &clear,
        );
        assert_eq!(kept[0], red[0], "nothing over it leaves the layer as it is");
    }

    #[test]
    fn a_chain_ending_in_a_cross_layer_pass_needs_no_sanitizing_pass() {
        // The chain returns the last cross-layer pass's output as it is: each pass holds alpha to 1 and clears what
        // is transparent itself, on its displaced, matted, blended and passed-through pixels alike.
        let over = vec![[0.2, 0.4, 0.6, 1.5]; 2];
        let held = [0.2, 0.4, 0.6, 1.0];
        let opaque = vec![[1.0; 4]; 2];
        let clear = vec![[0.0; 4]; 2];
        let grey = vec![[0.5, 0.5, 0.5, 1.0]; 2];
        let displaced = cross_layer(
            "gpu-displacement-map",
            &[0.0, 5.0, 2.0, 2.0, 2.0, 1.0, 0.0, 0.0],
            (2, 1),
            &over,
            &grey,
        );
        let matted = cross_layer("gpu-set-matte", &[0.0; 4], (2, 1), &over, &opaque);
        let passed = cross_layer(
            "gpu-calculations",
            &[0.0, 1.0, 0.0, 0.0],
            (2, 1),
            &over,
            &clear,
        );
        let unblurred = cross_layer(
            "gpu-compound-blur",
            &[3.0, 2.0, 1.0, 0.0],
            (2, 1),
            &over,
            &clear,
        );
        for (name, got) in [
            ("displaced", displaced[0]),
            ("matted", matted[0]),
            ("passed through", passed[0]),
            ("not blurred", unblurred[0]),
        ] {
            assert!(near(got, held, 2e-3), "{name}: {got:?}");
        }
        let cleared = cross_layer("gpu-set-matte", &[0.0; 4], (2, 1), &over, &clear);
        assert_eq!(
            cleared[0], [0.0; 4],
            "matted out: nothing left, colour included"
        );
    }

    #[test]
    fn compound_blur_blurs_where_the_other_layer_is_bright_and_leaves_dark_areas_sharp() {
        // Alternating black and white columns; the map is black on the left half and white on the right.
        let (w, h) = (32, 8);
        let stripes: Vec<[f32; 4]> = (0..w * h)
            .map(|i| {
                if i % 2 == 0 {
                    [1.0; 4]
                } else {
                    [0.0, 0.0, 0.0, 1.0]
                }
            })
            .collect();
        let map: Vec<[f32; 4]> = (0..w * h)
            .map(|i| {
                if i % w < w / 2 {
                    [0.0, 0.0, 0.0, 1.0]
                } else {
                    [1.0; 4]
                }
            })
            .collect();
        let params = |invert: f32| [6.0, w as f32, h as f32, invert];
        let blurred = cross_layer("gpu-compound-blur", &params(0.0), (w, h), &stripes, &map);
        let at = |img: &[[f32; 4]], x: u32| img[(4 * w + x) as usize];
        assert!(near(at(&blurred, 4), [1.0; 4], 2e-3), "dark map: sharp");
        let soft = at(&blurred, 24)[0];
        assert!(
            soft > 0.2 && soft < 0.8,
            "bright map: blurred to grey, got {soft}"
        );
        let inverted = cross_layer("gpu-compound-blur", &params(1.0), (w, h), &stripes, &map);
        let soft = at(&inverted, 4)[0];
        assert!(
            soft > 0.2 && soft < 0.8,
            "inverted: the dark half blurs, got {soft}"
        );
        assert!(
            near(at(&inverted, 24), [1.0; 4], 2e-3),
            "inverted: the bright half stays sharp"
        );
    }

    #[test]
    fn calculations_blends_the_other_layer_over_this_one_by_its_mode_and_opacity() {
        let base = vec![[0.5, 0.5, 0.5, 1.0]; 2];
        let other = vec![[0.5, 0.25, 1.0, 1.0]; 2];
        let multiply = cross_layer(
            "gpu-calculations",
            &[2.0, 1.0, 0.0, 0.0],
            (2, 1),
            &base,
            &other,
        );
        assert!(
            near(multiply[0], [0.25, 0.125, 0.5, 1.0], 2e-3),
            "{:?}",
            multiply[0]
        );
        let normal_half = cross_layer(
            "gpu-calculations",
            &[0.0, 0.5, 0.0, 0.0],
            (2, 1),
            &base,
            &other,
        );
        assert!(
            near(normal_half[0], [0.5, 0.375, 0.75, 1.0], 2e-3),
            "{:?}",
            normal_half[0]
        );
        // Over a transparent pixel the other layer shows, unless this layer's transparency is preserved.
        let clear = vec![[0.0; 4]; 2];
        let shown = cross_layer(
            "gpu-calculations",
            &[0.0, 1.0, 0.0, 0.0],
            (2, 1),
            &clear,
            &other,
        );
        assert!(near(shown[0], other[0], 2e-3), "{:?}", shown[0]);
        let kept = cross_layer(
            "gpu-calculations",
            &[0.0, 1.0, 1.0, 0.0],
            (2, 1),
            &clear,
            &other,
        );
        assert!(near(kept[0], [0.0; 4], 1e-6), "{:?}", kept[0]);
    }

    fn test_f32_to_f16(value: f32) -> u16 {
        let bits = value.to_bits();
        let sign = ((bits >> 16) & 0x8000) as u16;
        let exp = ((bits >> 23) & 0xff) as i32;
        let frac = bits & 0x7f_ffff;
        if exp == 0xff {
            return sign
                | 0x7c00
                | if frac == 0 {
                    0
                } else {
                    ((frac >> 13) as u16).max(1)
                };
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

    fn cpu_f64_rgb2hsv_hdr(c: [f64; 3]) -> [f64; 3] {
        let r = c[0].max(0.0);
        let g = c[1].max(0.0);
        let b = c[2].max(0.0);
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let d = max_c - min_c;
        let mut h = 0.0;
        if d > 1.0e-6 {
            if (max_c - r).abs() <= 1.0e-15 {
                h = (g - b) / d + if g < b { 6.0 } else { 0.0 };
            } else if (max_c - g).abs() <= 1.0e-15 {
                h = (b - r) / d + 2.0;
            } else {
                h = (r - g) / d + 4.0;
            }
            h = (h / 6.0).rem_euclid(1.0);
        }
        let s = if max_c > 1.0e-6 { d / max_c } else { 0.0 };
        [h, s, max_c]
    }

    fn cpu_f64_hsv2rgb_hdr(c: [f64; 3]) -> [f64; 3] {
        let [h, s, v] = c;
        let k = [1.0, 2.0 / 3.0, 1.0 / 3.0];
        let mut out = [0.0; 3];
        for i in 0..3 {
            let p = (((h + k[i]).rem_euclid(1.0)) * 6.0 - 3.0).abs();
            let q = (p - 1.0).clamp(0.0, 1.0);
            out[i] = v * (1.0 + (q - 1.0) * s);
        }
        out
    }

    fn cpu_f64_smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
        let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    #[allow(clippy::too_many_arguments)]
    fn cpu_f64_hue_curves_oracle(
        rgb: [f64; 3],
        hue_vs_sat: &[f64; 257],
        hue_vs_hue: &[f64; 257],
        hue_vs_luma: &[f64; 257],
        luma_vs_sat: &[f64; 257],
        sat_vs_sat: &[f64; 257],
        strength: f64,
    ) -> [f64; 3] {
        let orig = [rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0)];
        let hsv = cpu_f64_rgb2hsv_hdr(orig);
        let luma = 0.2126 * orig[0] + 0.7152 * orig[1] + 0.0722 * orig[2];

        let sample_lut = |lut: &[f64; 257], t: f64| -> f64 {
            let pos = t.clamp(0.0, 1.0) * 256.0;
            let base = pos.floor();
            let i0 = (base as usize).min(256);
            let i1 = (i0 + 1).min(256);
            let f = pos - base;
            lut[i0] * (1.0 - f) + lut[i1] * f
        };

        let hs_d = sample_lut(hue_vs_sat, hsv[0].rem_euclid(1.0)) - 0.5;
        let hh_d = sample_lut(hue_vs_hue, hsv[0].rem_euclid(1.0)) - 0.5;
        let hl_d = sample_lut(hue_vs_luma, hsv[0].rem_euclid(1.0)) - 0.5;
        let ls_d = sample_lut(luma_vs_sat, luma.clamp(0.0, 1.0)) - 0.5;
        let ss_d = sample_lut(sat_vs_sat, hsv[1].clamp(0.0, 1.0)) - 0.5;

        let chroma_mask = cpu_f64_smoothstep(0.0, 0.05, hsv[1]);
        let new_h = (hsv[0] + hh_d * chroma_mask).rem_euclid(1.0);
        let hue_sat_mult = 1.0 + hs_d * 2.0 * chroma_mask;
        let new_s =
            (hsv[1] * hue_sat_mult * (1.0 + ls_d * 2.0) * (1.0 + ss_d * 2.0)).clamp(0.0, 1.0);

        let mut graded = cpu_f64_hsv2rgb_hdr([new_h, new_s, hsv[2]]);
        let luma_gain = 2.0f64.powf(hl_d * 2.0 * chroma_mask);
        for ch in &mut graded {
            *ch *= luma_gain;
        }
        let k = strength.clamp(0.0, 1.0);
        [
            (orig[0] + (graded[0] - orig[0]) * k).max(0.0),
            (orig[1] + (graded[1] - orig[1]) * k).max(0.0),
            (orig[2] + (graded[2] - orig[2]) * k).max(0.0),
        ]
    }

    fn pack_hue_curves_lut_rgba16f(
        hue_vs_sat: &[f64; 257],
        hue_vs_hue: &[f64; 257],
        hue_vs_luma: &[f64; 257],
        luma_vs_sat: &[f64; 257],
        sat_vs_sat: &[f64; 257],
    ) -> Vec<u16> {
        let mut out = Vec::with_capacity(257 * 2 * 4);
        for i in 0..257 {
            out.push(test_f32_to_f16((hue_vs_sat[i] - 0.5) as f32));
            out.push(test_f32_to_f16((hue_vs_hue[i] - 0.5) as f32));
            out.push(test_f32_to_f16((hue_vs_luma[i] - 0.5) as f32));
            out.push(test_f32_to_f16(1.0));
        }
        for i in 0..257 {
            out.push(test_f32_to_f16((luma_vs_sat[i] - 0.5) as f32));
            out.push(test_f32_to_f16((sat_vs_sat[i] - 0.5) as f32));
            out.push(test_f32_to_f16(0.0));
            out.push(test_f32_to_f16(1.0));
        }
        out
    }

    #[test]
    fn hue_curves_gpu_matches_cpu_f64_oracle_red_wrap_and_hdr() {
        let gpu = Gpu::new(true).expect("the GPU");
        let chain = EffectChain::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
        )
        .expect("chain");

        // Smooth non-trivial analytic curves covering all 5 vector curves simultaneously,
        // including an active peak right across the red wrap (h = 0 / 1).
        let mut hs = [0.5f64; 257];
        let mut hh = [0.5f64; 257];
        let mut hl = [0.5f64; 257];
        let mut ls = [0.5f64; 257];
        let mut ss = [0.5f64; 257];
        for i in 0..257 {
            let h = if i == 256 { 0.0 } else { i as f64 / 256.0 };
            let x = i as f64 / 256.0;
            let tau = std::f64::consts::TAU;
            hs[i] = (0.5 + 0.25 * (tau * h).cos()).clamp(0.0, 1.0); // peak at red h=0/1
            hh[i] = (0.5 + 0.12 * (tau * (h - 0.15)).sin()).clamp(0.0, 1.0);
            hl[i] = (0.5 + 0.20 * (tau * h).cos()).clamp(0.0, 1.0);
            ls[i] = (0.35 + 0.30 * (std::f64::consts::PI * x).sin()).clamp(0.0, 1.0); // shadow & highlight rolloff
            ss[i] = (0.65 - 0.25 * x).clamp(0.0, 1.0); // boost muted, tame vivid
        }
        let lut = pack_hue_curves_lut_rgba16f(&hs, &hh, &hl, &ls, &ss);

        // Diverse test colors: red-wrap boundary (h ~ 0.9995 and h ~ 0.0005, 0.36 deg apart),
        // primaries, skin tone, neutral gray, and super-white HDR highlights > 1.0.
        let samples: Vec<[f32; 4]> = vec![
            [0.90, 0.10, 0.1024, 1.0], // near red wrap (h ~ 0.9995)
            [0.90, 0.1024, 0.10, 1.0], // near red wrap (h ~ 0.0005)
            [0.85, 0.15, 0.15, 1.0],   // pure red
            [0.15, 0.80, 0.25, 1.0],   // green
            [0.12, 0.35, 0.92, 1.0],   // sky blue
            [0.78, 0.62, 0.48, 1.0],   // warm skin tone
            [0.50, 0.50, 0.50, 1.0],   // neutral gray (chromaMask == 0)
            [2.40, 1.20, 0.60, 1.0],   // HDR highlight > 1.0 (must stay unclamped!)
        ];
        let w = samples.len() as u32;
        let (_tex, src) = upload_rgba32f_picture(&gpu.device, &gpu.queue, w, 1, &samples);
        let strength = 0.85f32;
        let uniforms: Vec<u8> = [strength, 0.0, 0.0, 0.0]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let out_pic = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src,
                (w, 1),
                &[ChainPass::Data {
                    kind: "gpu-hue-curves",
                    uniforms: &uniforms,
                    data: ChainDataTexture {
                        dimension: DataBinding::D2,
                        key: "test:hue-curves-oracle",
                        width: 257,
                        height: 2,
                        depth: 1,
                        rgba16f: &lut,
                    },
                }],
            )
            .expect("paint hue curves");
        gpu.queue.submit([enc.finish()]);
        let got = read_picture_rgba32f(&gpu, &out_pic, w, 1);

        let mut max_err = 0.0f64;
        for (idx, (&inp, &actual)) in samples.iter().zip(got.iter()).enumerate() {
            let expected = cpu_f64_hue_curves_oracle(
                [inp[0] as f64, inp[1] as f64, inp[2] as f64],
                &hs,
                &hh,
                &hl,
                &ls,
                &ss,
                strength as f64,
            );
            let peak = f64::from(inp[0].max(inp[1]).max(inp[2])).max(1.0);
            for ch in 0..3 {
                let err = (actual[ch] as f64 - expected[ch]).abs();
                max_err = max_err.max(err);
                let tol = 1.0e-3 * peak;
                assert!(
                    err < tol,
                    "sample {idx} ch {ch}: gpu={} oracle={} err={err} tol={tol}",
                    actual[ch],
                    expected[ch]
                );
            }
        }
        // Verify smooth red-wrap continuity: sample 0 (h ~ 0.996) and sample 1 (h ~ 0.004)
        for ch in 0..3 {
            assert!(
                (got[0][ch] - got[1][ch]).abs() < 0.05,
                "red wrap discontinuity on ch {ch}: left={} right={}",
                got[0][ch],
                got[1][ch]
            );
        }
        // Verify neutral gray stays achromatic
        assert!((got[6][0] - got[6][1]).abs() < 1e-4 && (got[6][1] - got[6][2]).abs() < 1e-4);
        // Verify HDR highlight headroom is preserved cleanly above 1.0
        assert!(
            got[7][0] > 2.0,
            "HDR highlight was clipped! got {:?}",
            got[7]
        );
        eprintln!(
            "hue_curves_oracle: max_err={max_err:.6}, hdr_out={:?}",
            got[7]
        );
    }

    #[test]
    #[ignore = "needs --release and an uncontended GPU"]
    fn hue_curves_4k_gpu_pass_perf() {
        let gpu = Gpu::new(false).expect("the GPU");
        let chain = EffectChain::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        )
        .expect("chain");
        let (w, h) = (3840u32, 2160u32);
        let src_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hue-curves-4k-src"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let src = Picture::from_view(src_tex.create_view(&Default::default()));

        let mut hs = [0.5f64; 257];
        let mut hh = [0.5f64; 257];
        let mut hl = [0.5f64; 257];
        let mut ls = [0.5f64; 257];
        let mut ss = [0.5f64; 257];
        for i in 0..257 {
            let t = if i == 256 { 0.0 } else { i as f64 / 256.0 };
            hs[i] = 0.5 + 0.2 * (std::f64::consts::TAU * t).cos();
            hh[i] = 0.5 + 0.1 * (std::f64::consts::TAU * t).sin();
            hl[i] = 0.5 + 0.15 * (std::f64::consts::TAU * t).cos();
            ls[i] = 0.4 + 0.2 * (i as f64 / 256.0);
            ss[i] = 0.6 - 0.15 * (i as f64 / 256.0);
        }
        let lut = pack_hue_curves_lut_rgba16f(&hs, &hh, &hl, &ls, &ss);
        let uniforms: Vec<u8> = [1.0f32, 0.0, 0.0, 0.0]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();

        let make_pass = || ChainPass::Data {
            kind: "gpu-hue-curves",
            uniforms: &uniforms,
            data: ChainDataTexture {
                dimension: DataBinding::D2,
                key: "perf:hue-curves-4k",
                width: 257,
                height: 2,
                depth: 1,
                rgba16f: &lut,
            },
        };

        // Warmup (uploads LUT + allocates pooled ping/pong targets + compiles driver pipeline)
        for _ in 0..5 {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let _out = chain
                .paint(&gpu.device, &mut enc, &src, (w, h), &[make_pass()])
                .expect("warmup");
            gpu.queue.submit([enc.finish()]);
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .expect("poll");
        }

        // Measure 50 chained 4K gpu-hue-curves passes inside one paint() call so the
        // trailing sanitize pass is amortized and we measure true per-pass shader cost.
        let passes_per_batch = 50usize;
        let batched: Vec<ChainPass<'_>> = (0..passes_per_batch).map(|_| make_pass()).collect();
        let started = std::time::Instant::now();
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let _out = chain
            .paint(&gpu.device, &mut enc, &src, (w, h), &batched)
            .expect("bench");
        gpu.queue.submit([enc.finish()]);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        let avg_ms = started.elapsed().as_secs_f64() * 1000.0 / passes_per_batch as f64;
        eprintln!(
            "hue_curves_4k_gpu_pass_perf ({}): {:.3} ms/pass over {} 4K passes at 3840x2160",
            gpu.adapter_name, avg_ms, passes_per_batch
        );
        let limit_ms = if cfg!(debug_assertions) { 2.0 } else { 0.8 };
        assert!(
            avg_ms < limit_ms,
            "4K gpu-hue-curves pass took {avg_ms:.3} ms/pass (limit {limit_ms:.1} ms)"
        );
    }

    #[test]
    fn color_match_gpu_applies_cdl_and_preserves_hdr_headroom() {
        let gpu = Gpu::new(true).expect("the GPU");
        let chain = EffectChain::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
        )
        .expect("chain");

        let samples: Vec<[f32; 4]> = vec![
            [0.25, 0.50, 0.75, 1.0],
            [2.00, 1.50, 1.00, 1.0], // HDR highlight
        ];
        let (_tex, src) = upload_rgba32f_picture(&gpu.device, &gpu.queue, 2, 1, &samples);
        let uniforms: Vec<u8> = [
            1.2f32, 1.0, 0.8, 1.0, // slope RGB + saturation
            0.05, 0.0, -0.02, 0.0, // offset RGB + lift
            1.1, 1.0, 0.9, 1.0, // power RGB + gamma
            1.0, 1.0, 0.0, 0.0, // gain, strength, pad
        ]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect();
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let out_pic = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src,
                (2, 1),
                &[ChainPass::Single {
                    kind: "gpu-color-match",
                    uniforms: &uniforms,
                }],
            )
            .expect("paint color match");
        gpu.queue.submit([enc.finish()]);
        let got = read_picture_rgba32f(&gpu, &out_pic, 2, 1);

        let exp0 = [
            (0.25f32 * 1.2 + 0.05).powf(1.1),
            (0.50f32 * 1.0).powf(1.0),
            (0.75f32 * 0.8 - 0.02).powf(0.9),
        ];
        for ch in 0..3 {
            assert!(
                (got[0][ch] - exp0[ch]).abs() < 1e-3,
                "ch {ch}: got {} want {}",
                got[0][ch],
                exp0[ch]
            );
        }
        // HDR value (2.0 * 1.2 + 0.05)^1.1 ~= 2.68 > 2.0, must stay unclamped!
        assert!(
            got[1][0] > 2.5,
            "HDR highlight clipped in gpu-color-match: {:?}",
            got[1]
        );
    }

    fn pack_chroma_clip_u(clip_black: f64, clip_white: f64) -> f32 {
        let cb_q = (clip_black.clamp(0.0, 1.0) * 4095.0).round() as u32 & 4095;
        let cw_inv_q = ((1.0 - clip_white.clamp(0.0, 1.0)) * 4095.0).round() as u32 & 4095;
        (cb_q | (cw_inv_q << 12)) as f32
    }

    fn pack_chroma_edge_view_u(edge_choke: f64, view_mode: u32) -> f32 {
        let choke = edge_choke.clamp(-1.0, 1.0);
        let mag = (choke.abs() * 4095.0).round() as u32 & 4095;
        let neg = u32::from(choke < 0.0 && mag > 0);
        let vm = view_mode.min(2) & 3;
        (vm | (neg << 2) | (mag << 3)) as f32
    }

    #[test]
    fn chroma_key_upgraded_matte_choke_spill_and_views_golden() {
        let gpu = Gpu::new(true).expect("the GPU");
        let chain = EffectChain::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
        )
        .expect("chain");

        // 16x8 synthetic green-screen scene:
        // - Background (x < 4 or x >= 12): pure studio green (0.05, 0.92, 0.08)
        // - Soft transition edge at x == 4 and x == 11: half-mixed green/red (0.45, 0.50, 0.12)
        // - Foreground subject (5..11): warm red subject (0.85, 0.20, 0.15) with green spill column at x == 6
        let (w, h) = (16u32, 8u32);
        let mut pixels = vec![[0.05f32, 0.92, 0.08, 1.0]; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                let idx = (y * w + x) as usize;
                if (5..11).contains(&x) {
                    pixels[idx] = if x == 6 {
                        [0.40, 0.72, 0.25, 1.0] // foreground with green spill
                    } else {
                        [0.85, 0.20, 0.15, 1.0] // clean foreground
                    };
                } else if x == 4 || x == 11 {
                    pixels[idx] = [0.40, 0.56, 0.14, 1.0]; // semi-transparent transition border
                }
            }
        }
        let (_tex, src) = upload_rgba32f_picture(&gpu.device, &gpu.queue, w, h, &pixels);
        let words =
            |vals: &[f32]| -> Vec<u8> { vals.iter().flat_map(|v| v.to_le_bytes()).collect() };

        let run = |clip_b: f64, clip_w: f64, choke: f64, spill: f32, view: u32| -> Vec<[f32; 4]> {
            let u = words(&[
                0.05,
                0.92,
                0.08,
                0.22,
                0.28,
                spill,
                pack_chroma_clip_u(clip_b, clip_w),
                pack_chroma_edge_view_u(choke, view),
            ]);
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let out_pic = chain
                .paint(
                    &gpu.device,
                    &mut enc,
                    &src,
                    (w, h),
                    &[ChainPass::Single {
                        kind: "gpu-chroma-key",
                        uniforms: &u,
                    }],
                )
                .expect("paint chroma key");
            gpu.queue.submit([enc.finish()]);
            read_picture_rgba32f(&gpu, &out_pic, w, h)
        };

        // 1. Final view: clean core matte (bg <= 0.02, fg >= 0.98) + spill suppression reduces green excess.
        let final_no_spill = run(0.05, 0.95, 0.0, 0.0, 0);
        let final_spill = run(0.05, 0.95, 0.0, 0.8, 0);
        let row = 4 * w as usize;
        assert!(
            final_spill[row + 1][3] <= 0.02,
            "green bg alpha should be <= 0.02, got {:?}",
            final_spill[row + 1]
        );
        assert!(
            final_spill[row + 8][3] >= 0.98,
            "red fg alpha should be >= 0.98, got {:?}",
            final_spill[row + 8]
        );
        assert!(
            final_spill[row + 6][1] < final_no_spill[row + 6][1] - 0.15,
            "spill suppression should reduce green channel on spill pixel: before={} after={}",
            final_no_spill[row + 6][1],
            final_spill[row + 6][1]
        );

        // 2. Edge choke > 0 shrinks foreground border inward compared to choke == 0.
        let choked = run(0.05, 0.95, 0.6, 0.5, 0);
        assert!(
            choked[row + 5][3] < final_spill[row + 5][3],
            "positive edgeChoke should shrink border pixel alpha: base={} choked={}",
            final_spill[row + 5][3],
            choked[row + 5][3]
        );

        // 3. Screen Matte view (mode 1) outputs grayscale alpha with opaque A=1.0.
        let matte = run(0.0, 1.0, 0.0, 0.5, 1);
        let bg_m = matte[row + 1];
        let fg_m = matte[row + 8];
        assert!(
            bg_m[0] <= 0.02 && (bg_m[0] - bg_m[1]).abs() < 1e-4 && (bg_m[3] - 1.0).abs() < 1e-4,
            "screen matte bg should be black opaque, got {bg_m:?}"
        );
        assert!(
            fg_m[0] >= 0.98 && (fg_m[0] - fg_m[2]).abs() < 1e-4 && (fg_m[3] - 1.0).abs() < 1e-4,
            "screen matte fg should be white opaque, got {fg_m:?}"
        );

        // 4. Status view (mode 2): bg = 0.0, edge transition = 0.5, fg = 1.0.
        let status = run(0.0, 1.0, 0.0, 0.5, 2);
        assert!(
            status[row + 1][0] <= 0.01,
            "status bg {:?}",
            status[row + 1]
        );
        assert!(
            (status[row + 4][0] - 0.5).abs() < 0.02,
            "status transition edge should be mid-gray 0.5, got {:?}",
            status[row + 4]
        );
        assert!(
            status[row + 8][0] >= 0.99,
            "status fg {:?}",
            status[row + 8]
        );
    }

    #[test]
    fn luma_key_thresholds_invert_views_and_hdr_preservation() {
        let gpu = Gpu::new(true).expect("the GPU");
        let chain = EffectChain::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
        )
        .expect("chain");

        // 4 pixels: dark bg (0.05), mid transition (0.30), bright SDR fg (0.85), HDR super-white (2.60).
        let pixels = vec![
            [0.05f32, 0.05, 0.05, 1.0],
            [0.30, 0.30, 0.30, 1.0],
            [0.85, 0.85, 0.85, 1.0],
            [2.60, 2.20, 1.80, 1.0],
        ];
        let (_tex, src) = upload_rgba32f_picture(&gpu.device, &gpu.queue, 4, 1, &pixels);
        let words =
            |vals: &[f32]| -> Vec<u8> { vals.iter().flat_map(|v| v.to_le_bytes()).collect() };

        let run = |invert: f32, view: f32| -> Vec<[f32; 4]> {
            let u = words(&[0.20, 0.40, 0.0, invert, 0.0, 1.0, 0.0, view]);
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let out_pic = chain
                .paint(
                    &gpu.device,
                    &mut enc,
                    &src,
                    (4, 1),
                    &[ChainPass::Single {
                        kind: "gpu-luma-key",
                        uniforms: &u,
                    }],
                )
                .expect("paint luma key");
            gpu.queue.submit([enc.finish()]);
            read_picture_rgba32f(&gpu, &out_pic, 4, 1)
        };

        let normal = run(0.0, 0.0);
        assert!(normal[0][3] <= 0.01, "dark bg keyed out: {:?}", normal[0]);
        assert!(
            (normal[1][3] - 0.5).abs() < 0.05,
            "mid-luma transition ~0.5: {:?}",
            normal[1]
        );
        assert!(normal[2][3] >= 0.99, "bright fg opaque: {:?}", normal[2]);
        assert!(
            normal[3][3] >= 0.99 && normal[3][0] > 2.5,
            "HDR super-white must remain opaque and unclamped: {:?}",
            normal[3]
        );

        let inverted = run(1.0, 0.0);
        assert!(
            inverted[0][3] >= 0.99,
            "inverted keeps dark: {:?}",
            inverted[0]
        );
        assert!(
            inverted[2][3] <= 0.01,
            "inverted keys bright: {:?}",
            inverted[2]
        );

        let status = run(0.0, 2.0);
        assert!(status[0][0] <= 0.01, "luma status dark {:?}", status[0]);
        assert!(
            (status[1][0] - 0.5).abs() < 0.02,
            "luma status mid {:?}",
            status[1]
        );
        assert!(status[2][0] >= 0.99, "luma status bright {:?}", status[2]);
    }

    #[test]
    #[ignore = "needs --release and an uncontended GPU"]
    fn chroma_key_4k_perf() {
        let gpu = Gpu::new(false).expect("the GPU");
        let chain = EffectChain::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        )
        .expect("chain");
        let (w, h) = (3840u32, 2160u32);
        let src_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("chroma-key-4k-src"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let src = Picture::from_view(src_tex.create_view(&Default::default()));

        let uniforms: Vec<u8> = [
            0.0f32,
            1.0,
            0.0,
            0.22,
            0.12,
            0.6,
            pack_chroma_clip_u(0.05, 0.95),
            pack_chroma_edge_view_u(0.25, 0),
        ]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect();

        let make_pass = || ChainPass::Single {
            kind: "gpu-chroma-key",
            uniforms: &uniforms,
        };

        for _ in 0..5 {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let _out = chain
                .paint(&gpu.device, &mut enc, &src, (w, h), &[make_pass()])
                .expect("warmup");
            gpu.queue.submit([enc.finish()]);
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .expect("poll");
        }

        let passes_per_batch = 50usize;
        let batched: Vec<ChainPass<'_>> = (0..passes_per_batch).map(|_| make_pass()).collect();
        let started = std::time::Instant::now();
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let _out = chain
            .paint(&gpu.device, &mut enc, &src, (w, h), &batched)
            .expect("bench");
        gpu.queue.submit([enc.finish()]);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        let avg_ms = started.elapsed().as_secs_f64() * 1000.0 / passes_per_batch as f64;
        eprintln!(
            "chroma_key_4k_perf ({}): {:.3} ms/pass over {} 4K passes at 3840x2160 (with core matte + edge choke + spill)",
            gpu.adapter_name, avg_ms, passes_per_batch
        );
        let limit_ms = if cfg!(debug_assertions) { 3.0 } else { 1.5 };
        assert!(
            avg_ms < limit_ms,
            "4K gpu-chroma-key pass took {avg_ms:.3} ms/pass (limit {limit_ms:.1} ms)"
        );
    }
}
