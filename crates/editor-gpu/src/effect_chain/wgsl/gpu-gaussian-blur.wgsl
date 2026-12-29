struct VertexOutput {
  @builtin(position) position: vec4f,
  @location(0) uv: vec2f,
};

@vertex
fn vertexMain(@builtin(vertex_index) vertexIndex: u32) -> VertexOutput {
  var positions = array<vec2f, 6>(
    vec2f(-1.0, -1.0),
    vec2f(1.0, -1.0),
    vec2f(-1.0, 1.0),
    vec2f(-1.0, 1.0),
    vec2f(1.0, -1.0),
    vec2f(1.0, 1.0)
  );
  var uvs = array<vec2f, 6>(
    vec2f(0.0, 1.0),
    vec2f(1.0, 1.0),
    vec2f(0.0, 0.0),
    vec2f(0.0, 0.0),
    vec2f(1.0, 1.0),
    vec2f(1.0, 0.0)
  );
  var output: VertexOutput;
  output.position = vec4f(positions[vertexIndex], 0.0, 1.0);
  output.uv = uvs[vertexIndex];
  return output;
}

struct GaussianBlurParams { radius: f32, width: f32, height: f32, samples: f32 };
@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: GaussianBlurParams;

const MAX_PAIRED_RADIUS: f32 = 128.0;

fn gaussianBlur1D(uv: vec2f, axis: vec2f) -> vec4f {
  if (params.radius < 0.5) {
    return textureSampleLevel(inputTex, texSampler, uv, 0.0);
  }
  let dims = max(vec2f(textureDimensions(inputTex, 0)), vec2f(1.0));
  let paramExtent = select(max(params.height, 1.0), max(params.width, 1.0), axis.x > 0.5);
  let dimExtent = select(dims.y, dims.x, axis.x > 0.5);
  let rTex = params.radius * (dimExtent / paramExtent);
  if (rTex < 0.25) {
    return textureSampleLevel(inputTex, texSampler, uv, 0.0);
  }
  let texel = axis / dims;
  let sigma = rTex / 3.0;
  let twoSigmaSq = 2.0 * sigma * sigma;
  var accum = textureSampleLevel(inputTex, texSampler, uv, 0.0);
  var totalWeight = 1.0;

  if (rTex <= MAX_PAIRED_RADIUS) {
    let maxTap = i32(ceil(rTex));
    var k = 1;
    loop {
      if (k > maxTap) { break; }
      if (k + 1 <= maxTap) {
        let d0 = f32(k);
        let d1 = f32(k + 1);
        let w0 = exp(-(d0 * d0) / twoSigmaSq);
        let w1 = exp(-(d1 * d1) / twoSigmaSq);
        let w = w0 + w1;
        let off = (d0 + w1 / max(w, 1.0e-20)) * texel;
        accum += (textureSampleLevel(inputTex, texSampler, uv + off, 0.0)
                + textureSampleLevel(inputTex, texSampler, uv - off, 0.0)) * w;
        totalWeight += 2.0 * w;
        k += 2;
      } else {
        let d0 = f32(k);
        let w0 = exp(-(d0 * d0) / twoSigmaSq);
        let off = d0 * texel;
        accum += (textureSampleLevel(inputTex, texSampler, uv + off, 0.0)
                + textureSampleLevel(inputTex, texSampler, uv - off, 0.0)) * w0;
        totalWeight += 2.0 * w0;
        k += 1;
      }
    }
  } else {
    let stepPx = rTex / 64.0;
    for (var k = 1; k <= 64; k = k + 1) {
      let d = f32(k) * stepPx;
      let w = exp(-(d * d) / twoSigmaSq);
      let off = d * texel;
      accum += (textureSampleLevel(inputTex, texSampler, uv + off, 0.0)
              + textureSampleLevel(inputTex, texSampler, uv - off, 0.0)) * w;
      totalWeight += 2.0 * w;
    }
  }
  return accum / totalWeight;
}

@fragment
fn gaussianBlurPremul(input: VertexOutput) -> @location(0) vec4f {
  let c = textureLoad(inputTex, vec2i(input.position.xy), 0);
  return vec4f(c.rgb * c.a, c.a);
}

@fragment
fn gaussianBlurH(input: VertexOutput) -> @location(0) vec4f {
  return gaussianBlur1D(input.uv, vec2f(1.0, 0.0));
}

@fragment
fn gaussianBlurV(input: VertexOutput) -> @location(0) vec4f {
  let premul = gaussianBlur1D(input.uv, vec2f(0.0, 1.0));
  if (premul.a <= 1.0e-6) {
    return vec4f(0.0);
  }
  return vec4f(premul.rgb / premul.a, clamp(premul.a, 0.0, 1.0));
}
