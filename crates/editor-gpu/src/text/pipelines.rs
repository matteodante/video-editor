use super::{FULLSCREEN_WGSL, SHADOW_BLUR_WGSL, SHADOW_LAY_WGSL, STRAIGHTEN_WGSL, blur};
use crate::compositing::masks::MaskRaster;
use std::sync::Mutex;

const MAX_POOLED_VELLO: usize = 3;

pub(super) struct Vello {
    pub(super) renderer: vello_gpu::Renderer,
    pub(super) resources: vello_gpu::Resources,
}

pub(super) struct Pass {
    pub(super) layout: wgpu::BindGroupLayout,
    pub(super) pipeline: wgpu::RenderPipeline,
}

/// Device-keyed immutable GPU pipelines and pooled [`vello_gpu::Renderer`] instances shared across
/// [`super::TextPainter`] owners (viewers, playbacks, exports).
pub struct TextPainterPipelines {
    pub(super) format: wgpu::TextureFormat,
    pub(super) straighten: Pass,
    pub(super) shadow_blur: Pass,
    pub(super) lay: Pass,
    pub(super) blur: blur::BlurPasses,
    pub(super) masks: MaskRaster,
    vello_pool: Mutex<Vec<Vello>>,
}

impl TextPainterPipelines {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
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
            vello_pool: Mutex::new(Vec::new()),
        }
    }

    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    pub fn pooled_vello_count(&self) -> usize {
        self.vello_pool
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    pub(super) fn checkout_vello(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Vello {
        if let Some(vello) = self
            .vello_pool
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop()
        {
            return vello;
        }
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
    }

    pub(super) fn checkin_vello(&self, vello: Vello) {
        let mut pool = self.vello_pool.lock().unwrap_or_else(|e| e.into_inner());
        if pool.len() < MAX_POOLED_VELLO {
            pool.push(vello);
        }
    }
}
