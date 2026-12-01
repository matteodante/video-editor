//! 0.1.11's preview frame reduction (`studio/src/studio/render/stages/reduce-frame.ts`, its WGSL copied): each output
//! pixel the mean of the source block it covers, from `ceil(scale / 2)` bilinear taps a side. The engine stages in one
//! pass where it can (`color::YuvToLinear::encode_reduced`, the same numbers for even factors); this is the two-pass
//! form, for other factors and for comparisons.

pub struct Reduce {
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
}

const REDUCE_WGSL: &str = r#"
struct Reduction {
  scale: vec2f,
  taps: vec2u,
}
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var linearSampler: sampler;
@group(0) @binding(2) var<uniform> reduction: Reduction;
@vertex
fn vertexMain(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
  var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  return vec4f(corners[index], 0.0, 1.0);
}
@fragment
fn fragmentMain(@builtin(position) position: vec4f) -> @location(0) vec4f {
  let size = vec2f(textureDimensions(picture));
  let start = floor(position.xy) * reduction.scale;
  let taps = vec2f(reduction.taps);
  let step = reduction.scale / taps;
  var sum = vec4f(0.0);
  for (var y = 0u; y < reduction.taps.y; y += 1u) {
    for (var x = 0u; x < reduction.taps.x; x += 1u) {
      let at = start + (vec2f(f32(x), f32(y)) + 0.5) * step;
      sum += textureSampleLevel(picture, linearSampler, at / size, 0.0);
    }
  }
  return sum / (taps.x * taps.y);
}
"#;

impl Reduce {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("reduce"),
            source: wgpu::ShaderSource::Wgsl(REDUCE_WGSL.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("reduce"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vertexMain"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fragmentMain"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self { pipeline, sampler }
    }

    pub fn encode(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::Texture,
        target: &wgpu::Texture,
    ) {
        use wgpu::util::DeviceExt;
        let sx = source.width() as f32 / target.width() as f32;
        let sy = source.height() as f32 / target.height() as f32;
        let taps = |s: f32| ((s / 2.0).ceil() as u32).max(1);
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&sx.to_le_bytes());
        bytes.extend_from_slice(&sy.to_le_bytes());
        bytes.extend_from_slice(&taps(sx).to_le_bytes());
        bytes.extend_from_slice(&taps(sy).to_le_bytes());
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("reduce"),
            contents: &bytes,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let view = source.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("reduce"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: uniform.as_entire_binding(),
                },
            ],
        });
        let target_view = target.create_view(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("reduce"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}
