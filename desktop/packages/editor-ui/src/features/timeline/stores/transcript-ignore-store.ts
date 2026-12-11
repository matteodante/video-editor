import { create } from 'zustand'
import { useItemsStore } from './items-store'
import { useTimelineSettingsStore } from './timeline-settings-store'
import { cutSourceRanges, type SourceRangeCutResult } from './actions/item-edit-actions'
import { getItemSourceSpanSeconds } from '../utils/media-item-frames'
import {
  normalizeRanges,
  subtractRanges,
  totalRangeSeconds,
  unionRanges,
  type SourceRange,
} from '../utils/source-range-intervals'
import { isTranscriptableItem, type TranscriptableItem } from '../utils/transcript-edit-model'

export type RangesByMediaId = Record<string, SourceRange[]>

interface TranscriptIgnoreState {
  ranges: RangesByMediaId
  ignore: (rangesByMediaId: RangesByMediaId) => void
  restore: (rangesByMediaId: RangesByMediaId) => void
  clearMedia: (mediaId: string) => void
  clear: () => void
  /**
   * Cuts the marked ranges from `targetItemIds` (when given) or every clip of their media;
   * marks stay when the cut is refused or fails.
   */
  commit: (targetItemIds?: readonly string[]) => Promise<SourceRangeCutResult | null>
}

function mergeIn(base: RangesByMediaId, add: RangesByMediaId): RangesByMediaId {
  const next: RangesByMediaId = { ...base }
  for (const [mediaId, ranges] of Object.entries(add)) {
    next[mediaId] = unionRanges(next[mediaId] ?? [], ranges)
  }
  return next
}

function subtractFrom(base: RangesByMediaId, remove: RangesByMediaId): RangesByMediaId {
  const next: RangesByMediaId = { ...base }
  for (const [mediaId, ranges] of Object.entries(remove)) {
    const remaining = subtractRanges(next[mediaId] ?? [], ranges)
    if (remaining.length === 0) delete next[mediaId]
    else next[mediaId] = remaining
  }
  return next
}

/** Clips `ranges` to the source spans actually played by `items`. */
export function clipRangesToItems(
  ranges: RangesByMediaId,
  items: readonly TranscriptableItem[],
  fps: number,
): RangesByMediaId {
  const spansByMedia = new Map<string, SourceRange[]>()
  for (const item of items) {
    const span = getItemSourceSpanSeconds(item, fps)
    if (!span) continue
    const list = spansByMedia.get(item.mediaId) ?? []
    list.push(span)
    spansByMedia.set(item.mediaId, list)
  }
  const clipped: RangesByMediaId = {}
  for (const [mediaId, spans] of spansByMedia) {
    const marked = normalizeRanges(ranges[mediaId] ?? [])
    if (marked.length === 0) continue
    const mergedSpans = normalizeRanges(spans)
    const hits: SourceRange[] = []
    for (const range of marked) {
      for (const span of mergedSpans) {
        const start = Math.max(range.start, span.start)
        const end = Math.min(range.end, span.end)
        if (end > start) hits.push({ start, end })
      }
    }
    const normalizedHits = normalizeRanges(hits)
    if (normalizedHits.length > 0) clipped[mediaId] = normalizedHits
  }
  return clipped
}

export const useTranscriptIgnoreStore = create<TranscriptIgnoreState>((set, get) => ({
  ranges: {},

  ignore: (rangesByMediaId) => set((state) => ({ ranges: mergeIn(state.ranges, rangesByMediaId) })),

  restore: (rangesByMediaId) =>
    set((state) => ({ ranges: subtractFrom(state.ranges, rangesByMediaId) })),

  clearMedia: (mediaId) =>
    set((state) => {
      if (!(mediaId in state.ranges)) return state
      const next = { ...state.ranges }
      delete next[mediaId]
      return { ranges: next }
    }),

  clear: () => set({ ranges: {} }),

  commit: async (targetItemIds) => {
    const { ranges } = get()
    const mediaIds = Object.keys(ranges)
    if (mediaIds.length === 0) return null

    const targetMediaIds = new Set(mediaIds)
    const allowedItemIds = targetItemIds ? new Set(targetItemIds) : null
    const targetItems = useItemsStore
      .getState()
      .items.filter(
        (item): item is TranscriptableItem =>
          isTranscriptableItem(item) &&
          targetMediaIds.has(item.mediaId) &&
          (allowedItemIds === null || allowedItemIds.has(item.id)),
      )
    const itemIds = targetItems.map((item) => item.id)

    if (itemIds.length === 0) {
      if (allowedItemIds === null) set({ ranges: {} })
      return null
    }

    const fps = useTimelineSettingsStore.getState().fps
    const rangesByMediaId: RangesByMediaId =
      allowedItemIds === null
        ? Object.fromEntries(mediaIds.map((mediaId) => [mediaId, normalizeRanges(ranges[mediaId] ?? [])]))
        : clipRangesToItems(ranges, targetItems, fps)

    if (Object.keys(rangesByMediaId).length === 0) return null

    const result = await cutSourceRanges(itemIds, rangesByMediaId, 'REMOVE_TRANSCRIPT_SELECTION')
    if (result.refusals.length === 0 && result.error === null) {
      if (allowedItemIds === null) {
        set({ ranges: {} })
      } else {
        set((state) => ({ ranges: subtractFrom(state.ranges, rangesByMediaId) }))
      }
    }
    return result
  },
}))

export function countIgnoredSpans(ranges: RangesByMediaId): number {
  return Object.values(ranges).reduce((sum, list) => sum + list.length, 0)
}

export function totalIgnoredSeconds(ranges: RangesByMediaId): number {
  return Object.values(ranges).reduce((sum, list) => sum + totalRangeSeconds(list), 0)
}
