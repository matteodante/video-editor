import type { TimelineItem } from '@/types/timeline'

/** Radix `SelectItem` rejects `''`, so "None" travels as this value and is stored as `''`. */
export const NO_LAYER_VALUE = '__no-layer__'

const LAYER_SOURCE_TYPES: ReadonlySet<TimelineItem['type']> = new Set([
  'video',
  'image',
  'text',
  'shape',
  'composition',
  'lottie',
])

export interface LayerPickerOption {
  value: string
  label: string
}

/**
 * The visual items of the current composition a layer param can name, without `excludeIds`
 * (the items the effect sits on). Repeated labels get a ` (n)` suffix so each entry is distinct.
 */
export function getLayerPickerOptions(
  items: readonly TimelineItem[],
  excludeIds: readonly string[],
): LayerPickerOption[] {
  const excluded = new Set(excludeIds)
  const sources = items.filter((item) => LAYER_SOURCE_TYPES.has(item.type) && !excluded.has(item.id))
  const totals = new Map<string, number>()
  for (const item of sources) totals.set(item.label, (totals.get(item.label) ?? 0) + 1)
  const seen = new Map<string, number>()
  return sources.map((item) => {
    const n = (seen.get(item.label) ?? 0) + 1
    seen.set(item.label, n)
    const label = (totals.get(item.label) ?? 0) > 1 ? `${item.label} (${n})` : item.label
    return { value: item.id, label }
  })
}

/** The select value for a stored layer id; an id no longer offered shows as "None". */
export function toLayerSelectValue(stored: unknown, options: readonly LayerPickerOption[]): string {
  return typeof stored === 'string' && options.some((option) => option.value === stored)
    ? stored
    : NO_LAYER_VALUE
}

export function fromLayerSelectValue(value: string): string {
  return value === NO_LAYER_VALUE ? '' : value
}
