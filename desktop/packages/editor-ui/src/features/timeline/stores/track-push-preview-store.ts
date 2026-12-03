import { createEditPreviewStore } from './edit-preview-store-factory'

interface TrackPushPreviewState {
  anchorItemId: string | null
  trackId: string | null
  shiftedItemIds: Set<string>
  delta: number
}

interface TrackPushPreviewActions {
  setPreview: (params: {
    anchorItemId: string
    trackId: string
    shiftedItemIds: Set<string>
    delta: number
  }) => void
  setDelta: (delta: number) => void
  clearPreview: () => void
}

const createInitialState = (): TrackPushPreviewState => ({
  anchorItemId: null,
  trackId: null,
  shiftedItemIds: new Set<string>(),
  delta: 0,
})

export const useTrackPushPreviewStore = createEditPreviewStore<
  TrackPushPreviewState,
  Parameters<TrackPushPreviewActions['setPreview']>[0],
  Pick<TrackPushPreviewActions, 'setDelta'>
>({
  initialState: createInitialState,
  createActions: (set) => ({
    setDelta: (delta) => set((state) => (state.delta === delta ? state : { delta })),
  }),
})
