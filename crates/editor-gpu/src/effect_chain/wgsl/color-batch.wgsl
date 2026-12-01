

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


fn rgb2hsv(c: vec3f) -> vec3f {
  let K = vec4f(0.0, -1.0/3.0, 2.0/3.0, -1.0);
  let p = mix(vec4f(c.bg, K.wz), vec4f(c.gb, K.xy), step(c.b, c.g));
  let q = mix(vec4f(p.xyw, c.r), vec4f(c.r, p.yzx), step(p.x, c.r));
  let d = q.x - min(q.w, q.y);
  let e = 1.0e-10;
  return vec3f(abs(q.z + (q.w - q.y) / (6.0 * d + e)), d / (q.x + e), q.x);
}

fn hsv2rgb(c: vec3f) -> vec3f {
  let K = vec4f(1.0, 2.0/3.0, 1.0/3.0, 3.0);
  let p = abs(fract(c.xxx + K.xyz) * 6.0 - K.www);
  return c.z * mix(K.xxx, clamp(p - K.xxx, vec3f(0.0), vec3f(1.0)), c.y);
}

fn rgb2hsl(c: vec3f) -> vec3f {
  let maxC = max(max(c.r, c.g), c.b);
  let minC = min(min(c.r, c.g), c.b);
  let l = (maxC + minC) * 0.5;
  if (maxC == minC) { return vec3f(0.0, 0.0, l); }
  let d = maxC - minC;
  let s = select(d / (2.0 - maxC - minC), d / (maxC + minC), l > 0.5);
  var h: f32;
  if (maxC == c.r) {
    h = (c.g - c.b) / d + select(0.0, 6.0, c.g < c.b);
  } else if (maxC == c.g) {
    h = (c.b - c.r) / d + 2.0;
  } else {
    h = (c.r - c.g) / d + 4.0;
  }
  h /= 6.0;
  return vec3f(h, s, l);
}

fn hue2rgb(p: f32, q: f32, t: f32) -> f32 {
  var tt = t;
  if (tt < 0.0) { tt += 1.0; }
  if (tt > 1.0) { tt -= 1.0; }
  if (tt < 1.0/6.0) { return p + (q - p) * 6.0 * tt; }
  if (tt < 1.0/2.0) { return q; }
  if (tt < 2.0/3.0) { return p + (q - p) * (2.0/3.0 - tt) * 6.0; }
  return p;
}

fn hsl2rgb(c: vec3f) -> vec3f {
  if (c.y == 0.0) { return vec3f(c.z); }
  let q = select(c.z + c.y - c.z * c.y, c.z * (1.0 + c.y), c.z < 0.5);
  let p = 2.0 * c.z - q;
  return vec3f(
    hue2rgb(p, q, c.x + 1.0/3.0),
    hue2rgb(p, q, c.x),
    hue2rgb(p, q, c.x - 1.0/3.0)
  );
}

fn luminance(c: vec3f) -> f32 {
  return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

fn luminance601(c: vec3f) -> f32 {
  return dot(c, vec3f(0.299, 0.587, 0.114));
}

const PI: f32 = 3.14159265359;
const TAU: f32 = 6.28318530718;
const E: f32 = 2.71828182846;

fn gaussian(x: f32, sigma: f32) -> f32 {
  return exp(-(x * x) / (2.0 * sigma * sigma));
}

fn smootherstep(edge0: f32, edge1: f32, x: f32) -> f32 {
  let t = clamp((x - edge0) / (edge1 - edge0), 0.0, 1.0);
  return t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
}

fn hash(p: vec2f) -> f32 {
  let p2 = vec2f(dot(p, vec2f(127.1, 311.7)), dot(p, vec2f(269.5, 183.3)));
  return fract(sin(dot(p2, vec2f(12.9898, 78.233))) * 43758.5453);
}

fn noise2d(p: vec2f) -> f32 {
  let i = floor(p);
  let f = fract(p);
  let u = f * f * (3.0 - 2.0 * f);
  return mix(
    mix(hash(i + vec2f(0.0, 0.0)), hash(i + vec2f(1.0, 0.0)), u.x),
    mix(hash(i + vec2f(0.0, 1.0)), hash(i + vec2f(1.0, 1.0)), u.x),
    u.y
  );
}


struct ColorOp {
  header: vec4u,
  values0: vec4f,
  values1: vec4f,
};
struct ColorBatchParams {
  header: vec4u,
  ops: array<ColorOp, 12>,
};
@group(0) @binding(0) var colorBatchSampler: sampler;
@group(0) @binding(1) var colorBatchInput: texture_2d<f32>;
@group(0) @binding(2) var<uniform> colorBatch: ColorBatchParams;

@fragment
fn colorBatchFragment(input: VertexOutput) -> @location(0) vec4f {
  let sampled = textureSample(colorBatchInput, colorBatchSampler, input.uv);
  var color = sampled.rgb;
  for (var index = 0u; index < 12u; index += 1u) {
    if (index < colorBatch.header.x) {
      let op = colorBatch.ops[index];
      if (op.header.x == 1u) {
        color = color + vec3f(op.values0.x);
      } else if (op.header.x == 2u) {
        color = (color - vec3f(0.5)) * op.values0.x + vec3f(0.5);
      } else if (op.header.x == 3u) {
        color = color * pow(2.0, op.values0.x) + vec3f(op.values0.y);
        color = pow(max(color, vec3f(0.0)), vec3f(1.0 / op.values0.z));
      } else if (op.header.x == 4u) {
        var hsv = rgb2hsv(color);
        hsv.x = fract(op.values0.x + op.values0.z * op.values0.w + hsv.x * op.values0.y);
        color = hsv2rgb(hsv);
      } else if (op.header.x == 5u) {
        color = vec3f(1.0) - color;
      } else if (op.header.x == 6u) {
        color = (color - vec3f(op.values0.x)) / (op.values0.y - op.values0.x);
        color = clamp(color, vec3f(0.0), vec3f(1.0));
        color = pow(color, vec3f(1.0 / op.values0.z));
        color = mix(vec3f(op.values0.w), vec3f(op.values1.x), color);
      } else if (op.header.x == 7u) {
        let gray = luminance601(color);
        color = mix(vec3f(gray), color, op.values0.x);
      } else if (op.header.x == 8u) {
        color.r += op.values0.x * 0.1;
        color.b -= op.values0.x * 0.1;
        color.g -= op.values0.y * 0.1;
        color.r += op.values0.y * 0.05;
        color.b += op.values0.y * 0.05;
      } else if (op.header.x == 9u) {
        color = mix(color, vec3f(luminance601(color)), op.values0.x);
      } else if (op.header.x == 10u) {
        let sepia = vec3f(
          dot(color, vec3f(0.393, 0.769, 0.189)),
          dot(color, vec3f(0.349, 0.686, 0.168)),
          dot(color, vec3f(0.272, 0.534, 0.131))
        );
        color = mix(color, sepia, op.values0.x);
      } else if (op.header.x == 11u) {
        let maxChannel = max(max(color.r, color.g), color.b);
        let minChannel = min(min(color.r, color.g), color.b);
        let saturation = (maxChannel - minChannel) / (maxChannel + 0.001);
        let amount = op.values0.x * (1.0 - saturation);
        color = mix(vec3f(luminance601(color)), color, 1.0 + amount);
      } else if (op.header.x == 12u) {
        let levels = max(op.values0.x, 2.0);
        color = floor(color * levels) / (levels - 1.0);
      } else if (op.header.x == 13u) {
        let value = select(0.0, 1.0, luminance(color) > op.values0.x);
        color = vec3f(value);
      }
      // Separate 8-bit passes clamp at their store target after every
      // operation. Keep the clamp so each effect keeps its behaviour, and drop
      // only the quantisation: the chain runs in float and rounds once, when it
      // reaches the 8-bit surface.
      color = clamp(color, vec3f(0.0), vec3f(1.0));
    }
  }
  return vec4f(color, sampled.a);
}