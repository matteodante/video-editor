import { create } from 'zustand'
import type { ShotColorMatchFrame } from '../utils/shot-color-match'

const DEFAULT_PROJECT_KEY = '__default__'

function normalizeProjectKey(projectId: string | null | undefined): string {
  return projectId && projectId.length > 0 ? projectId : DEFAULT_PROJECT_KEY
}

export interface ColorMatchReferenceStoreState {
  readonly referenceFramesByProject: Readonly<Record<string, ShotColorMatchFrame | null>>
  setReferenceFrame(projectId: string | null | undefined, frame: ShotColorMatchFrame | null): void
  getReferenceFrame(projectId: string | null | undefined): ShotColorMatchFrame | null
  clearReferenceFrame(projectId: string | null | undefined): void
}

export const useColorMatchReferenceStore = create<ColorMatchReferenceStoreState>((set, get) => ({
  referenceFramesByProject: {},

  setReferenceFrame: (projectId, frame) => {
    const key = normalizeProjectKey(projectId)
    set((state) => ({
      referenceFramesByProject: {
        ...state.referenceFramesByProject,
        [key]: frame,
      },
    }))
  },

  getReferenceFrame: (projectId) => {
    const key = normalizeProjectKey(projectId)
    return get().referenceFramesByProject[key] ?? null
  },

  clearReferenceFrame: (projectId) => {
    const key = normalizeProjectKey(projectId)
    set((state) => {
      if (!(key in state.referenceFramesByProject)) return state
      const next = { ...state.referenceFramesByProject }
      delete next[key]
      return { referenceFramesByProject: next }
    })
  },
}))
