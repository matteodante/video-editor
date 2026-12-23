import { useEffect } from 'react'
import { useSelectionStore } from '@/shared/state/selection'
import { storePendingDrafts } from '@/shared/ui/property-controls'

/** Stores what is being typed before another clip is selected or the page goes away. */
export function useStorePendingDrafts(): void {
  useEffect(() => {
    const unsubscribe = useSelectionStore.subscribe((state, previous) => {
      if (state.selectedItemIds !== previous.selectedItemIds) storePendingDrafts()
    })
    window.addEventListener('beforeunload', storePendingDrafts)
    return () => {
      unsubscribe()
      window.removeEventListener('beforeunload', storePendingDrafts)
    }
  }, [])
}
