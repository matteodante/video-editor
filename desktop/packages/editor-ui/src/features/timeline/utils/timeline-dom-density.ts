export const DENSE_TIMELINE_TRACK_ITEM_THRESHOLD = 80
export const DENSE_TIMELINE_OVERVIEW_ITEM_THRESHOLD = DENSE_TIMELINE_TRACK_ITEM_THRESHOLD
export const DENSE_TIMELINE_MAX_OVERVIEW_BUCKETS_PER_TRACK = 1024

export const DEFAULT_TIMELINE_ITEM_CULL_BUFFER_PX = 2000
const DENSE_TIMELINE_ITEM_CULL_BUFFER_PX = 600
const COMPACT_TIMELINE_ITEM_MAX_WIDTH_PX = 36
const MIXED_TIMELINE_COMPACT_ZOOM_STEP = 1.12

export interface TimelineItemDurationBounds {
  itemCount: number
  minDurationInFrames: number
  maxDurationInFrames: number
}

export function getDemotionAwarePixelsPerSecond(
  settledPixelsPerSecond: number,
  livePixelsPerSecond: number,
  isZoomInteracting: boolean,
): number {
  if (!isZoomInteracting) return settledPixelsPerSecond
  return Math.min(settledPixelsPerSecond, livePixelsPerSecond)
}

export function getTimelineItemCullBufferPx(trackItemCount: number): number {
  return trackItemCount >= DENSE_TIMELINE_TRACK_ITEM_THRESHOLD
    ? DENSE_TIMELINE_ITEM_CULL_BUFFER_PX
    : DEFAULT_TIMELINE_ITEM_CULL_BUFFER_PX
}

export function isTimelineItemCompactAtZoom(
  durationInFrames: number,
  fps: number,
  pixelsPerSecond: number,
): boolean {
  if (durationInFrames <= 0 || fps <= 0 || pixelsPerSecond <= 0) return false
  const width = Math.round((durationInFrames / fps) * pixelsPerSecond)
  return width <= COMPACT_TIMELINE_ITEM_MAX_WIDTH_PX
}

export function getTimelineCompactCohortSignal(
  bounds: TimelineItemDurationBounds,
  fps: number,
  pixelsPerSecond: number,
  isZoomInteracting: boolean,
): string {
  const phase = isZoomInteracting ? 'interacting' : 'settled'
  if (bounds.itemCount === 0 || fps <= 0 || pixelsPerSecond <= 0) return `${phase}:none`

  if (
    bounds.minDurationInFrames > 0 &&
    isTimelineItemCompactAtZoom(bounds.maxDurationInFrames, fps, pixelsPerSecond)
  ) {
    return `${phase}:all`
  }
  if (
    bounds.maxDurationInFrames <= 0 ||
    (bounds.minDurationInFrames > 0 &&
      !isTimelineItemCompactAtZoom(bounds.minDurationInFrames, fps, pixelsPerSecond))
  ) {
    return `${phase}:none`
  }

  const zoomBucket = Math.round(
    Math.log(Math.max(pixelsPerSecond, Number.EPSILON)) /
      Math.log(MIXED_TIMELINE_COMPACT_ZOOM_STEP),
  )
  return `${phase}:mixed:${zoomBucket}`
}

export function countCompactTimelineItemsAtZoom(
  sortedDurationsInFrames: ReadonlyArray<number>,
  fps: number,
  pixelsPerSecond: number,
): number {
  let low = 0
  let high = sortedDurationsInFrames.length
  while (low < high) {
    const middle = (low + high) >> 1
    if (
      isTimelineItemCompactAtZoom(
        sortedDurationsInFrames[middle]!,
        fps,
        pixelsPerSecond,
      )
    ) {
      low = middle + 1
    } else {
      high = middle
    }
  }
  return low
}
