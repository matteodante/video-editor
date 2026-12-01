// Copied unchanged from 0.1.11 by v2/tools/extract-wgsl.ts: studio/src/studio/motion-blur/vector-kernels.ts LINEAR_WGSL. Edit there or re-run the tool.

@vertex
fn vertexMain(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
  var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  return vec4f(corners[index], 0.0, 1.0);
}


fn to_linear(code: vec3f) -> vec3f {
  let a = abs(code);
  let low = a / 12.92;
  let high = pow((a + vec3f(0.055)) / 1.055, vec3f(2.4));
  return sign(code) * select(high, low, a <= vec3f(0.04045));
}

fn from_linear(linear: vec3f) -> vec3f {
  let a = abs(linear);
  let low = a * 12.92;
  let high = 1.055 * pow(a, vec3f(1.0 / 2.4)) - vec3f(0.055);
  return sign(linear) * select(high, low, a <= vec3f(0.0031308));
}

// The GPU truncates the value it stores in a half float: the encoded picture is rounded to the nearest half first.
fn round_half(value: vec3f) -> vec3f {
  let a = abs(value);
  let step = exp2(floor(log2(max(a, vec3f(6.1035156e-5)))) - 10.0);
  return sign(value) * round(a / step) * step;
}

@group(0) @binding(0) var picture: texture_2d<f32>;

@fragment
fn fragmentMain(@builtin(position) position: vec4f) -> @location(0) vec4f {
  let texel = textureLoad(picture, vec2i(position.xy), 0);
  return vec4f(to_linear(texel.rgb), texel.a);
}
