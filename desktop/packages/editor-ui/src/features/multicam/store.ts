import { create } from 'zustand'
import { layoutForAngleCount, upsertMulticamCut } from './grid-layout'
import type {
  MulticamAngle,
  MulticamAudioMode,
  MulticamCut,
  MulticamGridLayout,
  MulticamSequence,
  MulticamSyncMethod,
  MulticamSyncResult,
} from './types'

export interface MulticamStoreState {
  activeItemId: string | null
  sequence: MulticamSequence | null
  layout: MulticamGridLayout
  isMonitorOpen: boolean
  isSyncDialogOpen: boolean
  syncMethod: MulticamSyncMethod
  isSyncing: boolean
  lastSyncResult: MulticamSyncResult | null
  syncError: string | null
  liveCutArmed: boolean

  openSyncDialog: (initialMethod?: MulticamSyncMethod) => void
  closeSyncDialog: () => void
  setSyncMethod: (method: MulticamSyncMethod) => void
  setSyncing: (syncing: boolean) => void
  setSyncResult: (result: MulticamSyncResult | null, error?: string | null) => void

  openMonitor: (itemId: string, sequence: MulticamSequence) => void
  closeMonitor: () => void
  setLayout: (layout: MulticamGridLayout) => void
  setLiveCutArmed: (armed: boolean) => void
  setAudioMode: (mode: MulticamAudioMode) => void
  recordCutLocal: (timelineFrame: number, angleIndex: number) => void
  rollCutLocal: (cutIndex: number, newTimelineFrame: number) => void
  setCuts: (cuts: MulticamCut[]) => void
  updateAngles: (angles: MulticamAngle[]) => void
  reset: () => void
}

const initialState = {
  activeItemId: null as string | null,
  sequence: null as MulticamSequence | null,
  layout: '2x2' as MulticamGridLayout,
  isMonitorOpen: false,
  isSyncDialogOpen: false,
  syncMethod: 'audio' as MulticamSyncMethod,
  isSyncing: false,
  lastSyncResult: null as MulticamSyncResult | null,
  syncError: null as string | null,
  liveCutArmed: true,
}

export const useMulticamStore = create<MulticamStoreState>((set) => ({
  ...initialState,

  openSyncDialog: (initialMethod) =>
    set((state) => ({
      isSyncDialogOpen: true,
      syncMethod: initialMethod ?? state.syncMethod,
      syncError: null,
    })),

  closeSyncDialog: () => set({ isSyncDialogOpen: false, isSyncing: false }),

  setSyncMethod: (syncMethod) => set({ syncMethod, syncError: null }),

  setSyncing: (isSyncing) => set({ isSyncing }),

  setSyncResult: (lastSyncResult, syncError = null) =>
    set({ lastSyncResult, syncError, isSyncing: false }),

  openMonitor: (activeItemId, sequence) =>
    set({
      activeItemId,
      sequence,
      layout: layoutForAngleCount(sequence.angles.length),
      isMonitorOpen: true,
    }),

  closeMonitor: () => set({ isMonitorOpen: false }),

  setLayout: (layout) => set({ layout }),

  setLiveCutArmed: (liveCutArmed) => set({ liveCutArmed }),

  setAudioMode: (audioMode) =>
    set((state) =>
      state.sequence ? { sequence: { ...state.sequence, audioMode } } : state,
    ),

  recordCutLocal: (timelineFrame, angleIndex) =>
    set((state) => {
      if (!state.sequence) return state
      if (angleIndex < 0 || angleIndex >= state.sequence.angles.length) return state
      return {
        sequence: {
          ...state.sequence,
          cuts: upsertMulticamCut(state.sequence.cuts, timelineFrame, angleIndex),
        },
      }
    }),

  rollCutLocal: (cutIndex, newTimelineFrame) =>
    set((state) => {
      if (!state.sequence) return state
      if (cutIndex < 0 || cutIndex >= state.sequence.cuts.length) return state
      const cuts = state.sequence.cuts.map((cut, index) =>
        index === cutIndex ? { ...cut, timelineFrame: newTimelineFrame } : cut,
      )
      return { sequence: { ...state.sequence, cuts } }
    }),

  setCuts: (cuts) =>
    set((state) =>
      state.sequence ? { sequence: { ...state.sequence, cuts } } : state,
    ),

  updateAngles: (angles) =>
    set((state) =>
      state.sequence
        ? {
            sequence: { ...state.sequence, angles },
            layout: layoutForAngleCount(angles.length),
          }
        : state,
    ),

  reset: () => set({ ...initialState }),
}))
