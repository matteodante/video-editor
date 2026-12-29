use crate::pool::{PooledTexture, TexturePool};
use crate::working::{self, WorkingFormat};

const GAUSSIAN_WGSL: &str = concat!(
    include_str!("wgsl/prelude_vertex.wgsl"),
    include_str!("wgsl/gpu-gaussian-blur.wgsl"),
);
const BOX_WGSL: &str = concat!(
    include_str!("wgsl/prelude_vertex.wgsl"),
    include_str!("wgsl/gpu-box-blur.wgsl"),
);
const GLOW_WGSL: &str = concat!(
    include_str!("wgsl/prelude_vertex.wgsl"),
    include_str!("wgsl/gpu-glow.wgsl"),
);

/// Compiled multi-pass separable stages for `gpu-gaussian-blur`, `gpu-box-blur`, and `gpu-glow`.
pub(super) struct SeparableStages {
    basic_layout: wgpu::BindGroupLayout,
    composite_layout: wgpu::BindGroupLayout,
    gaussian_premul: wgpu::RenderPipeline,
    gaussian_h: wgpu::RenderPipeline,
    gaussian_v: wgpu::RenderPipeline,
    box_premul: wgpu::RenderPipeline,
    box_h: wgpu::RenderPipeline,
    box_v: wgpu::RenderPipeline,
    glow_extract: wgpu::RenderPipeline,
    glow_downsample: wgpu::RenderPipeline,
    glow_h: wgpu::RenderPipeline,
    glow_v: wgpu::RenderPipeline,
    glow_v_composite: wgpu::RenderPipeline,
    glow_composite: wgpu::RenderPipeline,
}

fn render_pipeline(
    device: &wgpu::Device,
    label: &str,
    module: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    entry: &str,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vertexMain"),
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

fn uniform_buffer(device: &wgpu::Device, label: &str, bytes: &[u8]) -> wgpu::Buffer {
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: bytes.len() as u64,
        usage: wgpu::BufferUsages::UNIFORM,
        mapped_at_creation: true,
    });
    if let Ok(mut mapped) = buffer.slice(..).get_mapped_range_mut() {
        mapped.copy_from_slice(bytes);
    }
    buffer.unmap();
    buffer
}

fn draw_quad(
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    pipeline: &wgpu::RenderPipeline,
    group: &wgpu::BindGroup,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("effect chain separable"),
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
    pass.draw(0..6, 0..1);
}

fn read_f32_le(bytes: &[u8], offset: usize) -> f32 {
    bytes
        .get(offset..offset + 4)
        .and_then(|s| s.try_into().ok())
        .map(f32::from_le_bytes)
        .unwrap_or(0.0)
}

pub(super) fn is_separable_effect(kind: &str) -> bool {
    matches!(kind, "gpu-gaussian-blur" | "gpu-box-blur" | "gpu-glow")
}

/// Computes the compute-pass workgroup count `(x, y, z)` for a compute effect.
pub(super) fn compute_dispatch_dims(
    kind: &str,
    size: (u32, u32),
    uniforms: &[u8],
) -> (u32, u32, u32) {
    if kind == "gpu-pixel-sort-hq" {
        let vertical = read_f32_le(uniforms, 8) > 0.5;
        let perp = if vertical { size.0 } else { size.1 };
        (perp.max(1), 1, 1)
    } else {
        (size.0.div_ceil(8), size.1.div_ceil(8), 1)
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn run_compute_pass(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    pipeline: &wgpu::ComputePipeline,
    layout: &wgpu::BindGroupLayout,
    uniform_size: u64,
    kind: &str,
    uniforms: &[u8],
    size: (u32, u32),
    input_view: &wgpu::TextureView,
    output_view: &wgpu::TextureView,
) -> Result<(), String> {
    if uniforms.len() as u64 != uniform_size {
        return Err(format!(
            "{} bytes of uniforms where compute `{kind}` takes {uniform_size}",
            uniforms.len()
        ));
    }
    let buffer =
        (!uniforms.is_empty()).then(|| uniform_buffer(device, "compute uniforms", uniforms));
    let mut entries = vec![
        wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(input_view),
        },
        wgpu::BindGroupEntry {
            binding: 1,
            resource: wgpu::BindingResource::TextureView(output_view),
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
        layout,
        entries: &entries,
    });
    let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some("compute effect"),
        timestamp_writes: None,
    });
    cpass.set_pipeline(pipeline);
    cpass.set_bind_group(0, &group, &[]);
    let (gx, gy, gz) = compute_dispatch_dims(kind, size, uniforms);
    cpass.dispatch_workgroups(gx, gy, gz);
    Ok(())
}

impl SeparableStages {
    pub(super) fn new(device: &wgpu::Device, working: WorkingFormat) -> Result<Self, String> {
        let work_fmt = working::texture_format(working);
        let basic_entries = [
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
        ];
        let composite_entries = [
            basic_entries[0],
            basic_entries[1],
            basic_entries[2],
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
        ];
        let basic_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("separable basic"),
            entries: &basic_entries,
        });
        let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("separable composite"),
            entries: &composite_entries,
        });
        let basic_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("separable basic"),
            bind_group_layouts: &[Some(&basic_layout)],
            immediate_size: 0,
        });
        let composite_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("separable composite"),
            bind_group_layouts: &[Some(&composite_layout)],
            immediate_size: 0,
        });

        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let gauss_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gpu-gaussian-blur"),
            source: wgpu::ShaderSource::Wgsl(working::shader_source(working, GAUSSIAN_WGSL)),
        });
        let box_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gpu-box-blur"),
            source: wgpu::ShaderSource::Wgsl(working::shader_source(working, BOX_WGSL)),
        });
        let glow_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gpu-glow"),
            source: wgpu::ShaderSource::Wgsl(working::shader_source(working, GLOW_WGSL)),
        });

        let gaussian_premul = render_pipeline(
            device,
            "gaussian premul",
            &gauss_mod,
            &basic_pl,
            "gaussianBlurPremul",
            work_fmt,
        );
        let gaussian_h = render_pipeline(
            device,
            "gaussian h",
            &gauss_mod,
            &basic_pl,
            "gaussianBlurH",
            work_fmt,
        );
        let gaussian_v = render_pipeline(
            device,
            "gaussian v",
            &gauss_mod,
            &basic_pl,
            "gaussianBlurV",
            work_fmt,
        );
        let box_premul = render_pipeline(
            device,
            "box premul",
            &box_mod,
            &basic_pl,
            "boxBlurPremul",
            work_fmt,
        );
        let box_h = render_pipeline(device, "box h", &box_mod, &basic_pl, "boxBlurH", work_fmt);
        let box_v = render_pipeline(device, "box v", &box_mod, &basic_pl, "boxBlurV", work_fmt);
        let glow_extract = render_pipeline(
            device,
            "glow extract",
            &glow_mod,
            &basic_pl,
            "glowExtract",
            work_fmt,
        );
        let glow_downsample = render_pipeline(
            device,
            "glow downsample",
            &glow_mod,
            &basic_pl,
            "glowDownsample",
            work_fmt,
        );
        let glow_h = render_pipeline(
            device,
            "glow h",
            &glow_mod,
            &basic_pl,
            "glowBlurH",
            work_fmt,
        );
        let glow_v = render_pipeline(
            device,
            "glow v",
            &glow_mod,
            &basic_pl,
            "glowBlurV",
            work_fmt,
        );
        let glow_v_composite = render_pipeline(
            device,
            "glow v composite",
            &glow_mod,
            &composite_pl,
            "glowBlurVComposite",
            work_fmt,
        );
        let glow_composite = render_pipeline(
            device,
            "glow composite",
            &glow_mod,
            &composite_pl,
            "glowComposite",
            work_fmt,
        );
        if let Some(e) = pollster::block_on(scope.pop()) {
            return Err(format!("separable blur/glow shaders do not compile: {e}"));
        }
        Ok(Self {
            basic_layout,
            composite_layout,
            gaussian_premul,
            gaussian_h,
            gaussian_v,
            box_premul,
            box_h,
            box_v,
            glow_extract,
            glow_downsample,
            glow_h,
            glow_v,
            glow_v_composite,
            glow_composite,
        })
    }

    fn basic_group(
        &self,
        device: &wgpu::Device,
        sampler: &wgpu::Sampler,
        input: &wgpu::TextureView,
        uniform: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("separable basic"),
            layout: &self.basic_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(input),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: uniform.as_entire_binding(),
                },
            ],
        })
    }

    fn composite_group(
        &self,
        device: &wgpu::Device,
        sampler: &wgpu::Sampler,
        input: &wgpu::TextureView,
        uniform: &wgpu::Buffer,
        orig: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("separable composite"),
            layout: &self.composite_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(input),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(orig),
                },
            ],
        })
    }

    /// Executes a separable `gpu-gaussian-blur`, `gpu-box-blur`, or `gpu-glow` pass reading
    /// `input_view` and writing sanitized straight-alpha output into `out_view` (`pong`).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pool: &TexturePool,
        sampler: &wgpu::Sampler,
        work_fmt: wgpu::TextureFormat,
        size: (u32, u32),
        kind: &str,
        uniforms: &[u8],
        input_view: &wgpu::TextureView,
        out_view: &wgpu::TextureView,
    ) -> Result<(), String> {
        let expected = if kind == "gpu-glow" { 32 } else { 16 };
        if uniforms.len() != expected {
            return Err(format!(
                "{} bytes of uniforms where `{kind}` takes {expected}",
                uniforms.len()
            ));
        }
        let ubuf = uniform_buffer(device, kind, uniforms);
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;

        if kind == "gpu-gaussian-blur" || kind == "gpu-box-blur" {
            let (premul_pipe, h_pipe, v_pipe) = if kind == "gpu-gaussian-blur" {
                (&self.gaussian_premul, &self.gaussian_h, &self.gaussian_v)
            } else {
                (&self.box_premul, &self.box_h, &self.box_v)
            };
            let radius = read_f32_le(uniforms, 0);
            let param_w = read_f32_le(uniforms, 4);
            let param_h = read_f32_le(uniforms, 8);
            let scale = (size.0 as f32 / param_w.max(1.0)).max(size.1 as f32 / param_h.max(1.0));
            let scaled_radius = radius * scale;
            if radius < 0.5 || (kind == "gpu-box-blur" && (scaled_radius as i32) <= 0) {
                // Fast no-op blur: premultiply then unpremultiply/sanitize cleanly in 2 tiny passes
                // or pass directly through V (radius < 0.5 samples straight + sanitizes).
                let pre = pool.take(device, "blur premul", size, work_fmt, usage);
                let g0 = self.basic_group(device, sampler, input_view, &ubuf);
                draw_quad(encoder, pre.view(), premul_pipe, &g0);
                let g1 = self.basic_group(device, sampler, pre.view(), &ubuf);
                draw_quad(encoder, out_view, v_pipe, &g1);
                return Ok(());
            }
            // One-time premultiply -> separable H (HW tap-paired) -> separable V (HW tap-paired + unpremul).
            let premul_tex = pool.take(device, "blur premul", size, work_fmt, usage);
            let h_tex = pool.take(device, "blur h", size, work_fmt, usage);
            let g_pre = self.basic_group(device, sampler, input_view, &ubuf);
            draw_quad(encoder, premul_tex.view(), premul_pipe, &g_pre);
            let g_h = self.basic_group(device, sampler, premul_tex.view(), &ubuf);
            draw_quad(encoder, h_tex.view(), h_pipe, &g_h);
            let g_v = self.basic_group(device, sampler, h_tex.view(), &ubuf);
            draw_quad(encoder, out_view, v_pipe, &g_v);
            return Ok(());
        }

        // `gpu-glow`: extract bright premul -> optional 2x downsample chain for large radii ->
        // separable H + V Gaussian (HW tap-paired) -> composite over straight `input_view`.
        let radius = read_f32_le(uniforms, 8).max(0.0);
        let rings = read_f32_le(uniforms, 24).clamp(1.0, 32.0);
        let full_r_x = rings * radius * 10.0;

        let mut scale = 1u32;
        while full_r_x / (scale as f32) > 24.0
            && (size.0 / (scale * 2)) >= 32
            && (size.1 / (scale * 2)) >= 32
            && scale < 16
        {
            scale *= 2;
        }

        let extract = pool.take(device, "glow extract", size, work_fmt, usage);
        let g_ext = self.basic_group(device, sampler, input_view, &ubuf);
        draw_quad(encoder, extract.view(), &self.glow_extract, &g_ext);

        if scale == 1 {
            let h_tex = pool.take(device, "glow h", size, work_fmt, usage);
            let g_h = self.basic_group(device, sampler, extract.view(), &ubuf);
            draw_quad(encoder, h_tex.view(), &self.glow_h, &g_h);
            let g_vc = self.composite_group(device, sampler, h_tex.view(), &ubuf, input_view);
            draw_quad(encoder, out_view, &self.glow_v_composite, &g_vc);
            return Ok(());
        }

        // Downsample pyramid for large bloom radii, preserving single-pixel bright energy.
        let mut cur: PooledTexture = extract;
        let mut cur_size = size;
        let mut step = 1u32;
        while step < scale {
            let next_size = ((cur_size.0 / 2).max(1), (cur_size.1 / 2).max(1));
            let next = pool.take(device, "glow mip", next_size, work_fmt, usage);
            let g_ds = self.basic_group(device, sampler, cur.view(), &ubuf);
            draw_quad(encoder, next.view(), &self.glow_downsample, &g_ds);
            cur = next;
            cur_size = next_size;
            step *= 2;
        }

        let h_tex = pool.take(device, "glow h", cur_size, work_fmt, usage);
        let v_tex = pool.take(device, "glow v", cur_size, work_fmt, usage);
        let g_h = self.basic_group(device, sampler, cur.view(), &ubuf);
        draw_quad(encoder, h_tex.view(), &self.glow_h, &g_h);
        let g_v = self.basic_group(device, sampler, h_tex.view(), &ubuf);
        draw_quad(encoder, v_tex.view(), &self.glow_v, &g_v);
        let g_comp = self.composite_group(device, sampler, v_tex.view(), &ubuf, input_view);
        draw_quad(encoder, out_view, &self.glow_composite, &g_comp);
        Ok(())
    }
}
