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

// Uses one channel of another layer as this layer's matte. channel: 0 alpha, 1 luminance, 2 red, 3 green, 4 blue
// (colour channels of the premultiplied layer, so transparent reads 0).
struct SetMatteParams { channel: f32, invert: f32, _p0: f32, _p1: f32 };
@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: SetMatteParams;
@group(0) @binding(3) var layerTex: texture_2d<f32>;

@fragment
fn setMatteFragment(input: VertexOutput) -> @location(0) vec4f {
  let color = textureSampleLevel(inputTex, texSampler, input.uv, 0.0);
  let map = layer_at(input.position);
  let c = i32(round(params.channel));
  var m = clamp(map.a, 0.0, 1.0);
  if (c == 1) { m = luminance(map.rgb); }
  if (c == 2) { m = map.r; }
  if (c == 3) { m = map.g; }
  if (c == 4) { m = map.b; }
  m = clamp(m, 0.0, 1.0);
  if (params.invert > 0.5) { m = 1.0 - m; }
  return color * m;
}
