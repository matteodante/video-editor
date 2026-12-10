import { create } from 'zustand'
import { useItemsStore } from './items-store'
import { cutSourceRanges, type SourceRangeCutResult } from './actions/item-edit-actions'
import {
  normalizeRanges,
  subtractRanges,
  totalRangeSeconds,
  unionRanges,
  type SourceRange,
} from '../utils/source-range-intervals'
import { isTranscriptableItem } from '../utils/transcript-edit-model'

export type RangesByMediaId = Record<string, SourceRange[]>

interface TranscriptIgnoreState {
  ranges: RangesByMediaId
  ignore: (rangesByMediaId: RangesByMediaId) => void
  restore: (rangesByMediaId: RangesByMediaId) => void
  clear: () => void
  /** Cuts the marked ranges from every clip of their media; marks stay when the cut is refused or stops. */
  commit: () => Promise<SourceRangeCutResult | null>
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

export const useTranscriptIgnoreStore = create<TranscriptIgnoreState>((set, get) => ({
  ranges: {},

  ignore: (rangesByMediaId) => set((state) => ({ ranges: mergeIn(state.ranges, rangesByMediaId) })),

  restore: (rangesByMediaId) =>
    set((state) => ({ ranges: subtractFrom(state.ranges, rangesByMediaId) })),

  clear: () => set({ ranges: {} }),

  commit: async () => {
    const { ranges } = get()
    const mediaIds = Object.keys(ranges)
    if (mediaIds.length === 0) return null

    const targetMediaIds = new Set(mediaIds)
    const itemIds = useItemsStore
      .getState()
      .items.filter((item) => isTranscriptableItem(item) && targetMediaIds.has(item.mediaId))
      .map((item) => item.id)

    if (itemIds.length === 0) {
      set({ ranges: {} })
      return null
    }

    const rangesByMediaId: RangesByMediaId = {}
    for (const mediaId of mediaIds) {
      rangesByMediaId[mediaId] = normalizeRanges(ranges[mediaId] ?? [])
    }

    const result = await cutSourceRanges(itemIds, rangesByMediaId, 'REMOVE_TRANSCRIPT_SELECTION')
    if (result.refusals.length === 0 && result.error === null) set({ ranges: {} })
    return result
  },
}))

export function countIgnoredSpans(ranges: RangesByMediaId): number {
  return Object.values(ranges).reduce((sum, list) => sum + list.length, 0)
}

export function totalIgnoredSeconds(ranges: RangesByMediaId): number {
  return Object.values(ranges).reduce((sum, list) => sum + totalRangeSeconds(list), 0)
}
