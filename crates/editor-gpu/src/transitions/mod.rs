//! Transitions (Gate C; `v2/gates/c1-layer/README.md`, "Transitions"): 0.1.11's 21 GPU transition shaders, each module
//! exactly as 0.1.11 compiles it (`wgsl/`, written by `v2/tools/transition-fixture.mjs wgsl` from studio/'s registry:
//! the common prelude with its fullscreen quad, then the shader; never edited here), run as 0.1.11 runs them: both
//! participants as 8-bit premultiplied textures (Chrome's canvases copied with `premultipliedAlpha: true`), a linear
//! clamped sampler, six vertices, the result into an 8-bit premultiplied target (0.1.11's WebGPU canvas), then stored
//! straight in the compositor's format for [`crate::compositing::Compositor`], which reads pictures straight. The
//! uniforms come packed (`editor_core::transitions::uniforms`, held to 0.1.11's `packUniforms`).

use crate::compositing::Picture;
use crate::pool::TexturePool;
use std::collections::HashMap;

/// One of 0.1.11's GPU transitions.
pub struct Shader {
    pub id: &'static str,
    pub source: &'static str,
    pub entry: &'static str,
    /// The uniform buffer's size in bytes (`uniformSize`).
    pub uniform_size: u64,
}

/// 0.1.11's GPU transitions, in its registry's order (`infrastructure/gpu-transitions/registry.ts`).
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

/// The participant's straight picture back to 8-bit premultiplied, the bytes Chrome's canvas held (`textureLoad`, one
/// texel to one texel; the target rounds to the nearest code).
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
    if (c.a <= 0.0) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(c.rgb / c.a, c.a);
}
";

/// Masked transition composite (M6, the 23 Canvas 2D transitions): draws `right` at `right_alpha`
/// underneath, then `left` masked by Vello's `mask.a` (optionally inverted for `destination-out`
/// cutouts like spiral/x) at `left_alpha` via Porter-Duff source-over, returning straight RGBA.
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

/// Runs transitions for canvases of one format.
pub struct TransitionPainter {
    format: wgpu::TextureFormat,
    sampler: wgpu::Sampler,
    layout: wgpu::BindGroupLayout,
    pipelines: HashMap<&'static str, wgpu::RenderPipeline>,
    load_layout: wgpu::BindGroupLayout,
    premultiply: wgpu::RenderPipeline,
    straighten: wgpu::RenderPipeline,
    mask_layout: wgpu::BindGroupLayout,
    mask_composite: wgpu::RenderPipeline,
    /// A check's variant (the gate's mutations; 0 in the product): 1 samples the participants nearest, 2 hands them to
    /// the shader straight instead of premultiplied.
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
    /// A painter whose results are in `format` (the compositor's half-float working space).
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Result<Self, String> {
        Self::with_pool(device, format, TexturePool::default())
    }

    /// A painter sharing `pool` for its intermediate transition textures.
    pub fn with_pool(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        pool: TexturePool,
    ) -> Result<Self, String> {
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
                source: wgpu::ShaderSource::Wgsl(s.source.into()),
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
        let premultiply = load_pipeline(
            device,
            &module,
            &load_pipeline_layout,
            "premultiply",
            wgpu::TextureFormat::Rgba16Float,
        );
        let straighten =
            load_pipeline(device, &module, &load_pipeline_layout, "straighten", format);
        let copy = load_pipeline(
            device,
            &module,
            &load_pipeline_layout,
            "copy",
            wgpu::TextureFormat::Rgba16Float,
        );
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

    /// The painter with a check's variant (`mutation` above).
    pub fn with_mutation(mut self, mutation: u32) -> Self {
        self.mutation = mutation;
        self
    }

    /// Whether 0.1.11 has a GPU transition `id`.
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

    /// Records transition `id` between its `participants` (the outgoing clip's, then the incoming one's: straight
    /// pictures of `size` in the painter's format), with its packed `uniforms`, into `encoder`; the result as a straight
    /// picture of `size`.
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
            .expect("a shader for each pipeline");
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
                wgpu::TextureFormat::Rgba16Float,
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
        buffer
            .slice(..)
            .get_mapped_range_mut()
            .expect("a buffer mapped at creation")
            .copy_from_slice(&bytes);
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
            wgpu::TextureFormat::Rgba16Float,
            usage,
        );
        Self::pass(encoder, drawn.view(), pipeline, &group, 6);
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

    /// Composite two straight participants through a Vello-rasterized mask picture (M6: the 23
    /// Canvas 2D wipe/motion/iris/shape transitions).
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
        buffer
            .slice(..)
            .get_mapped_range_mut()
            .expect("mapped")
            .copy_from_slice(&bytes);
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
        let painter = TransitionPainter::new(&gpu.device, wgpu::TextureFormat::Rgba32Float)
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
        // dissolve at progress 0.5 -> midpoint between 128/255 and 129/255 = 128.5/255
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

        // Read back result from out_pic via copy_texture_to_buffer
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
        // Re-render into `tex` via a quick copy-free paint? Instead just check `pool.reused() > 0` and verify
        // precision by reading back via Compositor into a COPY_SRC target.
        let comp =
            crate::compositing::Compositor::new(&gpu.device, wgpu::TextureFormat::Rgba16Float);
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
}
