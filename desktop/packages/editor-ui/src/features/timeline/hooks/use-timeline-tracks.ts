import { useCallback } from 'react'
import type { TimelineTrack } from '@/types/timeline'
import { useItemsStore } from '../stores/items-store'
import { setTracks } from '../stores/actions'
import { getTrackKind } from '@/features/timeline/utils/classic-tracks'
import { isTrackSyncLockActive } from '../utils/track-sync-lock'
import { getRemovableTrackIds } from '../utils/track-removal'
import { emitUiSound } from '@/shared/ui/ui-sound'

function clampTrackVolume(volume: number): number {
  return Math.max(-60, Math.min(12, Math.round(volume * 10) / 10))
}

export function useTimelineTracks() {
  const tracks = useItemsStore((s) => s.tracks)

  const addTrack = useCallback(
    (track: TimelineTrack) => {
      const currentTracks = useItemsStore.getState().tracks
      const minOrder =
        currentTracks.length > 0 ? Math.min(...currentTracks.map((t) => t.order ?? 0)) : 0
      const trackWithOrder = { ...track, order: minOrder - 1 }
      setTracks([trackWithOrder, ...currentTracks])
    },
    []
  )

  const removeTracks = useCallback(
    (ids: string[]) => {
      const currentTracks = useItemsStore.getState().tracks
      const idsSet = new Set(getRemovableTrackIds(currentTracks, ids))
      if (!idsSet.size) return
      setTracks(currentTracks.filter((track) => !idsSet.has(track.id)))
    },
    []
  )

  const removeTrack = useCallback((id: string) => removeTracks([id]), [removeTracks])

  const insertTrack = useCallback(
    (track: TimelineTrack, beforeTrackId: string | null = null) => {
      const currentTracks = useItemsStore.getState().tracks

      if (!beforeTrackId) {
        const minOrder =
          currentTracks.length > 0 ? Math.min(...currentTracks.map((t) => t.order ?? 0)) : 0
        const trackWithOrder = { ...track, order: minOrder - 1 }
        setTracks([trackWithOrder, ...currentTracks])
        return
      }

      const targetIndex = currentTracks.findIndex((t) => t.id === beforeTrackId)
      if (targetIndex === -1) {
        const minOrder =
          currentTracks.length > 0 ? Math.min(...currentTracks.map((t) => t.order ?? 0)) : 0
        const trackWithOrder = { ...track, order: minOrder - 1 }
        setTracks([trackWithOrder, ...currentTracks])
        return
      }

      const targetOrder = currentTracks[targetIndex]!.order ?? targetIndex
      const prevOrder =
        targetIndex > 0
          ? (currentTracks[targetIndex - 1]!.order ?? targetIndex - 1)
          : targetOrder - 2

      const newOrder = (prevOrder + targetOrder) / 2
      const trackWithOrder = { ...track, order: newOrder }

      const newTracks = [...currentTracks]
      newTracks.splice(targetIndex, 0, trackWithOrder)
      setTracks(newTracks)
    },
    []
  )

  const updateTrack = useCallback(
    (id: string, updates: Partial<TimelineTrack>) => {
      const currentTracks = useItemsStore.getState().tracks
      setTracks(currentTracks.map((track) => (track.id === id ? { ...track, ...updates } : track)))
    },
    []
  )

  const reorderTracks = useCallback(
    (trackIds: string[]) => {
      const currentTracks = useItemsStore.getState().tracks
      // A stale drag must never turn a reorder into a destructive replacement.
      if (trackIds.length !== currentTracks.length || new Set(trackIds).size !== trackIds.length) return
      const reordered = trackIds
        .map((id) => currentTracks.find((t) => t.id === id))
        .filter((t): t is TimelineTrack => t !== undefined)
      if (reordered.length === currentTracks.length) setTracks(reordered)
    },
    []
  )

  const updateExistingTrack = useCallback(
    (id: string, getUpdates: (track: TimelineTrack) => Partial<TimelineTrack>) => {
      const track = useItemsStore.getState().tracks.find((t) => t.id === id)
      if (!track) return
      updateTrack(id, getUpdates(track))
    },
    [updateTrack],
  )

  const toggleTrackLock = useCallback(
    (id: string) => {
      updateExistingTrack(id, (track) => {
        emitUiSound(track.locked ? 'toggleOff' : 'toggleOn')
        return { locked: !track.locked }
      })
    },
    [updateExistingTrack],
  )

  const toggleTrackSyncLock = useCallback(
    (id: string) => {
      updateExistingTrack(id, (track) => {
        const next = !isTrackSyncLockActive(track)
        emitUiSound(next ? 'toggleOn' : 'toggleOff')
        return { syncLock: next }
      })
    },
    [updateExistingTrack],
  )

  const toggleTrackVisibility = useCallback(
    (id: string) => {
      updateExistingTrack(id, (track) => {
        const nextVisible = track.visible === false ? true : false
        emitUiSound(nextVisible ? 'toggleOn' : 'toggleOff')
        return { visible: nextVisible }
      })
    },
    [updateExistingTrack],
  )

  const toggleTrackMute = useCallback(
    (id: string) => {
      updateExistingTrack(id, (track) => {
        emitUiSound(track.muted ? 'toggleOn' : 'toggleOff')
        return { muted: !track.muted }
      })
    },
    [updateExistingTrack],
  )

  const toggleTrackDisabled = useCallback(
    (id: string) => {
      updateExistingTrack(id, (track) => {
        const kind = getTrackKind(track)
        if (kind === 'video') {
          const nextVisible = track.visible === false ? true : false
          emitUiSound(nextVisible ? 'toggleOn' : 'toggleOff')
          return { visible: nextVisible }
        }
        if (kind === 'audio') {
          emitUiSound(track.muted ? 'toggleOn' : 'toggleOff')
          return { muted: !track.muted }
        }

        const isDisabled = track.visible === false || track.muted
        emitUiSound(isDisabled ? 'toggleOn' : 'toggleOff')
        return {
          visible: isDisabled,
          muted: !isDisabled,
        }
      })
    },
    [updateExistingTrack],
  )

  const toggleTrackSolo = useCallback(
    (id: string) => {
      const currentTracks = useItemsStore.getState().tracks
      const targetTrack = currentTracks.find((t) => t.id === id)
      if (!targetTrack) return

      emitUiSound(targetTrack.solo ? 'toggleOff' : 'toggleOn')
      updateTrack(id, { solo: !targetTrack.solo })
    },
    [updateTrack],
  )

  const setTrackVolume = useCallback(
    (id: string, volume: number) => {
      updateTrack(id, { volume: clampTrackVolume(volume) })
    },
    [updateTrack],
  )

  return {
    tracks,
    addTrack,
    removeTrack,
    removeTracks,
    insertTrack,
    updateTrack,
    reorderTracks,
    toggleTrackDisabled,
    toggleTrackLock,
    toggleTrackSyncLock,
    toggleTrackVisibility,
    toggleTrackMute,
    toggleTrackSolo,
    setTrackVolume,
  }
}
