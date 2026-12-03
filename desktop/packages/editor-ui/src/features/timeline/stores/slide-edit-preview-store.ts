import { withPreviewDefaults } from './edit-preview-defaults'
import { createEditPreviewStore } from './edit-preview-store-factory'

interface SlideEditPreviewState {
  itemId: string | null
  trackId: string | null
  leftNeighborId: string | null
  rightNeighborId: string | null
  slideDelta: number
  minDelta: number
  maxDelta: number
}

interface SlideEditPreviewActions {
  setPreview: (params: {
    itemId: string
    trackId: string
    leftNeighborId: string | null
    rightNeighborId: string | null
    slideDelta: number
    minDelta?: number
    maxDelta?: number
  }) => void
  setSlideDelta: (slideDelta: number) => void
  setSlideRange: (minDelta: number, maxDelta: number) => void
  clearPreview: () => void
}

const createInitialState = (): SlideEditPreviewState => ({
  itemId: null,
  trackId: null,
  leftNeighborId: null,
  rightNeighborId: null,
  slideDelta: 0,
  minDelta: 0,
  maxDelta: 0,
})

export const useSlideEditPreviewStore = createEditPreviewStore<
  SlideEditPreviewState,
  Parameters<SlideEditPreviewActions['setPreview']>[0],
  Pick<SlideEditPreviewActions, 'setSlideDelta' | 'setSlideRange'>
>({
  initialState: createInitialState,
  normalizePreview: (params) => withPreviewDefaults(params, { minDelta: 0, maxDelta: 0 }),
  createActions: (set) => ({
    setSlideDelta: (slideDelta) =>
      set((state) => (state.slideDelta === slideDelta ? state : { slideDelta })),
    setSlideRange: (minDelta, maxDelta) =>
      set((state) =>
        state.minDelta === minDelta && state.maxDelta === maxDelta
          ? state
          : { minDelta, maxDelta },
      ),
  }),
})
