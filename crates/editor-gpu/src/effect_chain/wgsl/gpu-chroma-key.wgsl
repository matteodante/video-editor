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

struct ChromaKeyParams {
  keyR: f32,
  keyG: f32,
  keyB: f32,
  tolerance: f32,
  softness: f32,
  spillSuppression: f32,
  matteClip: f32,
  chokeAndView: f32,
};

@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: ChromaKeyParams;

fn rgb2ycbcr(rgb: vec3f) -> vec3f {
  let y = 0.299 * rgb.r + 0.587 * rgb.g + 0.114 * rgb.b;
  let cb = 0.564 * (rgb.b - y);
  let cr = 0.713 * (rgb.r - y);
  return vec3f(y, cb, cr);
}

fn applyMatteClip(alpha: f32, clipBlack: f32, clipWhite: f32) -> f32 {
  let lo = clamp(clipBlack, 0.0, 0.999);
  let hi = max(clamp(clipWhite, 0.001, 1.0), lo + 1.0e-4);
  return clamp((alpha - lo) / (hi - lo), 0.0, 1.0);
}

fn rawChromaAlpha(rgb: vec3f, keyYCbCr: vec3f, clipBlack: f32, clipWhite: f32) -> f32 {
  let colorYCbCr = rgb2ycbcr(rgb);
  let cbcrDist = length(colorYCbCr.yz - keyYCbCr.yz);
  let innerTolerance = max(params.tolerance, 0.0);
  let soft = max(params.softness, 0.0);
  let outerTolerance = innerTolerance + max(soft, 1.0e-5);
  let raw = select(
    smoothstep(innerTolerance, outerTolerance, cbcrDist),
    step(innerTolerance, cbcrDist),
    soft <= 1.0e-5
  );
  return applyMatteClip(raw, clipBlack, clipWhite);
}

@fragment
fn chromaKeyFragment(input: VertexOutput) -> @location(0) vec4f {
  let color = textureSample(inputTex, texSampler, input.uv);
  let keyColor = vec3f(params.keyR, params.keyG, params.keyB);
  let keyYCbCr = rgb2ycbcr(keyColor);

  let packedClip = u32(round(max(params.matteClip, 0.0)));
  let clipBlack = f32(packedClip & 4095u) / 4095.0;
  let clipWhite = 1.0 - f32((packedClip >> 12u) & 4095u) / 4095.0;

  let packedEdge = u32(round(max(params.chokeAndView, 0.0)));
  let viewMode = packedEdge & 3u;
  let chokeNeg = (packedEdge >> 2u) & 1u;
  let chokeMag = f32((packedEdge >> 3u) & 4095u) / 4095.0;
  let edgeChoke = select(chokeMag, -chokeMag, chokeNeg != 0u);

  var alpha = rawChromaAlpha(color.rgb, keyYCbCr, clipBlack, clipWhite);

  if (abs(edgeChoke) > 1.0e-4) {
    let dims = vec2f(textureDimensions(inputTex));
    let texel = 1.0 / max(dims, vec2f(1.0));
    let radius = max(1.0, abs(edgeChoke) * 3.0);
    let stepUv = texel * radius;
    let diagUv = stepUv * 0.70710678;

    let aL = rawChromaAlpha(textureSampleLevel(inputTex, texSampler, clamp(input.uv + vec2f(-stepUv.x, 0.0), vec2f(0.0), vec2f(1.0)), 0.0).rgb, keyYCbCr, clipBlack, clipWhite);
    let aR = rawChromaAlpha(textureSampleLevel(inputTex, texSampler, clamp(input.uv + vec2f(stepUv.x, 0.0), vec2f(0.0), vec2f(1.0)), 0.0).rgb, keyYCbCr, clipBlack, clipWhite);
    let aU = rawChromaAlpha(textureSampleLevel(inputTex, texSampler, clamp(input.uv + vec2f(0.0, -stepUv.y), vec2f(0.0), vec2f(1.0)), 0.0).rgb, keyYCbCr, clipBlack, clipWhite);
    let aD = rawChromaAlpha(textureSampleLevel(inputTex, texSampler, clamp(input.uv + vec2f(0.0, stepUv.y), vec2f(0.0), vec2f(1.0)), 0.0).rgb, keyYCbCr, clipBlack, clipWhite);
    let aUL = rawChromaAlpha(textureSampleLevel(inputTex, texSampler, clamp(input.uv + vec2f(-diagUv.x, -diagUv.y), vec2f(0.0), vec2f(1.0)), 0.0).rgb, keyYCbCr, clipBlack, clipWhite);
    let aUR = rawChromaAlpha(textureSampleLevel(inputTex, texSampler, clamp(input.uv + vec2f(diagUv.x, -diagUv.y), vec2f(0.0), vec2f(1.0)), 0.0).rgb, keyYCbCr, clipBlack, clipWhite);
    let aDL = rawChromaAlpha(textureSampleLevel(inputTex, texSampler, clamp(input.uv + vec2f(-diagUv.x, diagUv.y), vec2f(0.0), vec2f(1.0)), 0.0).rgb, keyYCbCr, clipBlack, clipWhite);
    let aDR = rawChromaAlpha(textureSampleLevel(inputTex, texSampler, clamp(input.uv + vec2f(diagUv.x, diagUv.y), vec2f(0.0), vec2f(1.0)), 0.0).rgb, keyYCbCr, clipBlack, clipWhite);

    let blend = smoothstep(0.0, 0.25, abs(edgeChoke));
    if (edgeChoke > 0.0) {
      let eroded = min(alpha, min(min(min(aL, aR), min(aU, aD)), min(min(aUL, aUR), min(aDL, aDR))));
      alpha = mix(alpha, eroded, blend);
    } else {
      let dilated = max(alpha, max(max(max(aL, aR), max(aU, aD)), max(max(aUL, aUR), max(aDL, aDR))));
      alpha = mix(alpha, dilated, blend);
    }
  }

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

  var finalColor = color.rgb;
  if (params.spillSuppression > 0.0) {
    if (params.keyG > params.keyR && params.keyG > params.keyB) {
      let spillAmount = max(0.0, finalColor.g - max(finalColor.r, finalColor.b)) * params.spillSuppression;
      finalColor.g -= spillAmount;
      finalColor.r += spillAmount * 0.5;
      finalColor.b += spillAmount * 0.5;
    } else if (params.keyB > params.keyR && params.keyB > params.keyG) {
      let spillAmount = max(0.0, finalColor.b - max(finalColor.r, finalColor.g)) * params.spillSuppression;
      finalColor.b -= spillAmount;
      finalColor.r += spillAmount * 0.5;
      finalColor.g += spillAmount * 0.5;
    }
  }

  return vec4f(finalColor, color.a * alpha);
}
