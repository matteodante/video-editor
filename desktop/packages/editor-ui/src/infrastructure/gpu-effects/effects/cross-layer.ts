import type { EffectParam, GpuEffectDefinition } from '../types'

/**
 * Effects that read another layer of the same composition, named by the `layer` param (an item
 * id, `''` for none). The engine binds that layer; this pipeline only renders catalog tiles,
 * where no layer exists, so each shader stands a procedural map in for it (`mapLayer`) to show
 * what the effect does.
 */

const MAP_LAYER_WGSL = `
fn mapLayer(uv: vec2f) -> vec4f {
  let d = distance(uv, vec2f(0.5));
  let waves = 0.5 + 0.5 * sin((uv.x * 0.8 + uv.y) * 18.0);
  let lum = clamp(1.0 - d * 1.6, 0.0, 1.0) * 0.6 + waves * 0.4;
  return vec4f(lum, waves, 1.0 - lum, smoothstep(0.55, 0.3, d));
}

fn channelOf(c: vec4f, channel: f32) -> f32 {
  let index = u32(round(channel));
  switch index {
    case 0u: { return luminance(c.rgb); }
    case 1u: { return c.r; }
    case 2u: { return c.g; }
    case 3u: { return c.b; }
    default: { return c.a; }
  }
}`

const layerParam = (label: string): EffectParam => ({ type: 'layer', label, default: '' })

/** Channel order shared by `channelOf`; `off` (displacement only) sits past `alpha`. */
const CHANNEL_INDEX: Record<string, number> = {
  luminance: 0,
  red: 1,
  green: 2,
  blue: 3,
  alpha: 4,
  off: 5,
}

function channelIndex(value: unknown, fallback: string): number {
  return CHANNEL_INDEX[typeof value === 'string' ? value : fallback] ?? CHANNEL_INDEX[fallback]!
}

const flag = (value: unknown) => (value === true ? 1 : 0)
const num = (value: unknown, fallback: number) =>
  typeof value === 'number' && Number.isFinite(value) ? value : fallback

const DISPLACEMENT_SOURCES = [
  { value: 'luminance', label: 'Luminance' },
  { value: 'red', label: 'Red' },
  { value: 'green', label: 'Green' },
  { value: 'blue', label: 'Blue' },
  { value: 'alpha', label: 'Alpha' },
  { value: 'off', label: 'Off' },
]

export const displacementMap: GpuEffectDefinition = {
  id: 'gpu-displacement-map',
  name: 'Displacement Map',
  category: 'distort',
  entryPoint: 'displacementMapFragment',
  uniformSize: 32,
  shader: `
struct DisplacementMapParams {
  horizontalSource: f32, verticalSource: f32, maxHorizontal: f32, maxVertical: f32,
  wrap: f32, width: f32, height: f32, _p: f32,
};
@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: DisplacementMapParams;
${MAP_LAYER_WGSL}
@fragment
fn displacementMapFragment(input: VertexOutput) -> @location(0) vec4f {
  let m = mapLayer(input.uv);
  let dx = select((channelOf(m, params.horizontalSource) - 0.5) * 2.0 * params.maxHorizontal / params.width, 0.0, params.horizontalSource > 4.5);
  let dy = select((channelOf(m, params.verticalSource) - 0.5) * 2.0 * params.maxVertical / params.height, 0.0, params.verticalSource > 4.5);
  let shifted = input.uv + vec2f(dx, dy);
  let uv = select(clamp(shifted, vec2f(0.0), vec2f(1.0)), fract(shifted), params.wrap > 0.5);
  return textureSampleLevel(inputTex, texSampler, uv, 0.0);
}`,
  params: {
    layer: layerParam('Displacement Map Layer'),
    horizontalSource: {
      type: 'select',
      label: 'Use For Horizontal',
      default: 'luminance',
      options: DISPLACEMENT_SOURCES,
    },
    verticalSource: {
      type: 'select',
      label: 'Use For Vertical',
      default: 'luminance',
      options: DISPLACEMENT_SOURCES,
    },
    maxHorizontal: {
      type: 'number',
      label: 'Max Horizontal Displacement',
      default: 20,
      min: -500,
      max: 500,
      step: 1,
      animatable: true,
    },
    maxVertical: {
      type: 'number',
      label: 'Max Vertical Displacement',
      default: 20,
      min: -500,
      max: 500,
      step: 1,
      animatable: true,
    },
    wrap: { type: 'boolean', label: 'Wrap Pixels Around', default: false },
  },
  packUniforms: (p, w, h) =>
    new Float32Array([
      channelIndex(p.horizontalSource, 'luminance'),
      channelIndex(p.verticalSource, 'luminance'),
      num(p.maxHorizontal, 20),
      num(p.maxVertical, 20),
      flag(p.wrap),
      w,
      h,
      0,
    ]),
}

export const setMatte: GpuEffectDefinition = {
  id: 'gpu-set-matte',
  name: 'Set Matte',
  category: 'keying',
  entryPoint: 'setMatteFragment',
  uniformSize: 16,
  shader: `
struct SetMatteParams { channel: f32, invert: f32, _p1: f32, _p2: f32 };
@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: SetMatteParams;
${MAP_LAYER_WGSL}
@fragment
fn setMatteFragment(input: VertexOutput) -> @location(0) vec4f {
  let color = textureSample(inputTex, texSampler, input.uv);
  let matte = channelOf(mapLayer(input.uv), params.channel);
  let coverage = select(matte, 1.0 - matte, params.invert > 0.5);
  return vec4f(color.rgb, color.a * coverage);
}`,
  params: {
    layer: layerParam('Take Matte From Layer'),
    channel: {
      type: 'select',
      label: 'Use For Matte',
      default: 'alpha',
      options: [
        { value: 'alpha', label: 'Alpha' },
        { value: 'luminance', label: 'Luminance' },
        { value: 'red', label: 'Red' },
        { value: 'green', label: 'Green' },
        { value: 'blue', label: 'Blue' },
      ],
    },
    invert: { type: 'boolean', label: 'Invert Matte', default: false },
  },
  packUniforms: (p) => new Float32Array([channelIndex(p.channel, 'alpha'), flag(p.invert), 0, 0]),
}

export const compoundBlur: GpuEffectDefinition = {
  id: 'gpu-compound-blur',
  name: 'Compound Blur',
  category: 'blur',
  entryPoint: 'compoundBlurFragment',
  uniformSize: 16,
  shader: `
struct CompoundBlurParams { maxBlur: f32, invert: f32, width: f32, height: f32 };
@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: CompoundBlurParams;
${MAP_LAYER_WGSL}
@fragment
fn compoundBlurFragment(input: VertexOutput) -> @location(0) vec4f {
  let amount = luminance(mapLayer(input.uv).rgb);
  let weight = select(amount, 1.0 - amount, params.invert > 0.5);
  let radius = vec2f(weight * params.maxBlur) / vec2f(params.width, params.height);
  var sum = textureSampleLevel(inputTex, texSampler, input.uv, 0.0);
  var count = 1.0;
  for (var ring = 1; ring <= 3; ring++) {
    let r = f32(ring) / 3.0;
    for (var tap = 0; tap < 8; tap++) {
      let a = (f32(tap) + f32(ring) * 0.5) * TAU / 8.0;
      sum += textureSampleLevel(inputTex, texSampler, input.uv + vec2f(cos(a), sin(a)) * radius * r, 0.0);
      count += 1.0;
    }
  }
  return sum / count;
}`,
  params: {
    layer: layerParam('Blur Layer'),
    maxBlur: {
      type: 'number',
      label: 'Maximum Blur',
      default: 20,
      min: 0,
      max: 200,
      step: 1,
      animatable: true,
    },
    invert: { type: 'boolean', label: 'Invert Blur', default: false },
  },
  packUniforms: (p, w, h) => new Float32Array([num(p.maxBlur, 20), flag(p.invert), w, h]),
}

const CALCULATION_MODES = [
  'normal',
  'add',
  'multiply',
  'screen',
  'overlay',
  'difference',
  'lighten',
  'darken',
  'subtract',
] as const

const CALCULATION_MODE_LABELS: Record<(typeof CALCULATION_MODES)[number], string> = {
  normal: 'Normal',
  add: 'Add',
  multiply: 'Multiply',
  screen: 'Screen',
  overlay: 'Overlay',
  difference: 'Difference',
  lighten: 'Lighten',
  darken: 'Darken',
  subtract: 'Subtract',
}

export const calculations: GpuEffectDefinition = {
  id: 'gpu-calculations',
  name: 'Calculations',
  category: 'stylize',
  entryPoint: 'calculationsFragment',
  uniformSize: 16,
  shader: `
struct CalculationsParams { mode: f32, opacity: f32, preserveTransparency: f32, _p: f32 };
@group(0) @binding(0) var texSampler: sampler;
@group(0) @binding(1) var inputTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: CalculationsParams;
${MAP_LAYER_WGSL}
fn blendRgb(base: vec3f, top: vec3f, mode: u32) -> vec3f {
  switch mode {
    case 1u: { return base + top; }
    case 2u: { return base * top; }
    case 3u: { return 1.0 - (1.0 - base) * (1.0 - top); }
    case 4u: { return select(1.0 - 2.0 * (1.0 - base) * (1.0 - top), 2.0 * base * top, base < vec3f(0.5)); }
    case 5u: { return abs(base - top); }
    case 6u: { return max(base, top); }
    case 7u: { return min(base, top); }
    case 8u: { return max(base - top, vec3f(0.0)); }
    default: { return top; }
  }
}
@fragment
fn calculationsFragment(input: VertexOutput) -> @location(0) vec4f {
  let base = textureSample(inputTex, texSampler, input.uv);
  let top = mapLayer(input.uv);
  let amount = top.a * params.opacity;
  let rgb = mix(base.rgb, blendRgb(base.rgb, top.rgb, u32(round(params.mode))), amount);
  let alpha = select(base.a + amount * (1.0 - base.a), base.a, params.preserveTransparency > 0.5);
  return vec4f(rgb, alpha);
}`,
  params: {
    layer: layerParam('Second Layer'),
    mode: {
      type: 'select',
      label: 'Blending Mode',
      default: 'normal',
      options: CALCULATION_MODES.map((value) => ({ value, label: CALCULATION_MODE_LABELS[value] })),
    },
    opacity: {
      type: 'number',
      label: 'Second Layer Opacity',
      default: 1,
      min: 0,
      max: 1,
      step: 0.01,
      animatable: true,
    },
    preserveTransparency: { type: 'boolean', label: 'Preserve Transparency', default: false },
  },
  packUniforms: (p) => {
    const mode = CALCULATION_MODES.indexOf(p.mode as (typeof CALCULATION_MODES)[number])
    return new Float32Array([
      Math.max(0, mode),
      num(p.opacity, 1),
      flag(p.preserveTransparency),
      0,
    ])
  },
}
