mod data_cache;
mod registry;
#[cfg(test)]
mod tests;

pub use registry::*;

use crate::compositing::Picture;
use crate::input_color::{ColorSpaceRegistry, InputColorPass, InputColorSpace};
use crate::pool::TexturePool;
use crate::working::{self, WorkingFormat};
use data_cache::DataTextureCache;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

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
