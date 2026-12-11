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

struct HueCurvesParams {
  strength: f32,
  _pad1: f32,
  _pad2: f32,
  _pad3: f32,
};

@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: HueCurvesParams;
@group(0) @binding(3) var hueCurvesLut: texture_2d<f32>;

const LUT_WIDTH: f32 = 257.0;
const LUT_MAX_IDX: f32 = 256.0;

fn luminance709(c: vec3f) -> f32 {
  return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

fn rgb2hsvHdr(c: vec3f) -> vec3f {
  let maxC = max(max(c.r, c.g), c.b);
  let minC = min(min(c.r, c.g), c.b);
  let d = maxC - minC;
  var h: f32 = 0.0;
  if (d > 1.0e-6) {
    if (maxC == c.r) {
      h = (c.g - c.b) / d + select(0.0, 6.0, c.g < c.b);
    } else if (maxC == c.g) {
      h = (c.b - c.r) / d + 2.0;
    } else {
      h = (c.r - c.g) / d + 4.0;
    }
    h = fract(h / 6.0);
  }
  let s = select(0.0, d / maxC, maxC > 1.0e-6);
  return vec3f(h, s, maxC);
}

fn hsv2rgbHdr(c: vec3f) -> vec3f {
  let K = vec4f(1.0, 2.0 / 3.0, 1.0 / 3.0, 3.0);
  let p = abs(fract(c.xxx + K.xyz) * 6.0 - K.www);
  return c.z * mix(K.xxx, clamp(p - K.xxx, vec3f(0.0), vec3f(1.0)), c.y);
}

fn lutU(t: f32) -> f32 {
  return (t * LUT_MAX_IDX + 0.5) / LUT_WIDTH;
}

@fragment
fn hueCurvesFragment(input: VertexOutput) -> @location(0) vec4f {
  let color = textureSample(inputTex, texSampler, input.uv);
  let orig = max(color.rgb, vec3f(0.0));
  let hsv = rgb2hsvHdr(orig);
  let luma = luminance709(orig);

  // Row 0 (v = 0.25): periodic hue deltas (texel 256 duplicates texel 0 for seamless red wrap)
  let hueDelta = textureSampleLevel(hueCurvesLut, texSampler, vec2f(lutU(fract(hsv.x)), 0.25), 0.0).rgb;
  // Row 1 (v = 0.75): clamped luma-vs-sat (r) and sat-vs-sat (g) deltas
  let lumaDelta = textureSampleLevel(hueCurvesLut, texSampler, vec2f(lutU(clamp(luma, 0.0, 1.0)), 0.75), 0.0).r;
  let satDelta = textureSampleLevel(hueCurvesLut, texSampler, vec2f(lutU(clamp(hsv.y, 0.0, 1.0)), 0.75), 0.0).g;

  // Fade hue-indexed adjustments smoothly to identity for near-achromatic pixels.
  let chromaMask = smoothstep(0.0, 0.05, hsv.y);

  let hueShift = hueDelta.g * chromaMask;
  let newH = fract(hsv.x + hueShift);

  let hueSatMult = 1.0 + hueDelta.r * 2.0 * chromaMask;
  let lumaSatMult = 1.0 + lumaDelta * 2.0;
  let satSatMult = 1.0 + satDelta * 2.0;
  let newS = clamp(hsv.y * hueSatMult * lumaSatMult * satSatMult, 0.0, 1.0);

  var graded = hsv2rgbHdr(vec3f(newH, newS, hsv.z));
  let lumaGain = pow(2.0, hueDelta.b * 2.0 * chromaMask);
  graded *= lumaGain;

  let strength = clamp(params.strength, 0.0, 1.0);
  let outRgb = mix(orig, graded, strength);
  return vec4f(max(outRgb, vec3f(0.0)), color.a);
}
