use crate::wgpu_util;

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
        let module = wgpu_util::wgsl_module(device, "reduce", REDUCE_WGSL);
        let pipeline = wgpu_util::fullscreen_pipeline(
            device,
            "reduce",
            None,
            &module,
            "vertexMain",
            "fragmentMain",
            format.into(),
        );
        let sampler = wgpu_util::linear_sampler(device, "reduce");
        Self { pipeline, sampler }
    }

    pub fn encode(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::Texture,
        target: &wgpu::Texture,
    ) {
        let sx = source.width() as f32 / target.width() as f32;
        let sy = source.height() as f32 / target.height() as f32;
        let taps = |s: f32| ((s / 2.0).ceil() as u32).max(1);
        let mut bytes = Vec::with_capacity(16);
        bytes.extend_from_slice(&sx.to_le_bytes());
        bytes.extend_from_slice(&sy.to_le_bytes());
        bytes.extend_from_slice(&taps(sx).to_le_bytes());
        bytes.extend_from_slice(&taps(sy).to_le_bytes());
        let uniform = wgpu_util::uniform_buffer(device, "reduce", &bytes);
        let view = source.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("reduce"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu_util::bg_view(0, &view),
                wgpu_util::bg_sampler(1, &self.sampler),
                wgpu_util::bg_buffer(2, &uniform),
            ],
        });
        let target_view = target.create_view(&Default::default());
        wgpu_util::draw_fullscreen(
            encoder,
            Some("reduce"),
            &target_view,
            wgpu::LoadOp::Clear(wgpu::Color::BLACK),
            &self.pipeline,
            &group,
        );
    }
}
