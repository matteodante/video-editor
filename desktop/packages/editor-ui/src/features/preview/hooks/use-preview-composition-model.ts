import type { TimelineItem } from '@/types/timeline'
import { type ItemPreview } from '../stores/gizmo-store'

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

