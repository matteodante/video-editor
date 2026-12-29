struct RadialBlurParams { amount: f32, centerX: f32, centerY: f32, samples: f32 };
@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: RadialBlurParams;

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
fn radialBlurFragment(input: VertexOutput) -> @location(0) vec4f {
  let center = vec2f(params.centerX, params.centerY);
  let dir = input.uv - center;
  let dist = length(dir);
  if (params.amount < 0.01) {
    return textureSample(inputTex, texSampler, input.uv);
  }
  var premul = vec4f(0.0);
  let samples = i32(clamp(params.samples, 4.0, 256.0));
  let amount = params.amount * 0.2;
  var totalWeight = 0.0;
  for (var i = 0; i < samples; i++) {
    let t = f32(i) / f32(samples - 1);
    let scale = 1.0 - amount * t * dist;
    let weight = 1.0 - t * 0.5;
    let samplePos = center + dir * scale;
    premul += samplePremulBilinear(samplePos) * weight;
    totalWeight += weight;
  }
  premul /= totalWeight;
  let rgb = select(vec3f(0.0), premul.rgb / premul.a, premul.a > 1.0e-6);
  return vec4f(rgb, premul.a);
}
