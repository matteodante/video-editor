import { getGpuEffect } from '@/infrastructure/gpu-effects'
import { MAX_PACKED_RGB, MIN_PACKED_RGB } from '@/features/keyframes/utils/color-keyframes'
import { LAYER_STYLE_NUMBER_RANGES, parseLayerStyleAnimatableProperty } from '@/types/layer-style'
import { MASK_EXPANSION_LIMIT_PX } from '@/types/masks'
import {
  isBuiltInAnimatableProperty,
  parseEffectAnimatableProperty,
  parsePathVertexAnimatableProperty,
  type AnimatableProperty,
  type BuiltInAnimatableProperty,
} from '@/types/keyframe'

interface PropertyValueRange {
  property: AnimatableProperty
  min: number
  max: number
  unit: string
  decimals: number
}

const BUILT_IN_PROPERTY_VALUE_RANGES: Record<BuiltInAnimatableProperty, PropertyValueRange> = {
  x: { property: 'x', min: -1000, max: 2000, unit: 'px', decimals: 0 },
  y: { property: 'y', min: -1000, max: 2000, unit: 'px', decimals: 0 },
  width: { property: 'width', min: 0, max: 2000, unit: 'px', decimals: 0 },
  height: { property: 'height', min: 0, max: 2000, unit: 'px', decimals: 0 },
  anchorX: { property: 'anchorX', min: -1000, max: 2000, unit: 'px', decimals: 0 },
  anchorY: { property: 'anchorY', min: -1000, max: 2000, unit: 'px', decimals: 0 },
  rotation: { property: 'rotation', min: -360, max: 360, unit: '°', decimals: 1 },
  opacity: { property: 'opacity', min: 0, max: 1, unit: '', decimals: 2 },
  cornerRadius: { property: 'cornerRadius', min: 0, max: 1000, unit: 'px', decimals: 0 },
  cropLeft: { property: 'cropLeft', min: 0, max: 4000, unit: 'px', decimals: 0 },
  cropRight: { property: 'cropRight', min: 0, max: 4000, unit: 'px', decimals: 0 },
  cropTop: { property: 'cropTop', min: 0, max: 4000, unit: 'px', decimals: 0 },
  cropBottom: { property: 'cropBottom', min: 0, max: 4000, unit: 'px', decimals: 0 },
  cropSoftness: { property: 'cropSoftness', min: -2000, max: 2000, unit: 'px', decimals: 0 },
  volume: { property: 'volume', min: -60, max: 20, unit: 'dB', decimals: 1 },
  textStyleScale: { property: 'textStyleScale', min: 0.5, max: 6, unit: 'x', decimals: 2 },
  fontSize: { property: 'fontSize', min: 8, max: 500, unit: 'px', decimals: 0 },
  lineHeight: { property: 'lineHeight', min: 0.5, max: 3, unit: 'x', decimals: 2 },
  textPadding: { property: 'textPadding', min: 0, max: 160, unit: 'px', decimals: 0 },
  backgroundRadius: { property: 'backgroundRadius', min: 0, max: 200, unit: 'px', decimals: 0 },
  textShadowOffsetX: {
    property: 'textShadowOffsetX',
    min: -100,
    max: 100,
    unit: 'px',
    decimals: 0,
  },
  textShadowOffsetY: {
    property: 'textShadowOffsetY',
    min: -100,
    max: 100,
    unit: 'px',
    decimals: 0,
  },
  textShadowBlur: { property: 'textShadowBlur', min: 0, max: 160, unit: 'px', decimals: 0 },
  strokeWidth: { property: 'strokeWidth', min: 0, max: 24, unit: 'px', decimals: 0 },
  trimPathStart: { property: 'trimPathStart', min: 0, max: 100, unit: '%', decimals: 1 },
  trimPathEnd: { property: 'trimPathEnd', min: 0, max: 100, unit: '%', decimals: 1 },
  trimPathOffset: { property: 'trimPathOffset', min: -360, max: 360, unit: '°', decimals: 1 },
  taperStartWidth: { property: 'taperStartWidth', min: 0, max: 200, unit: '%', decimals: 1 },
  taperEndWidth: { property: 'taperEndWidth', min: 0, max: 200, unit: '%', decimals: 1 },
  taperStartLength: { property: 'taperStartLength', min: 0, max: 100, unit: '%', decimals: 1 },
  taperEndLength: { property: 'taperEndLength', min: 0, max: 100, unit: '%', decimals: 1 },
  maskExpansion: {
    property: 'maskExpansion',
    min: -MASK_EXPANSION_LIMIT_PX,
    max: MASK_EXPANSION_LIMIT_PX,
    unit: 'px',
    decimals: 1,
  },
  framingX: { property: 'framingX', min: -1, max: 1, unit: '', decimals: 2 },
  framingY: { property: 'framingY', min: -1, max: 1, unit: '', decimals: 2 },
  z: { property: 'z', min: -5000, max: 5000, unit: 'px', decimals: 0 },
  scaleX: { property: 'scaleX', min: -400, max: 400, unit: '%', decimals: 1 },
  scaleY: { property: 'scaleY', min: -400, max: 400, unit: '%', decimals: 1 },
  scaleZ: { property: 'scaleZ', min: -400, max: 400, unit: '%', decimals: 1 },
  anchorZ: { property: 'anchorZ', min: -2000, max: 2000, unit: 'px', decimals: 0 },
  rotationX: { property: 'rotationX', min: -360, max: 360, unit: '°', decimals: 1 },
  rotationY: { property: 'rotationY', min: -360, max: 360, unit: '°', decimals: 1 },
  rotationZ: { property: 'rotationZ', min: -360, max: 360, unit: '°', decimals: 1 },
  pointOfInterestX: { property: 'pointOfInterestX', min: -5000, max: 5000, unit: 'px', decimals: 0 },
  pointOfInterestY: { property: 'pointOfInterestY', min: -5000, max: 5000, unit: 'px', decimals: 0 },
  pointOfInterestZ: { property: 'pointOfInterestZ', min: -5000, max: 5000, unit: 'px', decimals: 0 },
  cameraZoom: { property: 'cameraZoom', min: 1, max: 20000, unit: 'px', decimals: 0 },
  cameraFocusDistance: { property: 'cameraFocusDistance', min: 1, max: 20000, unit: 'px', decimals: 0 },
  cameraAperture: { property: 'cameraAperture', min: 0, max: 1000, unit: 'px', decimals: 1 },
  cameraBlurLevel: { property: 'cameraBlurLevel', min: 0, max: 5, unit: '', decimals: 2 },
  lightIntensity: { property: 'lightIntensity', min: 0, max: 1000, unit: '', decimals: 2 },
  lightConeAngle: { property: 'lightConeAngle', min: 1, max: 178, unit: '°', decimals: 1 },
  lightConeFeather: { property: 'lightConeFeather', min: 0, max: 1, unit: '', decimals: 2 },
  lightTargetX: { property: 'lightTargetX', min: -5000, max: 5000, unit: 'px', decimals: 0 },
  lightTargetY: { property: 'lightTargetY', min: -5000, max: 5000, unit: 'px', decimals: 0 },
  lightTargetZ: { property: 'lightTargetZ', min: -5000, max: 5000, unit: 'px', decimals: 0 },
  lightDirectionX: { property: 'lightDirectionX', min: -1, max: 1, unit: '', decimals: 2 },
  lightDirectionY: { property: 'lightDirectionY', min: -1, max: 1, unit: '', decimals: 2 },
  lightDirectionZ: { property: 'lightDirectionZ', min: -1, max: 1, unit: '', decimals: 2 },
  particleBirthRate: { property: 'particleBirthRate', min: 0, max: 25000, unit: '/s', decimals: 0 },
  particleLongevity: { property: 'particleLongevity', min: 0.05, max: 10, unit: 's', decimals: 2 },
  particleVelocity: { property: 'particleVelocity', min: 0, max: 1500, unit: '', decimals: 0 },
  particleGravity: { property: 'particleGravity', min: -2000, max: 2000, unit: '', decimals: 0 },
  particleSize: { property: 'particleSize', min: 0, max: 500, unit: 'px', decimals: 1 },
  particleSeed: { property: 'particleSeed', min: 0, max: 999999, unit: '', decimals: 0 },
  textPathFirstMargin: { property: 'textPathFirstMargin', min: -2000, max: 2000, unit: 'px', decimals: 1 },
  textPathLastMargin: { property: 'textPathLastMargin', min: -2000, max: 2000, unit: 'px', decimals: 1 },
}

const REFERENCE_EXTENT = 1920
const ROUND_TO = 100

let scale = 1

type ScaledProperty =
  | 'x'
  | 'y'
  | 'width'
  | 'height'
  | 'anchorX'
  | 'anchorY'
  | 'cropLeft'
  | 'cropRight'
  | 'cropTop'
  | 'cropBottom'
  | 'cropSoftness'

const SCALED_PROPERTIES = new Set<string>([
  'x',
  'y',
  'width',
  'height',
  'anchorX',
  'anchorY',
  'cropLeft',
  'cropRight',
  'cropTop',
  'cropBottom',
  'cropSoftness',
] satisfies ScaledProperty[])

function scaleBound(value: number): number {
  if (scale === 1 || value === 0) return value
  return Math.sign(value) * Math.ceil((Math.abs(value) * scale) / ROUND_TO) * ROUND_TO
}

export function setPropertyRangeCanvas(canvas: { width: number; height: number }): void {
  const extent = Math.max(canvas.width, canvas.height)
  scale = Number.isFinite(extent) && extent > REFERENCE_EXTENT ? extent / REFERENCE_EXTENT : 1
}

function getDecimalsFromStep(step: number | undefined): number {
  if (step === undefined || !Number.isFinite(step) || step >= 1) {
    return 0
  }

  const normalized = step.toString()
  const decimalIndex = normalized.indexOf('.')
  return decimalIndex === -1 ? 0 : normalized.length - decimalIndex - 1
}

function inferUnit(label: string): string {
  if (label.includes('Hue')) return '°'
  if (label.includes('(EV)')) return 'EV'
  return ''
}

function getPathPropertyValueRange(
  property: AnimatableProperty,
): PropertyValueRange | null {
  const pathVertex = parsePathVertexAnimatableProperty(property)
  if (!pathVertex) return null
  const isPosition =
    pathVertex.component === 'positionX' || pathVertex.component === 'positionY'
  return {
    property,
    min: isPosition ? 0 : -2,
    max: isPosition ? 1 : 2,
    unit: '',
    decimals: 3,
  }
}

function getEffectPropertyValueRange(
  property: AnimatableProperty,
): PropertyValueRange | null {
  const parsed = parseEffectAnimatableProperty(property)
  if (!parsed) return null

  const definition = getGpuEffect(parsed.gpuEffectType)
  const param = definition?.params[parsed.paramKey]
  if (!definition || !param) {
    return null
  }

  if (param.type === 'color') {
    return {
      property,
      min: MIN_PACKED_RGB,
      max: MAX_PACKED_RGB,
      unit: '',
      decimals: 0,
    }
  }

  if (param.type !== 'number') {
    return null
  }

  return {
    property,
    min: param.min ?? 0,
    max: param.max ?? 1,
    unit: inferUnit(param.label),
    decimals: getDecimalsFromStep(param.step),
  }
}

/** Graph and scrub bounds for `timeRemap`, in nested seconds; edits clamp to the composition. */
const TIME_REMAP_RANGE_SECONDS = 3600

function getLayerStylePropertyValueRange(property: AnimatableProperty): PropertyValueRange | null {
  if (property === 'timeRemap') {
    return { property, min: 0, max: TIME_REMAP_RANGE_SECONDS, unit: 's', decimals: 2 }
  }
  const parsed = parseLayerStyleAnimatableProperty(property)
  if (!parsed) return null
  const range = LAYER_STYLE_NUMBER_RANGES[parsed.param]
  return {
    property,
    min: range.min,
    max: range.max,
    unit: range.displayScale === 1 ? range.unit : '',
    decimals: getDecimalsFromStep(range.step),
  }
}

/** Selector and animator lanes of animated text: percent, but for what turns, moves or counts. */
function getTextSelectorPropertyValueRange(
  property: AnimatableProperty,
): PropertyValueRange | null {
  const [kind, , selectorOrProp = '', param = ''] = property.split(':')
  if (kind === 'textSelector') {
    if (param === 'wigglesPerSecond') return { property, min: 0, max: 30, unit: '', decimals: 1 }
    if (param.endsWith('Phase')) return { property, min: -360, max: 360, unit: '°', decimals: 0 }
    const signed = ['offset', 'amount', 'easeHigh', 'easeLow', 'maxAmount', 'minAmount']
    return { property, min: signed.includes(param) ? -100 : 0, max: 100, unit: '%', decimals: 1 }
  }
  if (kind === 'textAnimator') {
    if (/^(rotation|skew)/.test(selectorOrProp)) {
      return { property, min: -360, max: 360, unit: '°', decimals: 1 }
    }
    if (/^scale/.test(selectorOrProp)) {
      return { property, min: -400, max: 400, unit: '%', decimals: 1 }
    }
    if (selectorOrProp === 'opacity') return { property, min: 0, max: 100, unit: '%', decimals: 0 }
    return { property, min: -1000, max: 1000, unit: 'px', decimals: 1 }
  }
  return null
}

function getPropertyValueRange(property: AnimatableProperty): PropertyValueRange | null {
  if (isBuiltInAnimatableProperty(property)) {
    return BUILT_IN_PROPERTY_VALUE_RANGES[property]
  }
  return (
    getPathPropertyValueRange(property) ??
    getEffectPropertyValueRange(property) ??
    getLayerStylePropertyValueRange(property) ??
    getTextSelectorPropertyValueRange(property)
  )
}

export const PROPERTY_VALUE_RANGES = new Proxy<Record<string, PropertyValueRange>>(
  { ...BUILT_IN_PROPERTY_VALUE_RANGES },
  {
    get(target, prop) {
      if (typeof prop !== 'string') {
        return undefined
      }

      if (SCALED_PROPERTIES.has(prop)) {
        const base = target[prop]!
        return { ...base, min: scaleBound(base.min), max: scaleBound(base.max) }
      }

      return target[prop] ?? getPropertyValueRange(prop as AnimatableProperty) ?? undefined
    },
  },
) as Record<AnimatableProperty, PropertyValueRange>

/** Properties without hard engine limits: their `PROPERTY_VALUE_RANGES` are only graph defaults. */
const UNLIMITED_PROPERTIES: ReadonlySet<AnimatableProperty> = new Set<AnimatableProperty>([
  'x',
  'y',
  'z',
  'anchorX',
  'anchorY',
  'anchorZ',
  'scaleX',
  'scaleY',
  'scaleZ',
  'rotation',
  'rotationX',
  'rotationY',
  'rotationZ',
  'cropLeft',
  'cropRight',
  'cropTop',
  'cropBottom',
  'cropSoftness',
  'textShadowOffsetX',
  'textShadowOffsetY',
  'textPathFirstMargin',
  'textPathLastMargin',
  'trimPathOffset',
  'maskExpansion',
  'framingX',
  'framingY',
  'pointOfInterestX',
  'pointOfInterestY',
  'pointOfInterestZ',
  'lightTargetX',
  'lightTargetY',
  'lightTargetZ',
  'lightDirectionX',
  'lightDirectionY',
  'lightDirectionZ',
  'particleVelocity',
  'particleGravity',
  'particleSeed',
])

/** Authoritative edit limits matching `crates/editor-core/src/property_descriptors.rs`. */
const ENGINE_VALUE_LIMITS: Partial<
  Record<BuiltInAnimatableProperty, { min?: number; max?: number }>
> = {
  width: { min: 0 },
  height: { min: 0 },
  opacity: { min: 0, max: 1 },
  cornerRadius: { min: 0 },
  volume: { min: -100, max: 24 },
  textStyleScale: { min: 0.01 },
  fontSize: { min: 1 },
  lineHeight: { min: 0.1 },
  textPadding: { min: 0 },
  backgroundRadius: { min: 0 },
  textShadowBlur: { min: 0 },
  strokeWidth: { min: 0 },
  trimPathStart: { min: 0, max: 100 },
  trimPathEnd: { min: 0, max: 100 },
  taperStartWidth: { min: 0 },
  taperEndWidth: { min: 0 },
  taperStartLength: { min: 0 },
  taperEndLength: { min: 0 },
  cameraZoom: { min: 1 },
  cameraFocusDistance: { min: 1 },
  cameraAperture: { min: 0 },
  cameraBlurLevel: { min: 0 },
  lightIntensity: { min: 0 },
  lightConeAngle: { min: 0, max: 180 },
  lightConeFeather: { min: 0, max: 1 },
  particleBirthRate: { min: 0 },
  particleLongevity: { min: 0.01 },
  particleSize: { min: 0 },
}

/** What an edit may write, `undefined` where any finite number goes. */
export function getPropertyValueLimits(
  property: AnimatableProperty,
): { min?: number; max?: number } | undefined {
  if (UNLIMITED_PROPERTIES.has(property)) return undefined
  if (property === 'timeRemap') return { min: 0 }
  if (isBuiltInAnimatableProperty(property) && ENGINE_VALUE_LIMITS[property]) {
    return ENGINE_VALUE_LIMITS[property]
  }
  return PROPERTY_VALUE_RANGES[property]
}

export function clampPropertyValue(property: AnimatableProperty, value: number): number {
  const limits = getPropertyValueLimits(property)
  if (!limits) return value
  const min = limits.min ?? Number.NEGATIVE_INFINITY
  const max = limits.max ?? Number.POSITIVE_INFINITY
  return Math.max(min, Math.min(max, value))
}

export function isColorAnimatableProperty(property: AnimatableProperty): boolean {
  const parsed = parseEffectAnimatableProperty(property)
  if (!parsed) return false
  return getGpuEffect(parsed.gpuEffectType)?.params[parsed.paramKey]?.type === 'color'
}
