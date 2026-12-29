struct SharpenParams { amount: f32, radius: f32, width: f32, height: f32 };
@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: SharpenParams;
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
fn sharpenFragment(input: VertexOutput) -> @location(0) vec4f {
  let texelSize = vec2f(1.0 / max(params.width, 1.0), 1.0 / max(params.height, 1.0));
  let center = textureSample(inputTex, texSampler, input.uv);
  if (center.a <= 1.0e-6) {
    return vec4f(0.0);
  }
  var blurPremul = vec4f(0.0);
  var totalWeight = 0.0;
  let samples = 3;
  let sigma = params.radius * 0.5 + 0.5;
  for (var x = -samples; x <= samples; x++) {
    for (var y = -samples; y <= samples; y++) {
      let offset = vec2f(f32(x), f32(y)) * texelSize * params.radius;
      let distSq = f32(x * x + y * y);
      let weight = exp(-distSq / (2.0 * sigma * sigma));
      blurPremul += samplePremulBilinear(input.uv + offset) * weight;
      totalWeight += weight;
    }
  }
  blurPremul /= totalWeight;
  let blurRgb = select(vec3f(0.0), blurPremul.rgb / blurPremul.a, blurPremul.a > 1.0e-6);
  let sharpened = center.rgb + (center.rgb - blurRgb) * params.amount;
  return vec4f(max(sharpened, vec3f(0.0)), center.a);
}