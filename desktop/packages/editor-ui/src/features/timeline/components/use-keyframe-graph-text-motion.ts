import { useCallback, useEffect, useMemo, useRef } from 'react'
import { getTextMotionTimelineBands } from '@/shared/timeline/text-motion-timeline'
import { useEditorStore } from '@/shared/state/editor'
import {
  beginTextMotionEdit,
  cancelTextMotionEdit,
  commitTextMotionEdit,
  updateTextMotionLive,
} from '../stores/actions/text-motion-actions'
import type { KeyframeEditorSurface } from './keyframe-graph-panel-model'
import type { TextMotionSlot } from '@/types/text-motion'
import type { TimelineItem } from '@/types/timeline'

interface KeyframeGraphTextMotionParams {
  clip: TimelineItem | null
  surface: KeyframeEditorSurface
}

export function useKeyframeGraphTextMotion({
  clip,
  surface,
}: KeyframeGraphTextMotionParams) {
  const textMotionDragSnapshotRef = useRef<ReturnType<typeof beginTextMotionEdit> | null>(null)

  const editTextMotionBands = useMemo(
    () =>
      surface === 'edit' && clip
        ? getTextMotionTimelineBands(clip).map((band) => ({
            ...band,
            fromFrame: band.fromFrame - clip.from,
            toFrame: band.toFrame - clip.from,
            clipFromFrame: band.clipFromFrame - clip.from,
            clipToFrame: band.clipToFrame - clip.from,
          }))
        : [],
    [clip, surface],
  )
  const handleTextMotionDurationDragStart = useCallback(() => {
    textMotionDragSnapshotRef.current = beginTextMotionEdit()
  }, [])
  const handleTextMotionDurationCommit = useCallback(
    (slot: TextMotionSlot, durationFrames: number) => {
      if (!clip) return
      const before = textMotionDragSnapshotRef.current ?? beginTextMotionEdit()
      updateTextMotionLive([clip.id], slot, { durationFrames })
      commitTextMotionEdit(before, { slot, itemIds: [clip.id] })
      textMotionDragSnapshotRef.current = null
    },
    [clip],
  )
  const handleTextMotionDurationCancel = useCallback(() => {
    if (textMotionDragSnapshotRef.current !== null) {
      textMotionDragSnapshotRef.current = null
      cancelTextMotionEdit()
    }
  }, [])
  const handleTextMotionOffsetDragStart = useCallback(() => {
    textMotionDragSnapshotRef.current = beginTextMotionEdit()
  }, [])
  const handleTextMotionOffsetCommit = useCallback(
    (slot: TextMotionSlot, offsetFrames: number) => {
      if (!clip || slot === 'loop') return
      const before = textMotionDragSnapshotRef.current ?? beginTextMotionEdit()
      updateTextMotionLive([clip.id], slot, {
        offsetFrames: offsetFrames > 0 ? offsetFrames : undefined,
      })
      commitTextMotionEdit(before, { slot, itemIds: [clip.id] })
      textMotionDragSnapshotRef.current = null
    },
    [clip],
  )
  const handleTextMotionOffsetCancel = useCallback(() => {
    if (textMotionDragSnapshotRef.current !== null) {
      textMotionDragSnapshotRef.current = null
      cancelTextMotionEdit()
    }
  }, [])

  useEffect(() => {
    return () => {
      if (textMotionDragSnapshotRef.current !== null) {
        textMotionDragSnapshotRef.current = null
        cancelTextMotionEdit()
      }
    }
  }, [])
  const handleTextMotionBandClick = useCallback((_slot: TextMotionSlot) => {
    const editor = useEditorStore.getState()
    editor.setRightSidebarOpen(true)
    editor.setClipInspectorTab('motion')
  }, [])

  return {
    editTextMotionBands,
    handleTextMotionDurationDragStart,
    handleTextMotionDurationCommit,
    handleTextMotionDurationCancel,
    handleTextMotionOffsetDragStart,
    handleTextMotionOffsetCommit,
    handleTextMotionOffsetCancel,
    handleTextMotionBandClick,
  }
}
