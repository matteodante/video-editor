import { withPreviewDefaults } from './edit-preview-defaults'
import { createEditPreviewStore } from './edit-preview-store-factory'

interface RollingEditPreviewState {
  trimmedItemId: string | null
  neighborItemId: string | null
  handle: 'start' | 'end' | null
  neighborDelta: number
  constrained: boolean
}

interface RollingEditPreviewActions {
  setPreview: (params: {
    trimmedItemId: string
    neighborItemId: string
    handle: 'start' | 'end'
    neighborDelta: number
    constrained?: boolean
  }) => void
  setNeighborDelta: (neighborDelta: number, constrained?: boolean) => void
  clearPreview: () => void
}

const createInitialState = (): RollingEditPreviewState => ({
  trimmedItemId: null,
  neighborItemId: null,
  handle: null,
  neighborDelta: 0,
  constrained: false,
})

export const useRollingEditPreviewStore = createEditPreviewStore<
  RollingEditPreviewState,
  Parameters<RollingEditPreviewActions['setPreview']>[0],
  Pick<RollingEditPreviewActions, 'setNeighborDelta'>
>({
  initialState: createInitialState,
  normalizePreview: (params) => withPreviewDefaults(params, { constrained: false }),
  createActions: (set) => ({
    setNeighborDelta: (neighborDelta, constrained) =>
      set((state) => {
        const nextConstrained = constrained ?? false
        return state.neighborDelta === neighborDelta && state.constrained === nextConstrained
          ? state
          : { neighborDelta, constrained: nextConstrained }
      }),
  }),
})
