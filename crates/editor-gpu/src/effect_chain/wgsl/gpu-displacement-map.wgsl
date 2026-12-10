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

// Displaces this layer by another layer's channels, read as if composited over 50 % grey (transparent: no shift).
// sources: 0 luminance, 1 red, 2 green, 3 blue, 4 alpha, 5 off. A value v shifts by (v - 0.5) * 2 * max pixels.
struct DisplacementParams {
  horizontalSource: f32,
  verticalSource: f32,
  maxHorizontal: f32,
  maxVertical: f32,
  width: f32,
  height: f32,
  wrap: f32,
  _p0: f32,
};
@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: DisplacementParams;
@group(0) @binding(3) var layerTex: texture_2d<f32>;

fn channel(map: vec4f, source: f32) -> f32 {
  let grey = map.rgb + vec3f(0.5 * (1.0 - clamp(map.a, 0.0, 1.0)));
  let s = i32(round(source));
  if (s == 0) { return luminance(grey); }
  if (s == 1) { return grey.r; }
  if (s == 2) { return grey.g; }
  if (s == 3) { return grey.b; }
  if (s == 4) { return clamp(map.a, 0.0, 1.0); }
  return 0.5;
}

@fragment
fn displacementMapFragment(input: VertexOutput) -> @location(0) vec4f {
  let map = layer_at(input.position);
  let shift = vec2f(
    (channel(map, params.horizontalSource) - 0.5) * 2.0 * params.maxHorizontal / max(params.width, 1.0),
    (channel(map, params.verticalSource) - 0.5) * 2.0 * params.maxVertical / max(params.height, 1.0)
  );
  var uv = input.uv + shift;
  if (params.wrap > 0.5) {
    uv = fract(uv);
  } else if (any(uv < vec2f(0.0)) || any(uv > vec2f(1.0))) {
    return vec4f(0.0);
  }
  return textureSampleLevel(inputTex, texSampler, uv, 0.0);
}
