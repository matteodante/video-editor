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
    window.addEventListener('beforeunload', storePendingDrafts)
    return () => {
      unsubscribe()
      window.removeEventListener('beforeunload', storePendingDrafts)
    }
  }, [])
}
