@vertex
fn vs(@builtin(vertex_index) vertexIndex: u32) -> @builtin(position) vec4f {
  var positions = array<vec2f, 3>(
    vec2f(-1.0, -3.0),
    vec2f(3.0, 1.0),
    vec2f(-1.0, 1.0)
  );
  return vec4f(positions[vertexIndex], 0.0, 1.0);
}

struct Uniforms {
  gridMin: vec4f,
  gridMax: vec4f,
  shaperMin: vec4f,
  shaperMax: vec4f,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;
@group(0) @binding(1) var inputTexture: texture_2d<f32>;
@group(0) @binding(2) var lutTexture: texture_3d<f32>;
@group(0) @binding(3) var shaperTexture: texture_2d<f32>;

const SHAPER_SIZE: f32 = 1024.0;

fn shaperChannel(value: f32, minimum: f32, maximum: f32, channel: u32) -> f32 {
  let range = maximum - minimum;
  let valid = abs(range) > 1.0e-6;
  let safeRange = select(1.0, range, valid);
  let normalized = select(0.0, clamp((value - minimum) / safeRange, 0.0, 1.0), valid);
  let coordinate = normalized * (SHAPER_SIZE - 1.0);
  let index = min(i32(floor(coordinate)), i32(SHAPER_SIZE) - 2);
  let fraction = coordinate - f32(index);
  let lower = textureLoad(shaperTexture, vec2i(index, 0), 0);
  let upper = textureLoad(shaperTexture, vec2i(index + 1, 0), 0);
  return lower[channel] + (upper[channel] - lower[channel]) * fraction;
}

fn shaper(value: vec3f) -> vec3f {
  if (uniforms.shaperMin.w < 0.5) {
    return value;
  }
  return vec3f(
    shaperChannel(value.x, uniforms.shaperMin.x, uniforms.shaperMax.x, 0u),
    shaperChannel(value.y, uniforms.shaperMin.y, uniforms.shaperMax.y, 1u),
    shaperChannel(value.z, uniforms.shaperMin.z, uniforms.shaperMax.z, 2u),
  );
}

fn corner(cell: vec3u, offset: vec3u) -> vec4f {
  return textureLoad(lutTexture, vec3i(cell + offset), 0);
}

fn tetrahedral(cell: vec3u, f: vec3f) -> vec3f {
  let c000 = corner(cell, vec3u(0u, 0u, 0u));
  let c100 = corner(cell, vec3u(1u, 0u, 0u));
  let c010 = corner(cell, vec3u(0u, 1u, 0u));
  let c110 = corner(cell, vec3u(1u, 1u, 0u));
  let c001 = corner(cell, vec3u(0u, 0u, 1u));
  let c101 = corner(cell, vec3u(1u, 0u, 1u));
  let c011 = corner(cell, vec3u(0u, 1u, 1u));
  let c111 = corner(cell, vec3u(1u, 1u, 1u));
  var a = c000.rgb;
  var b = c100.rgb;
  var c = c110.rgb;
  var d = c111.rgb;
  var w0 = 1.0 - f.x;
  var w1 = f.x - f.y;
  var w2 = f.y - f.z;
  var w3 = f.z;
  if (f.x > f.y) {
    if (f.y <= f.z) {
      if (f.x > f.z) {
        b = c100.rgb;
        c = c101.rgb;
        d = c111.rgb;
        w0 = 1.0 - f.x;
        w1 = f.x - f.z;
        w2 = f.z - f.y;
        w3 = f.y;
      } else {
        b = c001.rgb;
        c = c101.rgb;
        d = c111.rgb;
        w0 = 1.0 - f.z;
        w1 = f.z - f.x;
        w2 = f.x - f.y;
        w3 = f.y;
      }
    }
  } else if (f.z > f.y) {
    b = c001.rgb;
    c = c011.rgb;
    d = c111.rgb;
    w0 = 1.0 - f.z;
    w1 = f.z - f.y;
    w2 = f.y - f.x;
    w3 = f.x;
  } else if (f.z > f.x) {
    b = c010.rgb;
    c = c011.rgb;
    d = c111.rgb;
    w0 = 1.0 - f.y;
    w1 = f.y - f.z;
    w2 = f.z - f.x;
    w3 = f.x;
  } else {
    b = c010.rgb;
    c = c110.rgb;
    d = c111.rgb;
    w0 = 1.0 - f.y;
    w1 = f.y - f.x;
    w2 = f.x - f.z;
    w3 = f.z;
  }
  return a * w0 + b * w1 + c * w2 + d * w3;
}

@fragment
fn fragmentMain(@builtin(position) position: vec4f) -> @location(0) vec4f {
  let texel = textureLoad(inputTexture, vec2i(position.xy), 0);
  let source = shaper(texel.rgb);
  let range = uniforms.gridMax.xyz - uniforms.gridMin.xyz;
  let valid = abs(range) > vec3f(1.0e-6);
  let safeRange = select(vec3f(1.0), range, valid);
  let t = select(
    vec3f(0.0),
    clamp((source - uniforms.gridMin.xyz) / safeRange, vec3f(0.0), vec3f(1.0)),
    valid,
  );
  let size = max(u32(uniforms.gridMax.w), 2u);
  let coordinate = t * f32(size - 1u);
  let cell = min(vec3u(coordinate), vec3u(size - 2u));
  let f = coordinate - vec3f(cell);
  let looked = tetrahedral(cell, f);
  return vec4f(mix(texel.rgb, looked, uniforms.gridMin.w), texel.a);
}
