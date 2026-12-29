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

struct BoxBlurParams { radius: f32, width: f32, height: f32, _pad: f32 };
@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: BoxBlurParams;

// Upper radius clamp prevents pathological GPU stalls on huge radii while covering full slider range.
const MAX_BOX_RADIUS: i32 = 128;

fn boxBlur1D(uv: vec2f, axis: vec2f) -> vec4f {
  if (params.radius < 0.5) {
    return textureSampleLevel(inputTex, texSampler, uv, 0.0);
  }
  let dims = max(vec2f(textureDimensions(inputTex, 0)), vec2f(1.0));
  let paramExtent = select(max(params.height, 1.0), max(params.width, 1.0), axis.x > 0.5);
  let dimExtent = select(dims.y, dims.x, axis.x > 0.5);
  let rTex = params.radius * (dimExtent / paramExtent);
  let samples = clamp(i32(rTex), 0, MAX_BOX_RADIUS);
  if (samples <= 0) {
    return textureSampleLevel(inputTex, texSampler, uv, 0.0);
  }
  let texel = axis / dims;
  var accum = textureSampleLevel(inputTex, texSampler, uv, 0.0);
  var totalWeight = 1.0;
  var k = 1;
  loop {
    if (k > samples) { break; }
    if (k + 1 <= samples) {
      let off = (f32(k) + 0.5) * texel;
      accum += (textureSampleLevel(inputTex, texSampler, uv + off, 0.0)
              + textureSampleLevel(inputTex, texSampler, uv - off, 0.0)) * 2.0;
      totalWeight += 4.0;
      k += 2;
    } else {
      let off = f32(k) * texel;
      accum += textureSampleLevel(inputTex, texSampler, uv + off, 0.0)
             + textureSampleLevel(inputTex, texSampler, uv - off, 0.0);
      totalWeight += 2.0;
      k += 1;
    }
  }
  return accum / totalWeight;
}

@fragment
fn boxBlurPremul(input: VertexOutput) -> @location(0) vec4f {
  let c = textureLoad(inputTex, vec2i(input.position.xy), 0);
  return vec4f(c.rgb * c.a, c.a);
}

@fragment
fn boxBlurH(input: VertexOutput) -> @location(0) vec4f {
  return boxBlur1D(input.uv, vec2f(1.0, 0.0));
}

@fragment
fn boxBlurV(input: VertexOutput) -> @location(0) vec4f {
  let premul = boxBlur1D(input.uv, vec2f(0.0, 1.0));
  if (premul.a <= 1.0e-6) {
    return vec4f(0.0);
  }
  return vec4f(premul.rgb / premul.a, clamp(premul.a, 0.0, 1.0));
}
