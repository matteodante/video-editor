import type { TimelineItem } from '@/types/timeline'

/** The visual clip types: what layer styles draw on and what a `layer` effect param can name. */
const VISUAL_LAYER_TYPES: ReadonlySet<TimelineItem['type']> = new Set([
  'video',
  'image',
  'text',
  'shape',
  'composition',
  'lottie',
])

export function isVisualLayerItem(item: TimelineItem): boolean {
  return VISUAL_LAYER_TYPES.has(item.type)
}

/** The clip the Layer Styles section edits: exactly one selected visual clip. */
export function getLayerStyleTarget(items: readonly TimelineItem[]): TimelineItem | null {
  const [only] = items
  return items.length === 1 && only && isVisualLayerItem(only) ? only : null
}
