use super::{MASK_COMPOSITE_WGSL, PREMULTIPLY_WGSL, SHADERS};
use crate::working::{self, WorkingFormat};
use std::collections::HashMap;

/// Device-keyed immutable GPU pipelines for [`super::TransitionPainter`].
///
/// Shared across playback, viewers, and exports running on the same `(Device, format, working)`
/// so exports bind their own isolated [`crate::pool::TexturePool`] without recompiling all 21
/// transition shaders or allocating out of playback's shared pool.
pub struct TransitionPipelines {
    pub(super) format: wgpu::TextureFormat,
    pub(super) working: WorkingFormat,
    pub(super) sampler: wgpu::Sampler,
    pub(super) layout: wgpu::BindGroupLayout,
    pub(super) pipelines: HashMap<&'static str, wgpu::RenderPipeline>,
    pub(super) load_layout: wgpu::BindGroupLayout,
    pub(super) premultiply: wgpu::RenderPipeline,
    pub(super) straighten: wgpu::RenderPipeline,
    pub(super) mask_layout: wgpu::BindGroupLayout,
    pub(super) mask_composite: wgpu::RenderPipeline,
    pub(super) nearest: wgpu::Sampler,
    pub(super) copy: wgpu::RenderPipeline,
}

fn load_pipeline(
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

impl TransitionPipelines {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        working: WorkingFormat,
    ) -> Result<Self, String> {
        let work = working::texture_format(working);
        let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("transition"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(1),
                texture_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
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
            label: Some("transition"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let built = crate::compile::build_each(SHADERS, |s| {
            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(s.id),
                source: wgpu::ShaderSource::Wgsl(working::shader_source(working, s.source)),
            });
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(s.id),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vertexMain"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(s.entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: work,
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
            match pollster::block_on(scope.pop()) {
                Some(e) => Err(format!(
                    "the transition shader `{}` does not compile: {e}",
                    s.id
                )),
                None => Ok(pipeline),
            }
        });
        let mut pipelines = HashMap::new();
        for (s, pipeline) in SHADERS.iter().zip(built) {
            pipelines.insert(s.id, pipeline?);
        }
        let load_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("transition load"),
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
            label: Some("transition load"),
            bind_group_layouts: &[Some(&load_layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("transition load"),
            source: wgpu::ShaderSource::Wgsl(PREMULTIPLY_WGSL.into()),
        });
        let premultiply =
            load_pipeline(device, &module, &load_pipeline_layout, "premultiply", work);
        let straighten =
            load_pipeline(device, &module, &load_pipeline_layout, "straighten", format);
        let copy = load_pipeline(device, &module, &load_pipeline_layout, "copy", work);
        let mask_tex_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let mask_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("transition mask composite"),
            entries: &[
                mask_tex_entry(0),
                mask_tex_entry(1),
                mask_tex_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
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
        let mask_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("transition mask composite"),
            bind_group_layouts: &[Some(&mask_layout)],
            immediate_size: 0,
        });
        let mask_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("transition mask composite"),
            source: wgpu::ShaderSource::Wgsl(MASK_COMPOSITE_WGSL.into()),
        });
        let mask_composite =
            load_pipeline(device, &mask_module, &mask_pipeline_layout, "fs", format);
        let nearest = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("transition (nearest, a check's variant)"),
            ..Default::default()
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("transition"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Ok(Self {
            format,
            working,
            sampler,
            layout,
            pipelines,
            load_layout,
            premultiply,
            straighten,
            mask_layout,
            mask_composite,
            nearest,
            copy,
        })
    }

    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    pub fn working(&self) -> WorkingFormat {
        self.working
    }

    pub fn has(&self, id: &str) -> bool {
        self.pipelines.contains_key(id)
    }
}
