import type { TimelineItem } from '@/types/timeline'
import { type ItemPreview } from '../stores/gizmo-store'

const cropLanes = new Set(['cropLeft', 'cropRight', 'cropTop', 'cropBottom', 'cropSoftness'])

// Crop controls supply the entire evaluated rectangle, including an explicit
// undefined when the last inset is cleared. Rust would otherwise evaluate the
// original lanes again over the held drag. Never mutate the cached document.
export function withLiveCropPreview(
  timeline: Record<string, unknown>,
  preview: Record<string, ItemPreview> | null,
): Record<string, unknown> {
  if (!preview || !Array.isArray(timeline.keyframes)) return timeline
  const active = new Set(Object.keys(preview).filter(id => {
    const properties = preview[id]?.properties
    return properties && 'crop' in properties
  }))
  if (!active.size) return timeline
  const keyframes = timeline.keyframes.map(record => {
    if (!active.has(record.itemId) || !Array.isArray(record.lanes)) return record
    const lanes = record.lanes.filter((lane: { property: string }) => !cropLanes.has(lane.property))
    return { ...record, lanes }
  })
  return { ...timeline, keyframes }
}

export function mergeLiveItemPreview(
  item: TimelineItem,
  preview: ItemPreview | undefined,
): TimelineItem {
  let liveItem = preview?.properties ? ({ ...item, ...preview.properties } as TimelineItem) : item

  if (liveItem.type === 'lottie' && preview?.lottie) {
    liveItem = { ...liveItem, ...preview.lottie }
  }

  return liveItem
}

