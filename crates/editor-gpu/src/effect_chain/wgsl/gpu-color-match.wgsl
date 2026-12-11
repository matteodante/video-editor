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

struct ColorMatchParams {
  slopeR: f32,
  slopeG: f32,
  slopeB: f32,
  saturation: f32,
  offsetR: f32,
  offsetG: f32,
  offsetB: f32,
  lift: f32,
  powerR: f32,
  powerG: f32,
  powerB: f32,
  gamma: f32,
  gain: f32,
  strength: f32,
  _pad0: f32,
  _pad1: f32,
};

@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: ColorMatchParams;

fn luminance709(c: vec3f) -> f32 {
  return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

@fragment
fn colorMatchFragment(input: VertexOutput) -> @location(0) vec4f {
  let color = textureSample(inputTex, texSampler, input.uv);
  let orig = max(color.rgb, vec3f(0.0));

  let slope = max(vec3f(params.slopeR, params.slopeG, params.slopeB), vec3f(0.0));
  let offset = vec3f(params.offsetR, params.offsetG, params.offsetB);
  let power = max(vec3f(params.powerR, params.powerG, params.powerB), vec3f(0.05));

  // ASC CDL SOP (unclamped above 1.0 to preserve scene-linear / HDR headroom)
  let sop = pow(max(orig * slope + offset, vec3f(0.0)), power);

  // ASC CDL saturation (Rec.709 luminance preserving)
  let luma = luminance709(sop);
  var graded = vec3f(luma) + (sop - vec3f(luma)) * max(params.saturation, 0.0);

  // Manual Lift / Gamma / Gain fine-tune (exact identity at 0 / 1 / 1)
  graded = (graded + vec3f(params.lift)) * max(params.gain, 0.0);
  graded = pow(max(graded, vec3f(0.0)), vec3f(1.0 / max(params.gamma, 0.05)));

  let strength = clamp(params.strength, 0.0, 1.0);
  let outRgb = mix(orig, graded, strength);
  return vec4f(max(outRgb, vec3f(0.0)), color.a);
}
