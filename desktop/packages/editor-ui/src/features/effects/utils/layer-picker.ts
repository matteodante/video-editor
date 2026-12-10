import type { TimelineItem } from '@/types/timeline'
import { isVisualLayerItem } from './layer-style-target'

/** Radix `SelectItem` rejects `''`, so "None" travels as this value and is stored as `''`. */
export const NO_LAYER_VALUE = '__no-layer__'

export interface LayerPickerOption {
  value: string
  label: string
}

/**
 * The items of the current composition a layer param can name (`isEligible`, by default the
 * visual items), without `excludeIds` (the items the effect sits on). An empty label falls
 * back to the clip type, and repeated names get a ` (n)` suffix so each entry is distinct.
 */
export function getLayerPickerOptions(
  items: readonly TimelineItem[],
  excludeIds: readonly string[],
  isEligible: (item: TimelineItem) => boolean = isVisualLayerItem,
): LayerPickerOption[] {
  const excluded = new Set(excludeIds)
  const sources = items.filter((item) => isEligible(item) && !excluded.has(item.id))
  const names = sources.map((item) => item.label.trim() || item.type)
  const totals = new Map<string, number>()
  for (const name of names) totals.set(name, (totals.get(name) ?? 0) + 1)
  const seen = new Map<string, number>()
  return sources.map((item, index) => {
    const name = names[index]!
    const n = (seen.get(name) ?? 0) + 1
    seen.set(name, n)
    return { value: item.id, label: (totals.get(name) ?? 0) > 1 ? `${name} (${n})` : name }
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
