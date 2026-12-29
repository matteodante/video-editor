struct MotionBlurParams {
  amount: f32,
  angle: f32,
  shutterAngle: f32,
  samples: f32,
  maxRadius: f32,
  _pad0: f32,
  _pad1: f32,
  _pad2: f32,
};
@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: MotionBlurParams;

fn samplePremulBilinear(uv: vec2f) -> vec4f {
  let dims = vec2i(textureDimensions(inputTex, 0));
  let coord = clamp(uv, vec2f(0.0), vec2f(1.0)) * vec2f(dims) - vec2f(0.5);
  let i0 = vec2i(floor(coord));
  let f = coord - floor(coord);
  let maxC = dims - vec2i(1);
  let t00 = textureLoad(inputTex, clamp(i0, vec2i(0), maxC), 0);
  let t10 = textureLoad(inputTex, clamp(i0 + vec2i(1, 0), vec2i(0), maxC), 0);
  let t01 = textureLoad(inputTex, clamp(i0 + vec2i(0, 1), vec2i(0), maxC), 0);
  let t11 = textureLoad(inputTex, clamp(i0 + vec2i(1, 1), vec2i(0), maxC), 0);
  let p00 = vec4f(t00.rgb * t00.a, t00.a);
  let p10 = vec4f(t10.rgb * t10.a, t10.a);
  let p01 = vec4f(t01.rgb * t01.a, t01.a);
  let p11 = vec4f(t11.rgb * t11.a, t11.a);
  return mix(mix(p00, p10, f.x), mix(p01, p11, f.x), f.y);
}

@fragment
fn motionBlurFragment(input: VertexOutput) -> @location(0) vec4f {
  let exposure = clamp(params.shutterAngle / 360.0, 0.0, 1.0);
  let radius = min(max(params.amount, 0.0) * exposure, params.maxRadius);
  if (radius < 0.001 || exposure < 0.001) {
    return textureSample(inputTex, texSampler, input.uv);
  }
  let direction = vec2f(cos(params.angle), sin(params.angle));
  let samples = i32(clamp(params.samples, 4.0, 32.0));
  var premul = vec4f(0.0);
  var totalWeight = 0.0;
  for (var i = 0; i < samples; i++) {
    let t = (f32(i) / f32(samples - 1) - 0.5) * 2.0;
    let offset = direction * t * radius;
    let weight = exp(-t * t * 2.0);
    premul += samplePremulBilinear(input.uv + offset) * weight;
    totalWeight += weight;
  }
  premul /= totalWeight;
  let rgb = select(vec3f(0.0), premul.rgb / premul.a, premul.a > 1.0e-6);
  return vec4f(rgb, premul.a);
}
