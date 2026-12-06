import type { Rect } from '@/shared/marquee/use-marquee-selection'
import type { TimelineItem } from '@/types/timeline'
import { expandSelectionWithLinkedItems } from './linked-items'

export function isTimelineMarqueeBackgroundTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) {
    return false
  }
  if (!target.closest('.timeline-tracks')) {
    return false
  }
  if (
    target.tagName === 'BUTTON' ||
    target.tagName === 'INPUT' ||
    target.tagName === 'A' ||
    target.closest('button') ||
    target.closest('input') ||
    target.closest('a') ||
    target.closest('[role="button"]') ||
    target.closest('[role="menu"]') ||
    target.closest('[data-item-id]') ||
    target.closest('[data-timeline-density-bucket]') ||
    target.closest('[data-media-id]') ||
    target.closest('[data-composition-id]') ||
    target.closest('.timeline-ruler') ||
    target.closest('[data-marquee-ignore]') ||
    target.closest('[data-playhead-handle]') ||
    target.closest('[data-gizmo]') ||
    target.closest('[data-resize-handle]') ||
    target.closest('[data-track-push]') ||
    target.style.cursor === 'col-resize' ||
    target.style.cursor === 'ns-resize'
  ) {
    return false
  }
  return true
}

export function resolveTimelineMarqueeSelectionIds(params: {
  previousSelectedIds: readonly string[]
  intersectedIds: readonly string[]
  append: boolean
  items: TimelineItem[]
  linkedSelectionEnabled: boolean
}): string[] {
  const { previousSelectedIds, intersectedIds, append, items, linkedSelectionEnabled } = params
  const baseIds = append
    ? Array.from(new Set([...previousSelectedIds, ...intersectedIds]))
    : [...intersectedIds]
  return linkedSelectionEnabled ? expandSelectionWithLinkedItems(items, baseIds) : baseIds
}

export function shouldSuppressTimelineContainerClick(params: {
  marqueeWasActive: boolean
  marqueeJustFinished: boolean
  dragWasActive: boolean
  scrubWasActive: boolean
  pointerDownOnItem: boolean
  shiftKey: boolean
  metaKey: boolean
  ctrlKey: boolean
}): boolean {
  if (
    params.marqueeWasActive ||
    params.marqueeJustFinished ||
    params.dragWasActive ||
    params.scrubWasActive ||
    params.pointerDownOnItem
  ) {
    return true
  }

  return params.shiftKey || params.metaKey || params.ctrlKey
}

function readRect(element: Element): Rect {
  const rect = element.getBoundingClientRect()
  return {
    left: rect.left,
    top: rect.top,
    right: rect.right,
    bottom: rect.bottom,
    width: rect.width,
    height: rect.height,
  }
}

export function resolveTimelineMarqueeItems(
  container: HTMLElement,
  itemIds: ReadonlyArray<string>,
  itemById: Readonly<Record<string, TimelineItem>>,
  totalFrames: number,
): Array<{ id: string; rect: Rect | null }> {
  const nativeRects = new Map<string, Rect>()
  for (const element of container.querySelectorAll<HTMLElement>(
    '[data-timeline-item][data-item-id]',
  )) {
    const id = element.dataset.itemId
    if (id) nativeRects.set(id, readRect(element))
  }

  const surface = container.querySelector<HTMLElement>(
    '[data-timeline-committed-surface="tracks"]',
  )
  const trackGeometry = new Map<string, { rowRect: Rect; contentRect: Rect }>()
  if (surface) {
    for (const element of surface.querySelectorAll<HTMLElement>('[data-track-id]')) {
      const trackId = element.dataset.trackId
      if (!trackId || trackGeometry.has(trackId)) continue
      const contentLayer = element.querySelector<HTMLElement>('[data-timeline-track-content-layer]')
      trackGeometry.set(trackId, {
        rowRect: readRect(element),
        contentRect: readRect(contentLayer ?? element),
      })
    }
  }

  return itemIds.map((id) => {
    const nativeRect = nativeRects.get(id)
    if (nativeRect) return { id, rect: nativeRect }

    const item = itemById[id]
    const geometry = item ? trackGeometry.get(item.trackId) : undefined
    if (!item || !geometry || totalFrames <= 0) {
      return { id, rect: null }
    }

    const { rowRect, contentRect } = geometry
    const pixelsPerFrame = contentRect.width / totalFrames
    const left = contentRect.left + item.from * pixelsPerFrame
    const width = Math.max(0, item.durationInFrames * pixelsPerFrame)
    return {
      id,
      rect: {
        left,
        top: rowRect.top + 1,
        right: left + width,
        bottom: rowRect.bottom - 1,
        width,
        height: Math.max(0, rowRect.height - 2),
      },
    }
  })
}
