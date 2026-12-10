import type { LayerStyleAnimatableProperty } from './keyframe'

/**
 * Layer styles on visual timeline items (`layerStyles` in the canonical `2.1` project).
 * Mirrors Rust `editor_types::layer::LayerStyle` and `io.rs` `parse_layer_styles` /
 * `layer_styles_to_value`, so a style the UI writes serializes back from Rust unchanged.
 */

export const LAYER_STYLE_KINDS = [
  'dropShadow',
  'innerShadow',
  'outerGlow',
  'innerGlow',
  'bevel',
  'stroke',
] as const

export type LayerStyleKind = (typeof LAYER_STYLE_KINDS)[number]

export const LAYER_STYLE_POSITIONS = ['outside', 'inside', 'center'] as const

export type LayerStylePosition = (typeof LAYER_STYLE_POSITIONS)[number]

type InnerLayerStyleKind = 'innerShadow' | 'innerGlow'

interface LayerStyleCommon {
  id: string
  enabled: boolean
  /** `#rrggbb`, or `#rrggbbaa` when the alpha is below `ff` (Rust `hex_rgba`). */
  color: string
  secondaryColor: string
  opacity: number
  angle: number
  distance: number
  size: number
  soften: number
  depth: number
  altitude: number
  position: LayerStylePosition
}

/** Rust writes the shared spread value as `choke` for the inner kinds and `spread` otherwise. */
export type LayerStyle =
  | (LayerStyleCommon & { kind: InnerLayerStyleKind; choke: number })
  | (LayerStyleCommon & { kind: Exclude<LayerStyleKind, InnerLayerStyleKind>; spread: number })

export type LayerStyleNumberParam =
  | 'opacity'
  | 'angle'
  | 'distance'
  | 'spread'
  | 'choke'
  | 'size'
  | 'soften'
  | 'depth'
  | 'altitude'

export type LayerStyleColorParam = 'color' | 'secondaryColor'

export type LayerStyleUpdate = Partial<
  Pick<LayerStyleCommon, 'enabled' | 'position' | LayerStyleColorParam> &
    Record<LayerStyleNumberParam, number>
>

export type LayerStyleField =
  | { control: 'number'; param: LayerStyleNumberParam; labelKey: string }
  | { control: 'color'; param: LayerStyleColorParam; labelKey: string }
  | { control: 'position'; labelKey: string }

export interface LayerStyleNumberRange {
  min: number
  max: number
  step: number
  unit: 'px' | '°' | '%'
  /** Factor between the stored value and the shown one (opacity is stored `0..1`, shown in %). */
  displayScale: 1 | 100
}

/** Slider bounds; the lower bounds and the closed upper bounds match Rust's clamps. */
export const LAYER_STYLE_NUMBER_RANGES: Record<LayerStyleNumberParam, LayerStyleNumberRange> = {
  opacity: { min: 0, max: 1, step: 0.01, unit: '%', displayScale: 100 },
  angle: { min: -360, max: 360, step: 1, unit: '°', displayScale: 1 },
  distance: { min: 0, max: 500, step: 1, unit: 'px', displayScale: 1 },
  spread: { min: 0, max: 100, step: 1, unit: '%', displayScale: 1 },
  choke: { min: 0, max: 100, step: 1, unit: '%', displayScale: 1 },
  size: { min: 0, max: 250, step: 1, unit: 'px', displayScale: 1 },
  soften: { min: 0, max: 100, step: 1, unit: 'px', displayScale: 1 },
  depth: { min: 0, max: 1000, step: 1, unit: '%', displayScale: 1 },
  altitude: { min: 0, max: 90, step: 1, unit: '°', displayScale: 1 },
}

const field = {
  color: { control: 'color', param: 'color', labelKey: 'layerStyles.fields.color' },
  opacity: { control: 'number', param: 'opacity', labelKey: 'layerStyles.fields.opacity' },
  angle: { control: 'number', param: 'angle', labelKey: 'layerStyles.fields.angle' },
  distance: { control: 'number', param: 'distance', labelKey: 'layerStyles.fields.distance' },
  spread: { control: 'number', param: 'spread', labelKey: 'layerStyles.fields.spread' },
  choke: { control: 'number', param: 'choke', labelKey: 'layerStyles.fields.choke' },
  size: { control: 'number', param: 'size', labelKey: 'layerStyles.fields.size' },
} as const satisfies Record<string, LayerStyleField>

/** The fields each kind uses, in display order. */
export const LAYER_STYLE_FIELDS: Record<LayerStyleKind, readonly LayerStyleField[]> = {
  dropShadow: [field.color, field.opacity, field.angle, field.distance, field.spread, field.size],
  innerShadow: [field.color, field.opacity, field.angle, field.distance, field.choke, field.size],
  outerGlow: [field.color, field.opacity, field.spread, field.size],
  innerGlow: [field.color, field.opacity, field.choke, field.size],
  bevel: [
    { control: 'color', param: 'color', labelKey: 'layerStyles.fields.highlight' },
    { control: 'color', param: 'secondaryColor', labelKey: 'layerStyles.fields.shadow' },
    field.opacity,
    field.angle,
    { control: 'number', param: 'altitude', labelKey: 'layerStyles.fields.altitude' },
    { control: 'number', param: 'depth', labelKey: 'layerStyles.fields.depth' },
    field.size,
    { control: 'number', param: 'soften', labelKey: 'layerStyles.fields.soften' },
  ],
  stroke: [
    field.color,
    field.opacity,
    field.size,
    { control: 'position', labelKey: 'layerStyles.fields.position' },
  ],
}

/** English names; the UI reads `layerStyles.kinds.<kind>` and falls back to these. */
export const LAYER_STYLE_KIND_LABELS: Record<LayerStyleKind, string> = {
  dropShadow: 'Drop Shadow',
  innerShadow: 'Inner Shadow',
  outerGlow: 'Outer Glow',
  innerGlow: 'Inner Glow',
  bevel: 'Bevel',
  stroke: 'Stroke',
}

/** English names; the UI reads `layerStyles.fields.<param>` and falls back to these. */
export const LAYER_STYLE_NUMBER_LABELS: Record<LayerStyleNumberParam, string> = {
  opacity: 'Opacity',
  angle: 'Angle',
  distance: 'Distance',
  spread: 'Spread',
  choke: 'Choke',
  size: 'Size',
  soften: 'Soften',
  depth: 'Depth',
  altitude: 'Altitude',
}

const DEFAULT_COLORS: Record<LayerStyleKind, string> = {
  dropShadow: '#000000',
  innerShadow: '#000000',
  outerGlow: '#ffffbe',
  innerGlow: '#ffffbe',
  bevel: '#ffffff',
  stroke: '#ffffff',
}

const ID_PREFIXES: Record<LayerStyleKind, string> = {
  dropShadow: 'ds',
  innerShadow: 'is',
  outerGlow: 'og',
  innerGlow: 'ig',
  bevel: 'bv',
  stroke: 'st',
}

export function isLayerStyleKind(value: unknown): value is LayerStyleKind {
  return typeof value === 'string' && (LAYER_STYLE_KINDS as readonly string[]).includes(value)
}

function isInnerKind(kind: LayerStyleKind): kind is InnerLayerStyleKind {
  return kind === 'innerShadow' || kind === 'innerGlow'
}

/** Rust `LayerStyle::with_defaults`, in the key order of `layer_styles_to_value`. */
export function createLayerStyle(id: string, kind: LayerStyleKind): LayerStyle {
  const body = {
    enabled: true,
    color: DEFAULT_COLORS[kind],
    secondaryColor: '#000000',
    opacity: 0.75,
    angle: 120,
    distance: 5,
  }
  const tail = { size: 5, soften: 0, depth: 100, altitude: 30, position: 'outside' as const }
  return isInnerKind(kind)
    ? { id, kind, ...body, choke: 0, ...tail }
    : { id, kind, ...body, spread: 0, ...tail }
}

/** The smallest unused `<prefix>-<n>` id; never contains `:` (the lane key separator). */
export function nextLayerStyleId(kind: LayerStyleKind, styles: readonly LayerStyle[]): string {
  const taken = new Set(styles.map((style) => style.id))
  let n = 1
  while (taken.has(`${ID_PREFIXES[kind]}-${n}`)) n += 1
  return `${ID_PREFIXES[kind]}-${n}`
}

export function layerStyleNumberParams(kind: LayerStyleKind): LayerStyleNumberParam[] {
  return LAYER_STYLE_FIELDS[kind].flatMap((entry) =>
    entry.control === 'number' ? [entry.param] : [],
  )
}

export function getLayerStyleNumber(style: LayerStyle, param: LayerStyleNumberParam): number {
  if (param === 'spread') return 'spread' in style ? style.spread : style.choke
  if (param === 'choke') return 'choke' in style ? style.choke : style.spread
  return style[param]
}

/** Lowercase `#rrggbb`, or `#rrggbbaa` when not opaque; `null` when Rust would reject it. */
export function normalizeLayerStyleColor(value: string): string | null {
  const match = /^#([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/i.exec(value.trim())
  if (!match) return null
  let digits = match[1]!.toLowerCase()
  if (digits.length <= 4) digits = [...digits].map((ch) => ch + ch).join('')
  if (digits.length === 8 && digits.endsWith('ff')) digits = digits.slice(0, 6)
  return `#${digits}`
}

const NUMBER_CLAMPS: Record<LayerStyleNumberParam, (value: number) => number> = {
  opacity: (v) => Math.min(1, Math.max(0, v)),
  angle: (v) => v,
  distance: (v) => Math.max(0, v),
  spread: (v) => Math.min(100, Math.max(0, v)),
  choke: (v) => Math.min(100, Math.max(0, v)),
  size: (v) => Math.max(0, v),
  soften: (v) => Math.max(0, v),
  depth: (v) => Math.max(0, v),
  altitude: (v) => Math.min(90, Math.max(0, v)),
}

/**
 * Apply an edit with Rust's parse clamps. `spread` and `choke` name the same value, so
 * either key updates whichever one the kind writes.
 */
export function applyLayerStyleUpdate(style: LayerStyle, update: LayerStyleUpdate): LayerStyle {
  const next: Record<string, unknown> = { ...style }
  for (const [key, raw] of Object.entries(update)) {
    if (raw === undefined) continue
    if (key === 'enabled' && typeof raw === 'boolean') next.enabled = raw
    else if (key === 'position' && (LAYER_STYLE_POSITIONS as readonly unknown[]).includes(raw)) {
      next.position = raw
    } else if ((key === 'color' || key === 'secondaryColor') && typeof raw === 'string') {
      const color = normalizeLayerStyleColor(raw)
      if (color) next[key] = color
    } else if (key in NUMBER_CLAMPS && typeof raw === 'number' && Number.isFinite(raw)) {
      const param = key as LayerStyleNumberParam
      const target = param === 'spread' || param === 'choke' ? spreadKey(style.kind) : param
      next[target] = NUMBER_CLAMPS[param](raw)
    }
  }
  return next as unknown as LayerStyle
}

function spreadKey(kind: LayerStyleKind): 'spread' | 'choke' {
  return isInnerKind(kind) ? 'choke' : 'spread'
}

export function buildLayerStyleAnimatableProperty(
  kind: LayerStyleKind,
  styleId: string,
  param: LayerStyleNumberParam,
): LayerStyleAnimatableProperty {
  return `layerStyle:${kind}:${styleId}:${param}`
}

export function parseLayerStyleAnimatableProperty(
  property: string,
): { kind: LayerStyleKind; styleId: string; param: LayerStyleNumberParam } | null {
  const parts = property.split(':')
  if (parts.length !== 4 || parts[0] !== 'layerStyle') return null
  const [, kind, styleId, param] = parts
  if (!isLayerStyleKind(kind) || !styleId || !param || !(param in NUMBER_CLAMPS)) return null
  return { kind, styleId, param: param as LayerStyleNumberParam }
}
