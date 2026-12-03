import { createEditPreviewStore } from './edit-preview-store-factory'

interface SlipEditPreviewState {
  itemId: string | null
  trackId: string | null
  slipDelta: number
}

interface SlipEditPreviewActions {
  setPreview: (params: { itemId: string; trackId: string; slipDelta: number }) => void
  setSlipDelta: (slipDelta: number) => void
  clearPreview: () => void
}

const createInitialState = (): SlipEditPreviewState => ({
  itemId: null,
  trackId: null,
  slipDelta: 0,
})

export const useSlipEditPreviewStore = createEditPreviewStore<
  SlipEditPreviewState,
  Parameters<SlipEditPreviewActions['setPreview']>[0],
  Pick<SlipEditPreviewActions, 'setSlipDelta'>
>({
  initialState: createInitialState,
  createActions: (set) => ({
    setSlipDelta: (slipDelta) =>
      set((state) => (state.slipDelta === slipDelta ? state : { slipDelta })),
  }),
})
