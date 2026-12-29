use super::{MASK_COMPOSITE_WGSL, PREMULTIPLY_WGSL, SHADERS};
use crate::wgpu_util;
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
    wgpu_util::fullscreen_pipeline(
        device,
        entry,
        Some(layout),
        module,
        "vs",
        entry,
        wgpu_util::plain_color_target(format),
    )
}

impl TransitionPipelines {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        working: WorkingFormat,
    ) -> Result<Self, String> {
        let work = working::texture_format(working);
        let frag = wgpu::ShaderStages::FRAGMENT;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("transition"),
            entries: &[
                wgpu_util::bgl_sampler(0, frag, wgpu::SamplerBindingType::Filtering),
                wgpu_util::bgl_texture_2d(1, frag, true),
                wgpu_util::bgl_texture_2d(2, frag, true),
                wgpu_util::bgl_uniform(3, frag, None),
            ],
        });
        let pipeline_layout = wgpu_util::single_group_layout(device, "transition", &layout);
        let built = crate::compile::build_each(SHADERS, |s| {
            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let module =
                wgpu_util::wgsl_module(device, s.id, working::shader_source(working, s.source));
            let pipeline = wgpu_util::fullscreen_pipeline(
                device,
                s.id,
                Some(&pipeline_layout),
                &module,
                "vertexMain",
                s.entry,
                wgpu_util::plain_color_target(work),
            );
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
            entries: &[wgpu_util::bgl_texture_2d(0, frag, false)],
        });
        let load_pipeline_layout =
            wgpu_util::single_group_layout(device, "transition load", &load_layout);
        let module = wgpu_util::wgsl_module(device, "transition load", PREMULTIPLY_WGSL);
        let premultiply =
            load_pipeline(device, &module, &load_pipeline_layout, "premultiply", work);
        let straighten =
            load_pipeline(device, &module, &load_pipeline_layout, "straighten", format);
        let copy = load_pipeline(device, &module, &load_pipeline_layout, "copy", work);
        let mask_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("transition mask composite"),
            entries: &[
                wgpu_util::bgl_texture_2d(0, frag, false),
                wgpu_util::bgl_texture_2d(1, frag, false),
                wgpu_util::bgl_texture_2d(2, frag, false),
                wgpu_util::bgl_uniform(3, frag, None),
            ],
        });
        let mask_pipeline_layout =
            wgpu_util::single_group_layout(device, "transition mask composite", &mask_layout);
        let mask_module =
            wgpu_util::wgsl_module(device, "transition mask composite", MASK_COMPOSITE_WGSL);
        let mask_composite =
            load_pipeline(device, &mask_module, &mask_pipeline_layout, "fs", format);
        let nearest = wgpu_util::nearest_sampler(device, "transition (nearest, a check's variant)");
        let sampler = wgpu_util::linear_sampler(device, "transition");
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
