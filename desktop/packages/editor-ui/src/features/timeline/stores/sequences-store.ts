import { create } from 'zustand'

export interface SequenceViewState {
  currentFrame: number
  zoomLevel: number
  scrollPosition: number
  selectedItemIds: string[]
}

interface SequencesState {
  topLevelSequenceIds: string[]
  sequenceViewById: Record<string, SequenceViewState>
}

interface SequencesActions {
  setTopLevelSequenceIds: (ids: string[]) => void
  addTopLevelSequence: (id: string) => void
  removeTopLevelSequence: (id: string) => void
  reorderTopLevelSequences: (fromIndex: number, toIndex: number) => void
  isTopLevelSequence: (id: string) => boolean
  pruneToValidSequenceIds: (validIds: Iterable<string>) => void

  saveSequenceView: (id: string, view: SequenceViewState) => void
  getSequenceView: (id: string) => SequenceViewState | undefined
  removeSequenceView: (id: string) => void

  reset: () => void
}

function dedupe(ids: string[]): string[] {
  return [...new Set(ids)]
}

export const useSequencesStore = create<SequencesState & SequencesActions>()((set, get) => ({
  topLevelSequenceIds: [],
  sequenceViewById: {},

  setTopLevelSequenceIds: (ids) => set({ topLevelSequenceIds: dedupe(ids) }),

  addTopLevelSequence: (id) =>
    set((state) =>
      state.topLevelSequenceIds.includes(id)
        ? state
        : { topLevelSequenceIds: [...state.topLevelSequenceIds, id] },
    ),

  removeTopLevelSequence: (id) =>
    set((state) => {
      if (!state.topLevelSequenceIds.includes(id)) return state
      const { [id]: _removed, ...restViews } = state.sequenceViewById
      return {
        topLevelSequenceIds: state.topLevelSequenceIds.filter((existing) => existing !== id),
        sequenceViewById: restViews,
      }
    }),

  reorderTopLevelSequences: (fromIndex, toIndex) =>
    set((state) => {
      const ids = state.topLevelSequenceIds
      if (
        fromIndex < 0 ||
        fromIndex >= ids.length ||
        toIndex < 0 ||
        toIndex >= ids.length ||
        fromIndex === toIndex
      ) {
        return state
      }
      const next = [...ids]
      const [moved] = next.splice(fromIndex, 1)
      next.splice(toIndex, 0, moved!)
      return { topLevelSequenceIds: next }
    }),

  isTopLevelSequence: (id) => get().topLevelSequenceIds.includes(id),

  pruneToValidSequenceIds: (validIds) =>
    set((state) => {
      const valid = new Set(validIds)
      const nextIds = state.topLevelSequenceIds.filter((id) => valid.has(id))
      if (nextIds.length === state.topLevelSequenceIds.length) {
        const nextViews = pruneViews(state.sequenceViewById, valid)
        return nextViews === state.sequenceViewById ? state : { sequenceViewById: nextViews }
      }
      return {
        topLevelSequenceIds: nextIds,
        sequenceViewById: pruneViews(state.sequenceViewById, valid),
      }
    }),

  saveSequenceView: (id, view) =>
    set((state) => ({ sequenceViewById: { ...state.sequenceViewById, [id]: view } })),

  getSequenceView: (id) => get().sequenceViewById[id],

  removeSequenceView: (id) =>
    set((state) => {
      if (!(id in state.sequenceViewById)) return state
      const { [id]: _removed, ...rest } = state.sequenceViewById
      return { sequenceViewById: rest }
    }),

  reset: () => set({ topLevelSequenceIds: [], sequenceViewById: {} }),
}))

function pruneViews(
  views: Record<string, SequenceViewState>,
  valid: Set<string>,
): Record<string, SequenceViewState> {
  const entries = Object.entries(views).filter(([id]) => valid.has(id))
  if (entries.length === Object.keys(views).length) return views
  return Object.fromEntries(entries)
}
