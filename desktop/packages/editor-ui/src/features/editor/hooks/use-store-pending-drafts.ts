import { usePlaybackStore } from '@/shared/state/playback'
import { cancelActivePropertyDrag, onPropertyDragCancelled } from '@/shared/ui/property-controls/use-property-drag'
import { useGizmoStore } from '@/features/editor/deps/preview'
import { useEffect } from 'react'
import { useSelectionStore } from '@/shared/state/selection'
import { changeEditedTarget, storePendingDrafts } from '@/shared/ui/property-controls'

type Selection = ReturnType<typeof useSelectionStore.getState>

function isSameTarget(a: Selection, b: Selection): boolean {
  return (
    a.selectedTrackId === b.selectedTrackId &&
    a.selectedTransitionId === b.selectedTransitionId &&
    a.selectedMarkerId === b.selectedMarkerId &&
    (a.selectedItemIds === b.selectedItemIds || a.selectedItemIds.join() === b.selectedItemIds.join())
  )
}

/** Stores what is being typed before something else is selected or the page goes away. */
export function useStorePendingDrafts(): void {
  useEffect(() => {
    const unsubscribe = useSelectionStore.subscribe((state, previous) => {
      if (!isSameTarget(state, previous)) changeEditedTarget()
    })
    const unsubscribeFrame = usePlaybackStore.subscribe((state, previous) => {
      // A seek changes the target key. Continuous playback still allows mixing.
      if (state.currentFrame !== previous.currentFrame && !(state.isPlaying && previous.isPlaying)) {
        cancelActivePropertyDrag()
      }
    })
    const unsubscribeDrag = onPropertyDragCancelled(() => useGizmoStore.getState().clearPreview())
    window.addEventListener('beforeunload', storePendingDrafts)
    return () => {
      unsubscribeFrame()
      unsubscribeDrag()
      unsubscribe()
      window.removeEventListener('beforeunload', storePendingDrafts)
    }
  }, [])
}
