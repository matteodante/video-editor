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

fn luminance(c: vec3f) -> f32 {
  return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

// The other layer, drawn on this layer's canvas (premultiplied, same size), read texel for texel: it may be a
// non-filterable format, so it is never sampled.
fn layer_at(position: vec4f) -> vec4f {
  let size = vec2<i32>(textureDimensions(layerTex));
  let p = clamp(vec2<i32>(position.xy), vec2<i32>(0), size - vec2<i32>(1));
  return textureLoad(layerTex, p, 0);
}

// Blurs this layer by a radius that follows another layer's luminance (transparent reads 0: no blur), up to
// maxBlur pixels, sampling a golden-angle disk.
struct CompoundBlurParams { maxBlur: f32, width: f32, height: f32, invert: f32 };
@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: CompoundBlurParams;
@group(0) @binding(3) var layerTex: texture_2d<f32>;

const GOLDEN_ANGLE: f32 = 2.39996323;

@fragment
fn compoundBlurFragment(input: VertexOutput) -> @location(0) vec4f {
  var amount = clamp(luminance(layer_at(input.position).rgb), 0.0, 1.0);
  if (params.invert > 0.5) { amount = 1.0 - amount; }
  let radius = amount * max(params.maxBlur, 0.0);
  if (radius < 0.5) {
    return textureSampleLevel(inputTex, texSampler, input.uv, 0.0);
  }
  let taps = u32(clamp(radius * radius * 0.75, 8.0, 96.0));
  let texel = vec2f(1.0 / max(params.width, 1.0), 1.0 / max(params.height, 1.0));
  var sum = vec4f(0.0);
  for (var i = 0u; i < taps; i = i + 1u) {
    let r = radius * sqrt((f32(i) + 0.5) / f32(taps));
    let theta = f32(i) * GOLDEN_ANGLE;
    let uv = clamp(input.uv + vec2f(cos(theta), sin(theta)) * r * texel, vec2f(0.0), vec2f(1.0));
    sum = sum + textureSampleLevel(inputTex, texSampler, uv, 0.0);
  }
  return sum / f32(taps);
}
