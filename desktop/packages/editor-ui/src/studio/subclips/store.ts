import { create } from 'zustand'
import type { Subclip } from './model'
import { getRangeError, parseStoredSubclip } from './validate'

export interface CreateSubclipInput {
  mediaId: string
  name: string
  startFrame: number
  endFrame: number
  sourceFps: number
  parentFrameCount?: number
}

interface SubclipsState {
  subclips: Subclip[]
}

interface SubclipsActions {
  create: (input: CreateSubclipInput) => Subclip
  rename: (id: string, name: string) => boolean
  remove: (ids: readonly string[]) => number
  removeForMedia: (mediaId: string) => Subclip[]
  setSubclips: (records: readonly unknown[]) => void
  reset: () => void
}

export const useSubclipsStore = create<SubclipsState & SubclipsActions>()((set, get) => ({
  subclips: [],

  create: (input) => {
    const name = input.name.trim()
    if (name === '') throw new RangeError('A subclip needs a name')
    const error = getRangeError(input.startFrame, input.endFrame, input.parentFrameCount)
    if (error) throw new RangeError(error)
    const subclip: Subclip = {
      id: crypto.randomUUID(),
      mediaId: input.mediaId,
      name,
      startFrame: input.startFrame,
      endFrame: input.endFrame,
      sourceFps: input.sourceFps,
      createdAt: Date.now(),
    }
    set((state) => ({ subclips: [...state.subclips, subclip] }))
    return subclip
  },

  rename: (id, name) => {
    const next = name.trim()
    if (next === '' || !get().subclips.some((subclip) => subclip.id === id)) return false
    set((state) => ({
      subclips: state.subclips.map((subclip) =>
        subclip.id === id ? { ...subclip, name: next } : subclip,
      ),
    }))
    return true
  },

  remove: (ids) => {
    const doomed = new Set(ids)
    const before = get().subclips.length
    set((state) => ({ subclips: state.subclips.filter((subclip) => !doomed.has(subclip.id)) }))
    return before - get().subclips.length
  },

  removeForMedia: (mediaId) => {
    const removed = get().subclips.filter((subclip) => subclip.mediaId === mediaId)
    if (removed.length > 0) {
      set((state) => ({
        subclips: state.subclips.filter((subclip) => subclip.mediaId !== mediaId),
      }))
    }
    return removed
  },

  setSubclips: (records) => {
    const seen = new Set<string>()
    const subclips: Subclip[] = []
    for (const record of records) {
      const subclip = parseStoredSubclip(record)
      if (!subclip || seen.has(subclip.id)) continue
      seen.add(subclip.id)
      subclips.push(subclip)
    }
    set({ subclips })
  },

  reset: () => set({ subclips: [] }),
}))

export function getSubclipsForMedia(mediaId: string): Subclip[] {
  return useSubclipsStore.getState().subclips.filter((subclip) => subclip.mediaId === mediaId)
}

export function countSubclipsForMedia(mediaIds: readonly string[]): number {
  const ids = new Set(mediaIds)
  return useSubclipsStore.getState().subclips.filter((subclip) => ids.has(subclip.mediaId)).length
}
