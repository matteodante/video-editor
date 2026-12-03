import { useSourcePlayerStore } from '@/shared/state/source-player'
import { useSubclipsStore, type Subclip } from '@/studio/subclips'
import { subclipPosters } from '@/studio/subclips/poster'

export function forgetSourceMarks(keys: readonly string[]): void {
  const player = useSourcePlayerStore.getState()
  const doomed = new Set(keys)
  const kept = Object.fromEntries(
    Object.entries(player.marksByKey).filter(([key]) => !doomed.has(key)),
  )
  if (Object.keys(kept).length !== Object.keys(player.marksByKey).length) {
    player.setMarksByKey(kept)
  }
}

type RemovalListener = () => void
const removalListeners = new Set<RemovalListener>()

export function onSubclipsRemoved(listener: RemovalListener): () => void {
  removalListeners.add(listener)
  return () => removalListeners.delete(listener)
}

export function removeSubclipsOfMedia(mediaIds: readonly string[]): Subclip[] {
  const removed = mediaIds.flatMap((id) => useSubclipsStore.getState().removeForMedia(id))
  for (const subclip of removed) subclipPosters.release(subclip.id)
  forgetSourceMarks([...mediaIds, ...removed.map((subclip) => subclip.id)])
  if (removed.length > 0) for (const listener of removalListeners) listener()
  return removed
}
