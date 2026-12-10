import type { DirectLinkableProperty } from '@/types/keyframe'

export type ExpressionPresetGroup = 'Adjust' | 'Motion' | 'Timing'

export interface ExpressionPreset {
  /** i18n key prefix: `<key>.label` and `<key>.description` hold the user-visible text. */
  key: string
  source: string
  group: ExpressionPresetGroup
  /** Interpolation values for `<key>.description`. */
  values?: { px: number }
}

type ExpressionPresetEntry = Omit<ExpressionPreset, 'key'> & { id: string }

function presets(family: string, entries: readonly ExpressionPresetEntry[]): ExpressionPreset[] {
  return entries.map(({ id, ...preset }) => ({
    ...preset,
    key: `expressions.presets.items.${family}.${id}`,
  }))
}

const DEFAULT_SCALAR_PRESETS = presets('scalar', [
  { id: 'add50', source: 'value + 50', group: 'Adjust' },
  { id: 'subtract50', source: 'value - 50', group: 'Adjust' },
  { id: 'double', source: 'value * 2', group: 'Adjust' },
  { id: 'half', source: 'value * 0.5', group: 'Adjust' },
  { id: 'clamp0To100', source: 'clamp(value, 0, 100)', group: 'Adjust' },
  { id: 'gentleOscillation', source: 'value + Math.sin(time * 2 * Math.PI) * 20', group: 'Motion' },
  { id: 'fastOscillation', source: 'value + Math.sin(time * 4 * Math.PI) * 10', group: 'Motion' },
  {
    id: 'positiveBounce',
    source: 'value + Math.abs(Math.sin(time * 2 * Math.PI)) * 20',
    group: 'Motion',
  },
  { id: 'increaseOverTime', source: 'value + time * 20', group: 'Timing' },
  { id: 'increaseByFrame', source: 'value + timeToFrames(time) * 2', group: 'Timing' },
  { id: 'blendToward100', source: 'linear(time, 0, 2, value, 100)', group: 'Timing' },
])

const POSITION_PRESETS = presets('position', [
  { id: 'offsetRight', source: 'value + [100, 0]', group: 'Adjust', values: { px: 100 } },
  { id: 'offsetDown', source: 'value + [0, 100]', group: 'Adjust', values: { px: 100 } },
  {
    id: 'horizontalDrift',
    source: 'value + [Math.sin(time * 2 * Math.PI) * 50, 0]',
    group: 'Motion',
  },
  { id: 'verticalBob', source: 'value + [0, Math.sin(time * 2 * Math.PI) * 50]', group: 'Motion' },
  {
    id: 'circularOrbit',
    source: 'value + [Math.cos(time * 2 * Math.PI) * 100, Math.sin(time * 2 * Math.PI) * 100]',
    group: 'Motion',
  },
  {
    id: 'ellipticalOrbit',
    source: 'value + [Math.cos(time * 2 * Math.PI) * 140, Math.sin(time * 2 * Math.PI) * 60]',
    group: 'Motion',
  },
  {
    id: 'positiveBounce',
    source: 'value + [0, Math.abs(Math.sin(time * 2 * Math.PI)) * 80]',
    group: 'Motion',
  },
  { id: 'glideTowardOrigin', source: 'linear(time, 0, 2, value, [0, 0])', group: 'Timing' },
])

const ANCHOR_PRESETS: readonly ExpressionPreset[] = POSITION_PRESETS.map((preset) => ({
  ...preset,
  source: preset.source.replaceAll('100', '50').replaceAll('140', '70').replaceAll('80', '40'),
  values: preset.values && { px: preset.values.px / 2 },
}))

const SCALE_PRESETS = presets('scale', [
  { id: 'enlarge10', source: 'value * 1.1', group: 'Adjust' },
  { id: 'shrink10', source: 'value * 0.9', group: 'Adjust' },
  { id: 'resetTo100', source: '[100, 100]', group: 'Adjust' },
  {
    id: 'gentleBreathe',
    source: 'value * (1 + Math.sin(time * 2 * Math.PI) * 0.05)',
    group: 'Motion',
  },
  {
    id: 'strongPulse',
    source: 'value * (1 + Math.sin(time * 2 * Math.PI) * 0.15)',
    group: 'Motion',
  },
  {
    id: 'positivePulse',
    source: 'value * (1 + Math.abs(Math.sin(time * 2 * Math.PI)) * 0.15)',
    group: 'Motion',
  },
  {
    id: 'alternatingAxes',
    source:
      '[value[0] * (1 + Math.sin(time * 2 * Math.PI) * 0.1), value[1] * (1 + Math.cos(time * 2 * Math.PI) * 0.1)]',
    group: 'Motion',
  },
  { id: 'growOverTime', source: 'value * (1 + time * 0.05)', group: 'Timing' },
  { id: 'settleToward100', source: 'linear(time, 0, 2, value, [100, 100])', group: 'Timing' },
])

const ROTATION_PRESETS = presets('rotation', [
  { id: 'quarterTurn', source: 'value + 90', group: 'Adjust' },
  { id: 'halfTurn', source: 'value + 180', group: 'Adjust' },
  { id: 'reverse', source: '-value', group: 'Adjust' },
  { id: 'clockwiseSpin', source: 'value + time * 45', group: 'Motion' },
  { id: 'fastSpin', source: 'value + time * 180', group: 'Motion' },
  { id: 'counterClockwise', source: 'value - time * 45', group: 'Motion' },
  { id: 'gentleSwing', source: 'value + Math.sin(time * 2 * Math.PI) * 15', group: 'Motion' },
  { id: 'fastWobble', source: 'value + Math.sin(time * 6 * Math.PI) * 6', group: 'Motion' },
  { id: 'rotateByFrame', source: 'value + timeToFrames(time) * 2', group: 'Timing' },
])

const OPACITY_PRESETS = presets('opacity', [
  { id: 'halfOpacity', source: 'value * 0.5', group: 'Adjust' },
  { id: 'invertOpacity', source: '100 - value', group: 'Adjust' },
  { id: 'clampValidRange', source: 'clamp(value, 0, 100)', group: 'Adjust' },
  {
    id: 'gentlePulse',
    source: 'clamp(value + Math.sin(time * 2 * Math.PI) * 20, 0, 100)',
    group: 'Motion',
  },
  {
    id: 'strongPulse',
    source: 'clamp(value + Math.sin(time * 2 * Math.PI) * 40, 0, 100)',
    group: 'Motion',
  },
  { id: 'softBlink', source: 'Math.abs(Math.sin(time * Math.PI)) * 100', group: 'Motion' },
  { id: 'rapidBlink', source: 'Math.abs(Math.sin(time * 4 * Math.PI)) * 100', group: 'Motion' },
  { id: 'fadeOut', source: 'clamp(value - time * 25, 0, 100)', group: 'Timing' },
  { id: 'fadeIn', source: 'clamp(value + time * 25, 0, 100)', group: 'Timing' },
])

const PERCENT_PRESETS = presets('percent', [
  { id: 'clamp0To100', source: 'clamp(value, 0, 100)', group: 'Adjust' },
  { id: 'half', source: 'value * 0.5', group: 'Adjust' },
  {
    id: 'gentlePulse',
    source: 'clamp(value + Math.sin(time * 2 * Math.PI) * 15, 0, 100)',
    group: 'Motion',
  },
  { id: 'fullPingPong', source: 'Math.abs(Math.sin(time * Math.PI)) * 100', group: 'Motion' },
  { id: 'revealOverTime', source: 'clamp(value + time * 20, 0, 100)', group: 'Timing' },
])

const OFFSET_PRESETS = presets('offset', [
  { id: 'quarterTurn', source: 'value + 90', group: 'Adjust' },
  { id: 'continuousSpin', source: 'value + time * 90', group: 'Motion' },
  { id: 'fastSpin', source: 'value + time * 360', group: 'Motion' },
  { id: 'gentleSwing', source: 'value + Math.sin(time * 2 * Math.PI) * 45', group: 'Motion' },
])

const PROPERTY_PRESETS: Partial<Record<DirectLinkableProperty, readonly ExpressionPreset[]>> = {
  position: POSITION_PRESETS,
  anchor: ANCHOR_PRESETS,
  scale: SCALE_PRESETS,
  rotation: ROTATION_PRESETS,
  opacity: OPACITY_PRESETS,
  trimPathStart: PERCENT_PRESETS,
  trimPathEnd: PERCENT_PRESETS,
  taperStartWidth: PERCENT_PRESETS,
  taperEndWidth: PERCENT_PRESETS,
  taperStartLength: PERCENT_PRESETS,
  taperEndLength: PERCENT_PRESETS,
  trimPathOffset: OFFSET_PRESETS,
}

export function getExpressionPresets(
  property: DirectLinkableProperty,
): readonly ExpressionPreset[] {
  return PROPERTY_PRESETS[property] ?? DEFAULT_SCALAR_PRESETS
}

export const EXPRESSION_GUIDE_SECTIONS = [
  { id: 'basics' },
  { id: 'functions' },
  { id: 'references' },
  { id: 'errors' },
  { id: 'recipes' },
] as const

export type ExpressionGuideSectionId = (typeof EXPRESSION_GUIDE_SECTIONS)[number]['id']

/**
 * `expressions.reference.<id>.title` and `.description` hold the user-visible text. `syntax` is
 * expression code shown verbatim; `syntaxKey` is an i18n key for the entries whose syntax column
 * names a UI control instead of code.
 */
export type ExpressionGuideItem = { id: string } & ({ syntax: string } | { syntaxKey: string })

export const EXPRESSION_GUIDE_ITEMS: Record<
  Exclude<ExpressionGuideSectionId, 'recipes'>,
  readonly ExpressionGuideItem[]
> = {
  basics: [
    { id: 'currentValue', syntax: 'value' },
    { id: 'seconds', syntax: 'time' },
    { id: 'frame', syntax: 'timeToFrames(time)' },
    { id: 'arithmetic', syntax: '+  -  *  /' },
    { id: 'vector', syntax: '[x, y]' },
  ],
  functions: [
    { id: 'sineCosine', syntax: 'Math.sin(x)  Math.cos(x)' },
    { id: 'absolute', syntax: 'Math.abs(x)' },
    { id: 'minMax', syntax: 'Math.min(a, b)  Math.max(a, b)' },
    { id: 'clamp', syntax: 'clamp(x, min, max)' },
    { id: 'interpolate', syntax: 'linear(t, tMin, tMax, from, to)' },
    { id: 'wiggle', syntax: 'wiggle(freq, amp)' },
  ],
  references: [
    { id: 'propertyReference', syntax: 'prop("layer-id", "property")' },
    { id: 'layerByName', syntax: 'thisComp.layer("Title").transform.position' },
    { id: 'expressionControl', syntax: 'effect("Accent")("Color")' },
    { id: 'pickProperty', syntaxKey: 'expressions.editor.pickProperty' },
    { id: 'addOffset', syntax: 'prop("…", "x") + 50' },
    { id: 'valueTypes', syntax: 'scalar ↔ scalar  ·  vector ↔ vector' },
  ],
  errors: [
    { id: 'wrongValueType', syntax: '[x, y] vs number' },
    { id: 'unavailableReference', syntax: 'prop("…", "…")' },
    { id: 'runtimeError', syntax: 'thisComp.layer("Gone")' },
    { id: 'unknownName', syntax: 'sin(time)' },
    { id: 'syntaxError', syntaxKey: 'expressions.reference.syntaxError.syntax' },
  ],
}
