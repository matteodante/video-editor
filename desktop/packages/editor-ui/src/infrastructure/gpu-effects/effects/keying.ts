import type { GpuEffectDefinition } from '../types'

export const chromaKey: GpuEffectDefinition = {
  id: 'gpu-chroma-key',
  name: 'Chroma Key',
  category: 'keying',
  entryPoint: 'chromaKeyFragment',
  uniformSize: 32,
  shader: `
struct ChromaKeyParams {
  keyR: f32, keyG: f32, keyB: f32, tolerance: f32,
  softness: f32, spillSuppression: f32, _p1: f32, _p2: f32,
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

@fragment
fn chromaKeyFragment(input: VertexOutput) -> @location(0) vec4f {
  let color = textureSample(inputTex, texSampler, input.uv);
  let keyColor = vec3f(params.keyR, params.keyG, params.keyB);
  let colorYCbCr = rgb2ycbcr(color.rgb);
  let keyYCbCr = rgb2ycbcr(keyColor);
  let cbcrDist = length(colorYCbCr.yz - keyYCbCr.yz);
  let innerTolerance = params.tolerance;
  let outerTolerance = params.tolerance + params.softness;
  var alpha = smoothstep(innerTolerance, outerTolerance, cbcrDist);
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
}`,
  params: {
    keyColor: {
      type: 'select',
      label: 'Key Color',
      default: 'green',
      options: [
        { value: 'green', label: 'Green Screen' },
        { value: 'blue', label: 'Blue Screen' },
      ],
    },
    tolerance: {
      type: 'number',
      label: 'Tolerance',
      default: 0.2,
      min: 0,
      max: 1,
      step: 0.01,
      animatable: true,
    },
    softness: {
      type: 'number',
      label: 'Edge Softness',
      default: 0.1,
      min: 0,
      max: 0.5,
      step: 0.01,
      animatable: true,
    },
    spillSuppression: {
      type: 'number',
      label: 'Spill Suppression',
      default: 0.5,
      min: 0,
      max: 1,
      step: 0.01,
      animatable: true,
    },
  },
  packUniforms: (p) => {
    let keyR = 0,
      keyG = 1,
      keyB = 0
    if ((p.keyColor as string) === 'blue') {
      keyR = 0
      keyG = 0
      keyB = 1
    }
    return new Float32Array([
      keyR,
      keyG,
      keyB,
      (p.tolerance as number) ?? 0.2,
      (p.softness as number) ?? 0.1,
      (p.spillSuppression as number) ?? 0.5,
      0,
      0,
    ])
  },
}

export const lumaKey: GpuEffectDefinition = {
  id: 'gpu-luma-key',
  name: 'Luma Key',
  category: 'keying',
  entryPoint: 'lumaKeyFragment',
  uniformSize: 32,
  shader: `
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

  return vec4f(color.rgb, color.a * alpha);
}`,
  params: {
    thresholdLow: {
      type: 'number',
      label: 'Low threshold',
      default: 0.1,
      min: 0,
      max: 1,
      step: 0.01,
      animatable: true,
    },
    thresholdHigh: {
      type: 'number',
      label: 'High threshold',
      default: 0.4,
      min: 0,
      max: 1,
      step: 0.01,
      animatable: true,
    },
    softness: {
      type: 'number',
      label: 'Softness',
      default: 0.1,
      min: 0,
      max: 1,
      step: 0.01,
      animatable: true,
    },
    invert: {
      type: 'boolean',
      label: 'Invert matte',
      default: false,
    },
    clipBlack: {
      type: 'number',
      label: 'Clip black',
      default: 0,
      min: 0,
      max: 0.99,
      step: 0.01,
      animatable: true,
    },
    clipWhite: {
      type: 'number',
      label: 'Clip white',
      default: 1,
      min: 0.01,
      max: 1,
      step: 0.01,
      animatable: true,
    },
    edgeChoke: {
      type: 'number',
      label: 'Edge choke',
      default: 0,
      min: -1,
      max: 1,
      step: 0.01,
      animatable: true,
    },
    viewMode: {
      type: 'select',
      label: 'Matte view',
      default: 'final',
      options: [
        { value: 'final', label: 'Final' },
        { value: 'screenMatte', label: 'Screen Matte' },
        { value: 'status', label: 'Status' },
      ],
    },
  },
  packUniforms: (p) => {
    const viewMode =
      p.viewMode === 'screenMatte' ? 1 : p.viewMode === 'status' ? 2 : 0
    return new Float32Array([
      (p.thresholdLow as number) ?? 0.1,
      (p.thresholdHigh as number) ?? 0.4,
      (p.softness as number) ?? 0.1,
      p.invert ? 1 : 0,
      (p.clipBlack as number) ?? 0,
      (p.clipWhite as number) ?? 1,
      (p.edgeChoke as number) ?? 0,
      viewMode,
    ])
  },
}
