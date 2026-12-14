import { GPU_EFFECT_REGISTRY, type GpuEffectDefinition } from '@/infrastructure/gpu-effects'
import { buildHueCurvesLutData, getHueCurvesLutKey } from './hue-curves'

export function readNumberParam(
  params: Record<string, number | boolean | string>,
  key: string,
  fallback: number,
): number {
  const value = params[key]
  return typeof value === 'number' && Number.isFinite(value) ? value : fallback
}

export const gpuHueCurvesDefinition: GpuEffectDefinition = {
  id: 'gpu-hue-curves',
  name: 'Hue Curves',
  category: 'color',
  entryPoint: 'hueCurvesFragment',
  uniformSize: 16,
  shader: `
struct HueCurvesParams { strength: f32, _pad1: f32, _pad2: f32, _pad3: f32 };
@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: HueCurvesParams;
@group(0) @binding(3) var hueCurvesLut: texture_2d<f32>;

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

@fragment
fn hueCurvesFragment(input: VertexOutput) -> @location(0) vec4f {
  let color = textureSample(inputTex, texSampler, input.uv);
  let orig = max(color.rgb, vec3f(0.0));
  let hsv = rgb2hsvHdr(orig);
  let luma = dot(orig, vec3f(0.2126, 0.7152, 0.0722));
  let posH = fract(hsv.x) * 256.0;
  let i0 = i32(floor(posH)) & 255;
  let i1 = (i0 + 1) & 255;
  let fH = posH - floor(posH);
  let hueSample = mix(
    textureLoad(hueCurvesLut, vec2i(i0, 0), 0).rgb,
    textureLoad(hueCurvesLut, vec2i(i1, 0), 0).rgb,
    fH
  );
  let posL = clamp(luma, 0.0, 1.0) * 255.0;
  let l0 = min(i32(floor(posL)), 255);
  let lumaVsSat = mix(
    textureLoad(hueCurvesLut, vec2i(l0, 1), 0).r,
    textureLoad(hueCurvesLut, vec2i(min(l0 + 1, 255), 1), 0).r,
    posL - floor(posL)
  );
  let posS = clamp(hsv.y, 0.0, 1.0) * 255.0;
  let s0 = min(i32(floor(posS)), 255);
  let satVsSat = mix(
    textureLoad(hueCurvesLut, vec2i(s0, 1), 0).g,
    textureLoad(hueCurvesLut, vec2i(min(s0 + 1, 255), 1), 0).g,
    posS - floor(posS)
  );
  let chromaMask = smoothstep(0.0, 0.05, hsv.y);
  let newH = fract(hsv.x + (hueSample.g - 0.5) * chromaMask);
  let newS = clamp(hsv.y * mix(1.0, hueSample.r * 2.0, chromaMask) * (lumaVsSat * 2.0) * (satVsSat * 2.0), 0.0, 1.0);
  var graded = hsv2rgbHdr(vec3f(newH, newS, hsv.z));
  graded *= pow(2.0, (hueSample.b - 0.5) * 2.0 * chromaMask);
  return vec4f(max(mix(orig, graded, clamp(params.strength, 0.0, 1.0)), vec3f(0.0)), color.a);
}`,
  params: {
    strength: {
      type: 'number',
      label: 'Strength',
      default: 1,
      min: 0,
      max: 1,
      step: 0.01,
      animatable: true,
    },
    hueVsSatPoints: {
      type: 'text',
      label: 'Hue vs Sat',
      default: '',
    },
    hueVsHuePoints: {
      type: 'text',
      label: 'Hue vs Hue',
      default: '',
    },
    hueVsLumaPoints: {
      type: 'text',
      label: 'Hue vs Luma',
      default: '',
    },
    lumaVsSatPoints: {
      type: 'text',
      label: 'Luma vs Sat',
      default: '',
    },
    satVsSatPoints: {
      type: 'text',
      label: 'Sat vs Sat',
      default: '',
    },
  },
  packUniforms: (p) => new Float32Array([readNumberParam(p, 'strength', 1), 0, 0, 0]),
  dataTexture: {
    dimension: '2d',
    key: (p) => getHueCurvesLutKey(p),
    build: (p) => buildHueCurvesLutData(p),
  },
}

export const gpuColorMatchDefinition: GpuEffectDefinition = {
  id: 'gpu-color-match',
  name: 'Shot Color Match',
  category: 'color',
  entryPoint: 'colorMatchFragment',
  uniformSize: 64,
  shader: `
struct ColorMatchParams {
  slopeR: f32, slopeG: f32, slopeB: f32, saturation: f32,
  offsetR: f32, offsetG: f32, offsetB: f32, lift: f32,
  powerR: f32, powerG: f32, powerB: f32, gamma: f32,
  gain: f32, strength: f32, _pad0: f32, _pad1: f32,
};
@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: ColorMatchParams;
@fragment
fn colorMatchFragment(input: VertexOutput) -> @location(0) vec4f {
  let color = textureSample(inputTex, texSampler, input.uv);
  let orig = max(color.rgb, vec3f(0.0));
  let slope = max(vec3f(params.slopeR, params.slopeG, params.slopeB), vec3f(0.0));
  let offset = vec3f(params.offsetR, params.offsetG, params.offsetB);
  let power = max(vec3f(params.powerR, params.powerG, params.powerB), vec3f(0.05));
  let sop = pow(max(orig * slope + offset, vec3f(0.0)), power);
  let luma = dot(sop, vec3f(0.2126, 0.7152, 0.0722));
  var graded = vec3f(luma) + (sop - vec3f(luma)) * max(params.saturation, 0.0);
  graded = (graded + vec3f(params.lift)) * max(params.gain, 0.0);
  graded = pow(max(graded, vec3f(0.0)), vec3f(1.0 / max(params.gamma, 0.05)));
  let outRgb = mix(orig, graded, clamp(params.strength, 0.0, 1.0));
  return vec4f(max(outRgb, vec3f(0.0)), color.a);
}`,
  params: {
    referenceClipId: {
      type: 'text',
      label: 'Reference Clip',
      default: '',
    },
    slopeR: {
      type: 'number',
      label: 'Slope R',
      default: 1,
      min: 0.05,
      max: 10,
      step: 0.01,
      animatable: true,
    },
    slopeG: {
      type: 'number',
      label: 'Slope G',
      default: 1,
      min: 0.05,
      max: 10,
      step: 0.01,
      animatable: true,
    },
    slopeB: {
      type: 'number',
      label: 'Slope B',
      default: 1,
      min: 0.05,
      max: 10,
      step: 0.01,
      animatable: true,
    },
    offsetR: {
      type: 'number',
      label: 'Offset R',
      default: 0,
      min: -1,
      max: 1,
      step: 0.005,
      animatable: true,
    },
    offsetG: {
      type: 'number',
      label: 'Offset G',
      default: 0,
      min: -1,
      max: 1,
      step: 0.005,
      animatable: true,
    },
    offsetB: {
      type: 'number',
      label: 'Offset B',
      default: 0,
      min: -1,
      max: 1,
      step: 0.005,
      animatable: true,
    },
    powerR: {
      type: 'number',
      label: 'Power R',
      default: 1,
      min: 0.25,
      max: 4,
      step: 0.01,
      animatable: true,
    },
    powerG: {
      type: 'number',
      label: 'Power G',
      default: 1,
      min: 0.25,
      max: 4,
      step: 0.01,
      animatable: true,
    },
    powerB: {
      type: 'number',
      label: 'Power B',
      default: 1,
      min: 0.25,
      max: 4,
      step: 0.01,
      animatable: true,
    },
    saturation: {
      type: 'number',
      label: 'Saturation',
      default: 1,
      min: 0,
      max: 2.5,
      step: 0.01,
      animatable: true,
    },
    lift: {
      type: 'number',
      label: 'Lift',
      default: 0,
      min: -0.5,
      max: 0.5,
      step: 0.005,
      animatable: true,
    },
    gamma: {
      type: 'number',
      label: 'Gamma',
      default: 1,
      min: 0.2,
      max: 3,
      step: 0.01,
      animatable: true,
    },
    gain: {
      type: 'number',
      label: 'Gain',
      default: 1,
      min: 0,
      max: 4,
      step: 0.01,
      animatable: true,
    },
    strength: {
      type: 'number',
      label: 'Strength',
      default: 1,
      min: 0,
      max: 1,
      step: 0.01,
      animatable: true,
    },
  },
  packUniforms: (p) =>
    new Float32Array([
      readNumberParam(p, 'slopeR', 1),
      readNumberParam(p, 'slopeG', 1),
      readNumberParam(p, 'slopeB', 1),
      readNumberParam(p, 'saturation', 1),
      readNumberParam(p, 'offsetR', 0),
      readNumberParam(p, 'offsetG', 0),
      readNumberParam(p, 'offsetB', 0),
      readNumberParam(p, 'lift', 0),
      readNumberParam(p, 'powerR', 1),
      readNumberParam(p, 'powerG', 1),
      readNumberParam(p, 'powerB', 1),
      readNumberParam(p, 'gamma', 1),
      readNumberParam(p, 'gain', 1),
      readNumberParam(p, 'strength', 1),
      0,
      0,
    ]),
}

export const SECONDARY_COLOR_EFFECT_DEFINITIONS: readonly GpuEffectDefinition[] = [
  gpuHueCurvesDefinition,
  gpuColorMatchDefinition,
]

export function ensureSecondaryColorEffectsRegistered(): void {
  for (const def of SECONDARY_COLOR_EFFECT_DEFINITIONS) {
    if (!GPU_EFFECT_REGISTRY.has(def.id)) {
      GPU_EFFECT_REGISTRY.set(def.id, def)
    }
  }
}

ensureSecondaryColorEffectsRegistered()
