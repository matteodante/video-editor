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
        use crate::wgpu_util;
        let frag = wgpu::ShaderStages::FRAGMENT;
        let pass = |label: &str, wgsl: &str, uniform: bool, target: wgpu::ColorTargetState| {
            let mut entries = vec![wgpu_util::bgl_texture_2d(0, frag, false)];
            if uniform {
                entries.push(wgpu_util::bgl_uniform(1, frag, None));
            }
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &entries,
            });
            let module = wgpu_util::wgsl_module(device, label, format!("{FULLSCREEN_WGSL}{wgsl}"));
            let pipeline_layout = wgpu_util::single_group_layout(device, label, &layout);
            let pipeline = wgpu_util::fullscreen_pipeline(
                device,
                label,
                Some(&pipeline_layout),
                &module,
                "vs",
                "fs",
                target,
            );
            Pass { layout, pipeline }
        };
        let over = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        Self {
            format,
            straighten: pass(
                "text straighten",
                STRAIGHTEN_WGSL,
                false,
                wgpu_util::plain_color_target(format),
            ),
            shadow_blur: pass(
                "text shadow blur",
                SHADOW_BLUR_WGSL,
                true,
                wgpu_util::plain_color_target(wgpu::TextureFormat::R32Float),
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
