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

struct LumaKeyParams {
  thresholdLow: f32,
  thresholdHigh: f32,
  softness: f32,
  invert: f32,
  clipBlack: f32,
  clipWhite: f32,
  edgeChoke: f32,
  viewMode: f32,
};

@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: LumaKeyParams;

fn luminance709(c: vec3f) -> f32 {
  return dot(max(c, vec3f(0.0)), vec3f(0.2126, 0.7152, 0.0722));
}

fn applyMatteClip(alpha: f32, clipBlack: f32, clipWhite: f32) -> f32 {
  let lo = clamp(clipBlack, 0.0, 0.999);
  let hi = max(clamp(clipWhite, 0.001, 1.0), lo + 1.0e-4);
  return clamp((alpha - lo) / (hi - lo), 0.0, 1.0);
}

fn rawLumaAlpha(rgb: vec3f) -> f32 {
  let luma = luminance709(rgb);
  let low = min(params.thresholdLow, params.thresholdHigh);
  let high = max(params.thresholdLow, params.thresholdHigh);
  let soft = max(params.softness, 0.0);
  let span = (high - low) + soft;
  var raw: f32;
  if (span <= 1.0e-5) {
    raw = step(low, luma);
  } else {
    let halfSoft = soft * 0.5;
    let edge0 = select(max(low - halfSoft, 0.0), low - halfSoft, low < 0.0);
    let edge1 = max(high + halfSoft, edge0 + 1.0e-5);
    raw = smoothstep(edge0, edge1, luma);
  }
  if (params.invert > 0.5) {
    raw = 1.0 - raw;
  }
  return applyMatteClip(raw, params.clipBlack, params.clipWhite);
}

@fragment
fn lumaKeyFragment(input: VertexOutput) -> @location(0) vec4f {
  let color = textureSample(inputTex, texSampler, input.uv);
  var alpha = rawLumaAlpha(color.rgb);

  let edgeChoke = clamp(params.edgeChoke, -1.0, 1.0);
  if (abs(edgeChoke) > 1.0e-4) {
    let dims = vec2f(textureDimensions(inputTex));
    let texel = 1.0 / max(dims, vec2f(1.0));
    let radius = max(1.0, abs(edgeChoke) * 3.0);
    let stepUv = texel * radius;
    let diagUv = stepUv * 0.70710678;

    let aL = rawLumaAlpha(textureSampleLevel(inputTex, texSampler, clamp(input.uv + vec2f(-stepUv.x, 0.0), vec2f(0.0), vec2f(1.0)), 0.0).rgb);
    let aR = rawLumaAlpha(textureSampleLevel(inputTex, texSampler, clamp(input.uv + vec2f(stepUv.x, 0.0), vec2f(0.0), vec2f(1.0)), 0.0).rgb);
    let aU = rawLumaAlpha(textureSampleLevel(inputTex, texSampler, clamp(input.uv + vec2f(0.0, -stepUv.y), vec2f(0.0), vec2f(1.0)), 0.0).rgb);
    let aD = rawLumaAlpha(textureSampleLevel(inputTex, texSampler, clamp(input.uv + vec2f(0.0, stepUv.y), vec2f(0.0), vec2f(1.0)), 0.0).rgb);
    let aUL = rawLumaAlpha(textureSampleLevel(inputTex, texSampler, clamp(input.uv + vec2f(-diagUv.x, -diagUv.y), vec2f(0.0), vec2f(1.0)), 0.0).rgb);
    let aUR = rawLumaAlpha(textureSampleLevel(inputTex, texSampler, clamp(input.uv + vec2f(diagUv.x, -diagUv.y), vec2f(0.0), vec2f(1.0)), 0.0).rgb);
    let aDL = rawLumaAlpha(textureSampleLevel(inputTex, texSampler, clamp(input.uv + vec2f(-diagUv.x, diagUv.y), vec2f(0.0), vec2f(1.0)), 0.0).rgb);
    let aDR = rawLumaAlpha(textureSampleLevel(inputTex, texSampler, clamp(input.uv + vec2f(diagUv.x, diagUv.y), vec2f(0.0), vec2f(1.0)), 0.0).rgb);

    let blend = smoothstep(0.0, 0.25, abs(edgeChoke));
    if (edgeChoke > 0.0) {
      let eroded = min(alpha, min(min(min(aL, aR), min(aU, aD)), min(min(aUL, aUR), min(aDL, aDR))));
      alpha = mix(alpha, eroded, blend);
    } else {
      let dilated = max(alpha, max(max(max(aL, aR), max(aU, aD)), max(max(aUL, aUR), max(aDL, aDR))));
      alpha = mix(alpha, dilated, blend);
    }
  }

  let viewMode = u32(round(clamp(params.viewMode, 0.0, 2.0)));
  if (viewMode == 1u) {
    return vec4f(vec3f(alpha), 1.0);
  }
  if (viewMode == 2u) {
    var statusVal = 0.5;
    if (alpha <= 0.01) {
      statusVal = 0.0;
    } else if (alpha >= 0.99) {
      statusVal = 1.0;
    }
    return vec4f(vec3f(statusVal), 1.0);
  }

  // Unclamped HDR-safe output: preserves scene-linear / float32 super-white RGB values above 1.0.
  return vec4f(color.rgb, color.a * alpha);
}
