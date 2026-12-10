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

// The other layer, drawn on this layer's canvas (straight colour, as every picture, same size), read texel for texel:
// it may be a non-filterable format, so it is never sampled.
fn layer_at(position: vec4f) -> vec4f {
  let size = vec2<i32>(textureDimensions(layerTex));
  let p = clamp(vec2<i32>(position.xy), vec2<i32>(0), size - vec2<i32>(1));
  return textureLoad(layerTex, p, 0);
}

// Straight colour with the chain's output rule applied (alpha 0 below 1e-6, at most 1), so a chain ending here needs
// no sanitizing pass.
fn straight(p: vec4f) -> vec4f {
  return select(vec4f(0.0), vec4f(p.rgb / p.a, min(p.a, 1.0)), p.a > 1.0e-6);
}

// A straight colour under the same rule.
fn sanitized(c: vec4f) -> vec4f {
  return select(vec4f(0.0), vec4f(c.rgb, min(c.a, 1.0)), c.a > 1.0e-6);
}

// Composites another layer over this one with a blending mode (W3C separable blend modes on straight colour).
// mode: 0 normal, 1 add, 2 multiply, 3 screen, 4 overlay, 5 difference, 6 lighten, 7 darken, 8 subtract.
// preserveTransparency keeps this layer's alpha (source-atop).
struct CalculationsParams { mode: f32, opacity: f32, preserveTransparency: f32, _p0: f32 };
@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: CalculationsParams;
@group(0) @binding(3) var layerTex: texture_2d<f32>;

fn blend(cb: vec3f, cs: vec3f, mode: i32) -> vec3f {
  switch mode {
    case 1: { return cb + cs; }
    case 2: { return cb * cs; }
    case 3: { return cb + cs - cb * cs; }
    case 4: {
      return select(vec3f(1.0) - 2.0 * (vec3f(1.0) - cb) * (vec3f(1.0) - cs), 2.0 * cb * cs, cb <= vec3f(0.5));
    }
    case 5: { return abs(cb - cs); }
    case 6: { return max(cb, cs); }
    case 7: { return min(cb, cs); }
    case 8: { return max(cb - cs, vec3f(0.0)); }
    default: { return cs; }
  }
}

@fragment
fn calculationsFragment(input: VertexOutput) -> @location(0) vec4f {
  let b = textureSampleLevel(inputTex, texSampler, input.uv, 0.0);
  let s = layer_at(input.position);
  let ab = clamp(b.a, 0.0, 1.0);
  let as_ = clamp(s.a, 0.0, 1.0) * clamp(params.opacity, 0.0, 1.0);
  if (as_ <= 1.0e-6) {
    return sanitized(b);
  }
  let cb = b.rgb;
  let cs = s.rgb;
  let mixed = blend(cb, cs, i32(round(params.mode)));
  let atop = as_ * ab * mixed + (1.0 - as_) * ab * cb;
  if (params.preserveTransparency > 0.5) {
    return straight(vec4f(atop, ab));
  }
  return straight(vec4f(atop + as_ * (1.0 - ab) * cs, as_ + ab * (1.0 - as_)));
}
