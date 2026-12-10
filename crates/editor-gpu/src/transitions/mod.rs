use crate::compositing::Picture;
use crate::pool::TexturePool;
use crate::working::{self, WorkingFormat};
use std::collections::HashMap;

pub struct Shader {
    pub id: &'static str,
    pub source: &'static str,
    pub entry: &'static str,
    pub uniform_size: u64,
}

pub const SHADERS: &[Shader] = &[
    Shader {
        id: "dissolve",
        source: include_str!("wgsl/dissolve.wgsl"),
        entry: "dissolveFragment",
        uniform_size: 16,
    },
    Shader {
        id: "additiveDissolve",
        source: include_str!("wgsl/additiveDissolve.wgsl"),
        entry: "additiveDissolveFragment",
        uniform_size: 16,
    },
    Shader {
        id: "blurDissolve",
        source: include_str!("wgsl/blurDissolve.wgsl"),
        entry: "blurDissolveFragment",
        uniform_size: 16,
    },
    Shader {
        id: "dipToColorDissolve",
        source: include_str!("wgsl/dipToColorDissolve.wgsl"),
        entry: "dipToColorDissolveFragment",
        uniform_size: 32,
    },
    Shader {
        id: "nonAdditiveDissolve",
        source: include_str!("wgsl/nonAdditiveDissolve.wgsl"),
        entry: "nonAdditiveDissolveFragment",
        uniform_size: 16,
    },
    Shader {
        id: "smoothCut",
        source: include_str!("wgsl/smoothCut.wgsl"),
        entry: "smoothCutFragment",
        uniform_size: 16,
    },
    Shader {
        id: "sparkles",
        source: include_str!("wgsl/sparkles.wgsl"),
        entry: "sparklesFragment",
        uniform_size: 32,
    },
    Shader {
        id: "glitch",
        source: include_str!("wgsl/glitch.wgsl"),
        entry: "glitchFragment",
        uniform_size: 32,
    },
    Shader {
        id: "pixelate",
        source: include_str!("wgsl/pixelate.wgsl"),
        entry: "pixelateFragment",
        uniform_size: 32,
    },
    Shader {
        id: "chromatic",
        source: include_str!("wgsl/chromatic.wgsl"),
        entry: "chromaticFragment",
        uniform_size: 32,
    },
    Shader {
        id: "radialBlur",
        source: include_str!("wgsl/radialBlur.wgsl"),
        entry: "radialBlurFragment",
        uniform_size: 32,
    },
    Shader {
        id: "fade",
        source: include_str!("wgsl/fade.wgsl"),
        entry: "fadeFragment",
        uniform_size: 16,
    },
    Shader {
        id: "wipe",
        source: include_str!("wgsl/wipe.wgsl"),
        entry: "wipeFragment",
        uniform_size: 16,
    },
    Shader {
        id: "slide",
        source: include_str!("wgsl/slide.wgsl"),
        entry: "slideFragment",
        uniform_size: 16,
    },
    Shader {
        id: "flip",
        source: include_str!("wgsl/flip.wgsl"),
        entry: "flipFragment",
        uniform_size: 16,
    },
    Shader {
        id: "clockWipe",
        source: include_str!("wgsl/clockWipe.wgsl"),
        entry: "clockWipeFragment",
        uniform_size: 16,
    },
    Shader {
        id: "iris",
        source: include_str!("wgsl/iris.wgsl"),
        entry: "irisFragment",
        uniform_size: 16,
    },
    Shader {
        id: "liquidDistort",
        source: include_str!("wgsl/liquidDistort.wgsl"),
        entry: "liquidDistortFragment",
        uniform_size: 48,
    },
    Shader {
        id: "lensWarpZoom",
        source: include_str!("wgsl/lensWarpZoom.wgsl"),
        entry: "lensWarpZoomFragment",
        uniform_size: 48,
    },
    Shader {
        id: "lightLeakBurn",
        source: include_str!("wgsl/lightLeakBurn.wgsl"),
        entry: "lightLeakBurnFragment",
        uniform_size: 48,
    },
    Shader {
        id: "filmGateSlip",
        source: include_str!("wgsl/filmGateSlip.wgsl"),
        entry: "filmGateSlipFragment",
        uniform_size: 48,
    },
];

const PREMULTIPLY_WGSL: &str = r"
@group(0) @binding(0) var picture: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn premultiply(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let c = textureLoad(picture, vec2<i32>(at.xy), 0);
    return vec4<f32>(c.rgb * c.a, c.a);
}

@fragment
fn copy(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(picture, vec2<i32>(at.xy), 0);
}

@fragment
fn straighten(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let c = textureLoad(picture, vec2<i32>(at.xy), 0);
    if (c.a <= 1.0e-6) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(c.rgb / c.a, clamp(c.a, 0.0, 1.0));
}
";

const MASK_COMPOSITE_WGSL: &str = r"
struct MaskParams {
    left_alpha: f32,
    right_alpha: f32,
    invert_mask: f32,
    _pad: f32,
}
@group(0) @binding(0) var left_tex: texture_2d<f32>;
@group(0) @binding(1) var right_tex: texture_2d<f32>;
@group(0) @binding(2) var mask_tex: texture_2d<f32>;
@group(0) @binding(3) var<uniform> params: MaskParams;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let coord = vec2<i32>(at.xy);
    let l = textureLoad(left_tex, coord, 0);
    let r = textureLoad(right_tex, coord, 0);
    let m_raw = textureLoad(mask_tex, coord, 0).a;
    let m = select(m_raw, 1.0 - m_raw, params.invert_mask > 0.5);
    let la = clamp(l.a * params.left_alpha * m, 0.0, 1.0);
    let ra = clamp(r.a * params.right_alpha, 0.0, 1.0);
    let l_pre = l.rgb * la;
    let r_pre = r.rgb * ra;
    let out_a = la + ra * (1.0 - la);
    if (out_a <= 0.0) {
        return vec4<f32>(0.0);
    }
    let out_rgb = (l_pre + r_pre * (1.0 - la)) / out_a;
    return vec4<f32>(out_rgb, out_a);
}
";

pub struct TransitionPainter {
    format: wgpu::TextureFormat,
    working: WorkingFormat,
    sampler: wgpu::Sampler,
    layout: wgpu::BindGroupLayout,
    pipelines: HashMap<&'static str, wgpu::RenderPipeline>,
    load_layout: wgpu::BindGroupLayout,
    premultiply: wgpu::RenderPipeline,
    straighten: wgpu::RenderPipeline,
    mask_layout: wgpu::BindGroupLayout,
    mask_composite: wgpu::RenderPipeline,
    mutation: u32,
    nearest: wgpu::Sampler,
    copy: wgpu::RenderPipeline,
    pool: TexturePool,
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

impl TransitionPainter {
    /// `format` is the format of the pictures the painter returns; `working` is the precision of its intermediates.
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
            mutation: 0,
            nearest,
            copy,
            pool,
        })
    }

    pub fn with_mutation(mut self, mutation: u32) -> Self {
        self.mutation = mutation;
        self
    }

    pub fn has(&self, id: &str) -> bool {
        self.pipelines.contains_key(id)
    }

    fn pass(
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        pipeline: &wgpu::RenderPipeline,
        group: &wgpu::BindGroup,
        vertices: u32,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("transition"),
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
        id: &str,
        uniforms: &[f32],
        participants: [&Picture; 2],
        (width, height): (u32, u32),
    ) -> Result<Picture, String> {
        let pipeline = self
            .pipelines
            .get(id)
            .ok_or_else(|| format!("the transition `{id}`, which 0.1.11 has no shader for"))?;
        let shader = SHADERS
            .iter()
            .find(|s| s.id == id)
            .ok_or_else(|| format!("the transition `{id}`, which 0.1.11 has no shader for"))?;
        if uniforms.len() as u64 * 4 != shader.uniform_size {
            return Err(format!(
                "the transition `{id}` takes {} bytes of uniforms, not {}",
                shader.uniform_size,
                uniforms.len() * 4
            ));
        }
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let load = |view: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("transition load"),
                layout: &self.load_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                }],
            })
        };
        let inputs = participants.map(|p| {
            let t = self.pool.take(
                device,
                "transition input",
                (width, height),
                working::texture_format(self.working),
                usage,
            );
            let convert = if self.mutation == 2 {
                &self.copy
            } else {
                &self.premultiply
            };
            Self::pass(encoder, t.view(), convert, &load(p.level(0)), 3);
            t
        });
        let bytes: Vec<u8> = uniforms.iter().flat_map(|w| w.to_le_bytes()).collect();
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("transition uniforms"),
            size: bytes.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: true,
        });
        if let Ok(mut mapped) = buffer.slice(..).get_mapped_range_mut() {
            mapped.copy_from_slice(&bytes);
        }
        buffer.unmap();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("transition"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Sampler(if self.mutation == 1 {
                        &self.nearest
                    } else {
                        &self.sampler
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(inputs[0].view()),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(inputs[1].view()),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: buffer.as_entire_binding(),
                },
            ],
        });
        let drawn = self.pool.take(
            device,
            "transition drawn",
            (width, height),
            working::texture_format(self.working),
            usage,
        );
        Self::pass(encoder, drawn.view(), pipeline, &group, 6);
        drop(group);
        drop(inputs);
        let result = self.pool.take(
            device,
            "transition picture",
            (width, height),
            self.format,
            usage,
        );
        Self::pass(
            encoder,
            result.view(),
            &self.straighten,
            &load(drawn.view()),
            3,
        );
        Ok(Picture::from_pooled(result))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint_masked(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        participants: [&Picture; 2],
        mask: &Picture,
        left_alpha: f32,
        right_alpha: f32,
        invert_mask: bool,
        (width, height): (u32, u32),
    ) -> Picture {
        let params: [f32; 4] = [
            left_alpha,
            right_alpha,
            if invert_mask { 1.0 } else { 0.0 },
            0.0,
        ];
        let bytes: Vec<u8> = params.iter().flat_map(|v| v.to_le_bytes()).collect();
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("transition mask params"),
            size: bytes.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: true,
        });
        if let Ok(mut mapped) = buffer.slice(..).get_mapped_range_mut() {
            mapped.copy_from_slice(&bytes);
        }
        buffer.unmap();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("transition mask composite"),
            layout: &self.mask_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(participants[0].level(0)),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(participants[1].level(0)),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(mask.level(0)),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: buffer.as_entire_binding(),
                },
            ],
        });
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let result = self.pool.take(
            device,
            "transition mask picture",
            (width, height),
            self.format,
            usage,
        );
        Self::pass(encoder, result.view(), &self.mask_composite, &group, 3);
        Picture::from_pooled(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::Gpu;

    #[test]
    fn every_shader_of_0_1_11_compiles() {
        let gpu = Gpu::new(true).expect("the GPU");
        let painter = TransitionPainter::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float16,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(SHADERS.len(), 21);
        assert!(SHADERS.iter().all(|s| painter.has(s.id)));
    }

    #[test]
    fn half_float_transitions_preserve_sub_8bit_precision_and_reuse_pool() {
        let gpu = Gpu::new(true).expect("the GPU");
        let pool = TexturePool::default();
        let painter = TransitionPainter::with_pool(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
            pool.clone(),
        )
        .expect("painter");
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
        let make_half = |v: f32| {
            let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("half"),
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
            Picture::from_view(tex.create_view(&Default::default()))
        };
        let a = make_half(128.0 / 255.0);
        let b = make_half(129.0 / 255.0);
        let uniforms = [0.5f32, 0.0, 0.0, 0.0];
        let mut out_pic = None;
        for _ in 0..3 {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            out_pic = Some(
                painter
                    .paint(
                        &gpu.device,
                        &mut enc,
                        "dissolve",
                        &uniforms,
                        [&a, &b],
                        (4, 4),
                    )
                    .expect("paint"),
            );
            gpu.queue.submit([enc.finish()]);
        }
        let made_after_steady = pool.made();
        {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let _ = painter
                .paint(
                    &gpu.device,
                    &mut enc,
                    "dissolve",
                    &uniforms,
                    [&a, &b],
                    (4, 4),
                )
                .expect("paint");
            gpu.queue.submit([enc.finish()]);
        }
        assert_eq!(pool.made(), made_after_steady, "steady-state pool reuse");

        let pic = out_pic.unwrap();
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: 256 * 4,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("copy"),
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
        let comp = crate::compositing::Compositor::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        );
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
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        comp.encode_picture(&gpu.device, &mut enc, &tex, &[(placement, &pic)]);
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: Some(4),
                },
            },
            tex.size(),
        );
        gpu.queue.submit([enc.finish()]);
        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let bytes = slice.get_mapped_range().unwrap();
        let v = f16_to_f32([bytes[0], bytes[1]]);
        let expected = 128.5 / 255.0;
        assert!(
            (v - expected).abs() < 0.001,
            "expected ~{expected}, got {v} (should not snap to 8-bit 128 or 129)"
        );
        assert!((v * 255.0 - 128.0).abs() > 0.25 && (v * 255.0 - 129.0).abs() > 0.25);
        assert!(pool.reused() > 0);
    }

    fn upload_rgba16f(gpu: &Gpu, w: u32, h: u32, pixels: &[[f32; 4]]) -> (wgpu::Texture, Picture) {
        fn to_f16(v: f32) -> u16 {
            let bits = v.to_bits();
            let sign = ((bits >> 16) & 0x8000) as u16;
            let exp = ((bits >> 23) & 0xff) as i32;
            let frac = bits & 0x7f_ffff;
            if exp == 0xff {
                return sign | 0x7c00 | if frac == 0 { 0 } else { 1 };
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
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("transition test src"),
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
        let padded = row_bytes.div_ceil(256) * 256;
        let mut raw = vec![0u8; padded * h as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let p = pixels[y * w as usize + x];
                for (c, &v) in p.iter().enumerate() {
                    let off = y * padded + x * 8 + c * 2;
                    raw[off..off + 2].copy_from_slice(&to_f16(v).to_le_bytes());
                }
            }
        }
        gpu.queue.write_texture(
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

    fn read_pic_f32(gpu: &Gpu, pic: &Picture, w: u32, h: u32) -> Vec<[f32; 4]> {
        fn from_f16(lo: u8, hi: u8) -> f32 {
            let h = u16::from_le_bytes([lo, hi]);
            let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
            let exp = i32::from((h >> 10) & 0x1f);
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
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("transition test out"),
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
        let comp = crate::compositing::Compositor::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        );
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
            label: Some("readback"),
            size: (padded * h as usize) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        comp.encode_picture(&gpu.device, &mut enc, &tex, &[(placement, pic)]);
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded as u32),
                    rows_per_image: Some(h),
                },
            },
            tex.size(),
        );
        gpu.queue.submit([enc.finish()]);
        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let bytes = slice.get_mapped_range().unwrap();
        let mut out = Vec::with_capacity((w * h) as usize);
        for y in 0..h as usize {
            for x in 0..w as usize {
                let off = y * padded + x * 8;
                out.push([
                    from_f16(bytes[off], bytes[off + 1]),
                    from_f16(bytes[off + 2], bytes[off + 3]),
                    from_f16(bytes[off + 4], bytes[off + 5]),
                    from_f16(bytes[off + 6], bytes[off + 7]),
                ]);
            }
        }
        out
    }

    #[test]
    fn float32_transitions_carry_values_above_one_where_float16_clips_them() {
        use crate::working::pictures::{read_picture_rgba32f, upload_rgba32f_picture};
        let gpu = Gpu::new(true).expect("the GPU");
        let (w, h) = (8u32, 8u32);
        let plate = [[2.0f32, 2.0, 2.0, 1.0]; 64];
        // Halfway through an additive dissolve of two 2.0 plates: 2.0 plus a flash of (2 + 2) * 0.22.
        let uniforms = [0.5, w as f32, h as f32, 0.0];
        let float32 = TransitionPainter::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
        )
        .expect("float32 painter");
        let (_ta, a) = upload_rgba32f_picture(&gpu.device, &gpu.queue, w, h, &plate);
        let (_tb, b) = upload_rgba32f_picture(&gpu.device, &gpu.queue, w, h, &plate);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let pic = float32
            .paint(
                &gpu.device,
                &mut enc,
                "additiveDissolve",
                &uniforms,
                [&a, &b],
                (w, h),
            )
            .expect("float32 additive dissolve");
        gpu.queue.submit([enc.finish()]);
        let got = read_picture_rgba32f(&gpu, &pic, w, h)[3 * 8 + 3];
        assert!(
            got[..3].iter().all(|c| (c - 2.88).abs() < 1e-3),
            "float32 additive dissolve: {got:?}"
        );

        let float16 = TransitionPainter::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        )
        .expect("float16 painter");
        let (_ta, a16) = upload_rgba16f(&gpu, w, h, &plate);
        let (_tb, b16) = upload_rgba16f(&gpu, w, h, &plate);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let pic = float16
            .paint(
                &gpu.device,
                &mut enc,
                "additiveDissolve",
                &uniforms,
                [&a16, &b16],
                (w, h),
            )
            .expect("float16 additive dissolve");
        gpu.queue.submit([enc.finish()]);
        let got = read_pic_f32(&gpu, &pic, w, h)[3 * 8 + 3];
        assert!(
            got[..3].iter().all(|c| (c - 1.0).abs() < 1e-3),
            "float16 additive dissolve clips at 1.0: {got:?}"
        );
    }

    #[test]
    fn comp7_transitions_preserve_premul_and_transparent_flip_oob() {
        let gpu = Gpu::new(true).expect("the GPU");
        let painter = TransitionPainter::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        )
        .expect("painter");

        let (w, h) = (16u32, 16u32);
        let opaque = [[1.0f32, 0.5, 0.2, 1.0]; 256];
        let (_ta, pic_a) = upload_rgba16f(&gpu, w, h, &opaque);
        let (_tb, pic_b) = upload_rgba16f(&gpu, w, h, &opaque);

        // 1. Flip OOB must be transparent (alpha == 0), not opaque black
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let flip_pic = painter
            .paint(
                &gpu.device,
                &mut enc,
                "flip",
                &[0.35, w as f32, h as f32, 0.0],
                [&pic_a, &pic_b],
                (w, h),
            )
            .expect("flip");
        gpu.queue.submit([enc.finish()]);
        let flip_out = read_pic_f32(&gpu, &flip_pic, w, h);
        assert!(
            flip_out[0][3] < 0.01,
            "flip OOB corner must be transparent, got {:?}",
            flip_out[0]
        );

        // 2. Semi-transparent & transparent inputs must never violate premul (straight rgb <= 1.05, finite)
        let mut half_alpha = [[0.0f32; 4]; 256];
        for y in 0..16 {
            for x in 0..16 {
                half_alpha[y * 16 + x] = if x < 8 {
                    [0.9, 0.6, 0.3, 0.05]
                } else {
                    [0.0, 0.0, 0.0, 0.0]
                };
            }
        }
        let (_tl, left_semi) = upload_rgba16f(&gpu, w, h, &half_alpha);
        let (_tr, right_semi) = upload_rgba16f(&gpu, w, h, &[[0.2, 0.4, 0.8, 0.02]; 256]);
        let (_te, empty_tex) = upload_rgba16f(&gpu, w, h, &[[0.0, 0.0, 0.0, 0.0]; 256]);

        let cases: [(&str, Vec<f32>, bool); 7] = [
            (
                "sparkles",
                vec![0.5, 16.0, 16.0, 1.2, 1.5, 1.0, 1.5, 0.0],
                false,
            ),
            (
                "lightLeakBurn",
                vec![0.5, 16.0, 16.0, 0.0, 1.5, 1.0, 0.5, 1.5, 0.2, 1.0, 0.0, 0.0],
                false,
            ),
            (
                "chromatic",
                vec![0.5, 16.0, 16.0, 0.0, 2.0, 1.5, 0.0, 0.0],
                true,
            ),
            (
                "filmGateSlip",
                vec![0.5, 16.0, 16.0, 1.0, 1.0, 1.5, 0.3, 1.0, 1.5, 1.0, 0.0, 0.0],
                true,
            ),
            (
                "lensWarpZoom",
                vec![0.5, 16.0, 16.0, 1.0, 1.0, 1.0, 1.5, 0.5, 0.5, 0.5, 1.5, 0.0],
                true,
            ),
            (
                "liquidDistort",
                vec![0.5, 16.0, 16.0, 0.0, 1.5, 3.0, 1.0, 0.2, 1.5, 1.0, 1.5, 0.0],
                true,
            ),
            (
                "glitch",
                vec![0.5, 16.0, 16.0, 1.5, 4.0, 2.0, 0.0, 0.0],
                true,
            ),
        ];

        for (id, u, zero_on_empty) in &cases {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let pic = painter
                .paint(
                    &gpu.device,
                    &mut enc,
                    id,
                    u,
                    [&left_semi, &right_semi],
                    (w, h),
                )
                .unwrap_or_else(|e| panic!("{id}: {e}"));
            gpu.queue.submit([enc.finish()]);
            let out = read_pic_f32(&gpu, &pic, w, h);
            for (i, px) in out.iter().enumerate() {
                assert!(
                    px.iter().all(|v| v.is_finite()),
                    "{id} pixel {i} non-finite: {:?}",
                    px
                );
                assert!(
                    px[0] <= 1.05 && px[1] <= 1.05 && px[2] <= 1.05,
                    "{id} pixel {i} violated premul invariant (exploded straight RGB): {:?}",
                    px
                );
            }

            if *zero_on_empty {
                let mut enc = gpu.device.create_command_encoder(&Default::default());
                let pic_e = painter
                    .paint(
                        &gpu.device,
                        &mut enc,
                        id,
                        u,
                        [&empty_tex, &empty_tex],
                        (w, h),
                    )
                    .unwrap_or_else(|e| panic!("{id} empty: {e}"));
                gpu.queue.submit([enc.finish()]);
                let out_e = read_pic_f32(&gpu, &pic_e, w, h);
                for (i, px) in out_e.iter().enumerate() {
                    assert!(
                        px[3] < 0.01
                            && px[0].abs() < 0.01
                            && px[1].abs() < 0.01
                            && px[2].abs() < 0.01,
                        "{id} on transparent inputs leaked pixel {i}: {:?}",
                        px
                    );
                }
            }
        }
    }
}
