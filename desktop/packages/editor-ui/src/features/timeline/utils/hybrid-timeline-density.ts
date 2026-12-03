export const HYBRID_TIMELINE_TOTAL_ITEM_THRESHOLD = 120
export const HYBRID_TIMELINE_TRACK_ITEM_THRESHOLD = 24

export const HYBRID_TIMELINE_FRAME_BUDGET_MS = 1000 / 60
export const HYBRID_TIMELINE_MAIN_THREAD_BUDGET_MS = 8

export function shouldUseHybridTimelineRenderer({
  totalItemCount,
  trackItemCount,
}: {
  totalItemCount: number
  trackItemCount: number
}): boolean {
  return (
    totalItemCount >= HYBRID_TIMELINE_TOTAL_ITEM_THRESHOLD ||
    trackItemCount >= HYBRID_TIMELINE_TRACK_ITEM_THRESHOLD
  )
}
