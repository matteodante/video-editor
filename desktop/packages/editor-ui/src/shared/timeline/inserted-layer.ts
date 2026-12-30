import { useSelectionStore } from '@/shared/state/selection'
import type { AdjustmentItem, ShapeItem, TextItem } from '@/types/timeline'

type Layer = Pick<AdjustmentItem | ShapeItem | TextItem, 'id' | 'trackId' | 'type' | 'from' | 'durationInFrames'>

let insertion: { selection: string[]; layer: Layer & { titleFocus: { current: string | null } } } | undefined

export function selectInsertedLayer({ id, trackId, type, from, durationInFrames }: Layer) {
  const { setActiveTrack, selectItems } = useSelectionStore.getState()
  setActiveTrack(trackId)
  const selection = [id]
  const titleFocus = { current: type === 'text' ? id : null }
  insertion = { selection, layer: { id, trackId, type, from, durationInFrames, titleFocus } }
  selectItems(selection)
}

export function useInsertedLayer() {
  return useSelectionStore((state) =>
    insertion?.selection === state.selectedItemIds ? insertion.layer : undefined,
  )
}
