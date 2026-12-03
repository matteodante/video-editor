import { useState, useEffect, useRef, useCallback } from 'react'
import type { TimelineTrack } from '@/types/timeline'
import { useItemsStore } from '../stores/items-store'
import { moveItems, moveItemsWithTrackChanges } from '../stores/timeline-actions'
import { useSelectionStore } from '@/shared/state/selection'
import { DRAG_THRESHOLD_PIXELS } from '../constants'
import {
  buildTrackContentCreateTrackMovePlan,
  buildTrackContentMoveUpdates,
  resolveTrackContentDragPlan,
} from '../utils/track-content-drag'

export const trackDragOffsetRef = { current: 0 }

export const trackDragJustDroppedRef = { current: false }

export const trackDropIndexRef = { current: -1 }

interface DragState {
  trackId: string
  startMouseY: number
  currentMouseY: number
  kind: 'video' | 'audio'
  sectionTrackIds: string[]
  draggedTracks: Array<{
    id: string
  }>
}

interface UseTrackDragReturn {
  isDragging: boolean
  dragOffset: number
  dropIndex: number
  handleDragStart: (e: React.MouseEvent) => void
}

export function useTrackDrag(track: TimelineTrack): UseTrackDragReturn {
  const [isDragging, setIsDragging] = useState(false)
  const [dragOffset, setDragOffset] = useState(0)
  const [dropIndex, setDropIndex] = useState(-1)
  const dragStateRef = useRef<DragState | null>(null)

  const tracks = useItemsStore((s) => s.tracks)
  const items = useItemsStore((s) => s.items)

  const selectedTrackIds = useSelectionStore((s) => s.selectedTrackIds)
  const selectTracks = useSelectionStore((s) => s.selectTracks)
  const setDragState = useSelectionStore((s) => s.setDragState)

  const tracksRef = useRef(tracks)
  const itemsRef = useRef(items)
  const selectedTrackIdsRef = useRef(selectedTrackIds)
  const moveItemsRef = useRef(moveItems)
  const moveItemsWithTrackChangesRef = useRef(moveItemsWithTrackChanges)

  useEffect(() => {
    tracksRef.current = tracks
    itemsRef.current = items
    selectedTrackIdsRef.current = selectedTrackIds
    moveItemsRef.current = moveItems
    moveItemsWithTrackChangesRef.current = moveItemsWithTrackChanges
  }, [items, tracks, selectedTrackIds])

  const getCreateNewZoneAtMouseY = useCallback((mouseY: number): 'video' | 'audio' | null => {
    const videoZone = document.querySelector<HTMLElement>('[data-track-header-new-zone="video"]')
    if (videoZone) {
      const rect = videoZone.getBoundingClientRect()
      if (mouseY >= rect.top && mouseY <= rect.bottom) {
        return 'video'
      }
    }

    const audioZone = document.querySelector<HTMLElement>('[data-track-header-new-zone="audio"]')
    if (audioZone) {
      const rect = audioZone.getBoundingClientRect()
      if (mouseY >= rect.top && mouseY <= rect.bottom) {
        return 'audio'
      }
    }

    return null
  }, [])

  const handleDragStart = useCallback(
    (e: React.MouseEvent) => {
      if (e.button !== 0) return
      const target = e.target
      if (
        target instanceof Element &&
        target.closest('button, [role="button"], a, input, textarea, select')
      ) {
        return
      }

      e.stopPropagation()

      if (e.ctrlKey || e.metaKey || e.shiftKey) {
        return
      }

      const currentSelectedIds = selectedTrackIdsRef.current
      const isInSelection = currentSelectedIds.includes(track.id)

      if (!isInSelection) {
        selectTracks([track.id])
      }

      const tracksToDrag = isInSelection ? [...currentSelectedIds] : [track.id]
      const allTracks = tracksRef.current
      const dragPlan = resolveTrackContentDragPlan({
        tracks: allTracks,
        anchorTrackId: track.id,
        selectedTrackIds: tracksToDrag,
      })

      if (!dragPlan) {
        return
      }

      const draggedTracks = dragPlan.draggedTrackIds
        .map((id) => {
          const trackIndex = allTracks.findIndex((t) => t.id === id)
          if (trackIndex === -1) return null
          return { id }
        })
        .filter((t) => t !== null) as Array<{ id: string }>

      dragStateRef.current = {
        trackId: track.id,
        startMouseY: e.clientY,
        currentMouseY: e.clientY,
        kind: dragPlan.kind,
        sectionTrackIds: dragPlan.sectionTrackIds,
        draggedTracks,
      }

      const checkDragThreshold = (e: MouseEvent) => {
        if (!dragStateRef.current) return

        const deltaY = e.clientY - dragStateRef.current.startMouseY

        if (Math.abs(deltaY) > DRAG_THRESHOLD_PIXELS) {
          setIsDragging(true)
          document.body.style.cursor = 'grabbing'
          document.body.style.userSelect = 'none'

          const draggedIds = dragStateRef.current?.draggedTracks.map((t) => t.id) || []
          setDragState({
            isDragging: true,
            draggedItemIds: [],
            draggedTrackIds: draggedIds,
            offset: { x: 0, y: 0 },
          })

          window.removeEventListener('mousemove', checkDragThreshold)
          window.removeEventListener('mouseup', cancelDrag)
        }
      }

      const cancelDrag = () => {
        dragStateRef.current = null
        window.removeEventListener('mousemove', checkDragThreshold)
        window.removeEventListener('mouseup', cancelDrag)
      }

      window.addEventListener('mousemove', checkDragThreshold)
      window.addEventListener('mouseup', cancelDrag)
    },
    [track.id, selectTracks, setDragState],
  )

  useEffect(() => {
    if (!dragStateRef.current || !isDragging) return

    const cleanup = () => {
      setIsDragging(false)
      setDragOffset(0)
      setDropIndex(-1)
      setDragState(null)
      trackDragOffsetRef.current = 0
      trackDropIndexRef.current = -1
      dragStateRef.current = null
      document.body.style.cursor = ''
      document.body.style.userSelect = ''
    }

    const handleMouseMove = (e: MouseEvent) => {
      if (!dragStateRef.current) return

      const deltaY = e.clientY - dragStateRef.current.startMouseY

      setDragOffset(deltaY)

      trackDragOffsetRef.current = deltaY

      const allTracks = tracksRef.current
      const sectionTrackIds = dragStateRef.current.sectionTrackIds
      const visibleTracks = sectionTrackIds
        .map((trackId) => allTracks.find((track) => track.id === trackId))
        .filter((track): track is TimelineTrack => track !== undefined)
      const createNewZone = getCreateNewZoneAtMouseY(e.clientY)

      if (visibleTracks.length > 0 && dragStateRef.current) {
        const sectionStartIndex = allTracks.findIndex((track) => track.id === visibleTracks[0]?.id)
        if (sectionStartIndex !== -1 && createNewZone === dragStateRef.current.kind) {
          const absoluteDropIndex =
            createNewZone === 'video' ? sectionStartIndex : sectionStartIndex + visibleTracks.length
          setDropIndex(absoluteDropIndex)
          trackDropIndexRef.current = absoluteDropIndex
          dragStateRef.current.currentMouseY = e.clientY
          return
        }

        const cumulativeHeights: number[] = [0]
        for (let i = 0; i < visibleTracks.length; i++) {
          const vt = visibleTracks[i]
          const lastHeight = cumulativeHeights[cumulativeHeights.length - 1]
          if (vt && lastHeight !== undefined) {
            cumulativeHeights.push(lastHeight + vt.height)
          }
        }

        const startVisibleIndex = visibleTracks.findIndex(
          (t) => t.id === dragStateRef.current!.trackId,
        )

        if (startVisibleIndex !== -1) {
          const startTrackTop = cumulativeHeights[startVisibleIndex]
          const draggedTrack = visibleTracks[startVisibleIndex]

          if (startTrackTop !== undefined && draggedTrack) {
            const currentCenterY = startTrackTop + draggedTrack.height / 2 + deltaY

            let closestIndex = 0
            let minDistance = Infinity

            for (let i = 0; i <= visibleTracks.length; i++) {
              const gapY = cumulativeHeights[i]
              if (gapY !== undefined) {
                const distance = Math.abs(currentCenterY - gapY)
                if (distance < minDistance) {
                  minDistance = distance
                  closestIndex = i
                }
              }
            }

            const sectionStartIndex = allTracks.findIndex(
              (track) => track.id === visibleTracks[0]?.id,
            )
            const absoluteDropIndex =
              sectionStartIndex === -1 ? -1 : sectionStartIndex + closestIndex

            setDropIndex(absoluteDropIndex)
            trackDropIndexRef.current = absoluteDropIndex
          }
        }
      }

      dragStateRef.current.currentMouseY = e.clientY
    }

    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && isDragging) {
        cleanup()
      }
    }

    const handleMouseUp = () => {
      if (!dragStateRef.current || !isDragging) return

      const dragState = dragStateRef.current
      const allTracks = tracksRef.current
      const visibleTracks = dragState.sectionTrackIds
        .map((trackId) => allTracks.find((track) => track.id === trackId))
        .filter((track): track is TimelineTrack => track !== undefined)
      const createNewZone = getCreateNewZoneAtMouseY(dragState.currentMouseY)

      if (allTracks.length === 0 || visibleTracks.length === 0) {
        cleanup()
        return
      }

      const draggedIds = dragState.draggedTracks.map((t) => t.id)
      const deltaY = dragState.currentMouseY - dragState.startMouseY
      const cumulativeHeights: number[] = [0]
      for (let i = 0; i < visibleTracks.length; i++) {
        const vt = visibleTracks[i]
        const lastHeight = cumulativeHeights[cumulativeHeights.length - 1]
        if (vt && lastHeight !== undefined) {
          cumulativeHeights.push(lastHeight + vt.height)
        }
      }

      const startVisibleIndex = visibleTracks.findIndex((t) => t.id === dragState.trackId)
      if (startVisibleIndex === -1) {
        cleanup()
        return
      }

      const startTrackTop = cumulativeHeights[startVisibleIndex]
      const draggedTrack = visibleTracks[startVisibleIndex]
      let newVisibleIndex = startVisibleIndex

      if (startTrackTop !== undefined && draggedTrack) {
        const currentCenterY = startTrackTop + draggedTrack.height / 2 + deltaY

        let closestIndex = 0
        let minDistance = Infinity
        for (let i = 0; i <= visibleTracks.length; i++) {
          const gapY = cumulativeHeights[i]
          if (gapY !== undefined) {
            const distance = Math.abs(currentCenterY - gapY)
            if (distance < minDistance) {
              minDistance = distance
              closestIndex = i
            }
          }
        }
        newVisibleIndex = closestIndex
      }

      if (createNewZone === dragState.kind) {
        const createTrackPlan = buildTrackContentCreateTrackMovePlan({
          tracks: allTracks,
          items: itemsRef.current,
          kind: dragState.kind,
          draggedTrackIds: draggedIds,
        })

        if (createTrackPlan && createTrackPlan.updates.length > 0) {
          moveItemsWithTrackChangesRef.current(createTrackPlan.tracks, createTrackPlan.updates)
        }
      } else {
        const updates = buildTrackContentMoveUpdates({
          sectionTrackIds: dragState.sectionTrackIds,
          draggedTrackIds: draggedIds,
          items: itemsRef.current,
          insertIndex: newVisibleIndex,
        })

        if (updates.length > 0) {
          moveItemsRef.current(updates)
        }
      }

      trackDragJustDroppedRef.current = true
      requestAnimationFrame(() => {
        trackDragJustDroppedRef.current = false
      })

      cleanup()
    }

    if (dragStateRef.current) {
      window.addEventListener('mousemove', handleMouseMove)
      window.addEventListener('mouseup', handleMouseUp)
      window.addEventListener('keydown', handleKeyDown)

      return () => {
        window.removeEventListener('mousemove', handleMouseMove)
        window.removeEventListener('mouseup', handleMouseUp)
        window.removeEventListener('keydown', handleKeyDown)
      }
    }
  }, [getCreateNewZoneAtMouseY, isDragging, setDragState])

  return {
    isDragging,
    dragOffset,
    dropIndex,
    handleDragStart,
  }
}
