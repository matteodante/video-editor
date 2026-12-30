import { useCallback, useRef, useState } from 'react'

type PreviewFrames = Record<string, number> | null

interface SelectionFramePreview {
  previewFrames: PreviewFrames
}

interface UseTimingStripDragOptions {
  disabled: boolean
  onKeyframeMove?: unknown
  onSelectionChange?: (keyframeIds: Set<string>) => void
  onDragStart?: () => void
  onDragEnd?: () => void
  onDragCancel?: () => void
  buildSelectionFramePreview: (
    selectionIds: Iterable<string>,
    requestedDeltaFrames: number,
  ) => SelectionFramePreview
  commitSelectionFramePreview: (
    selectionIds: Iterable<string>,
    previewFrames: PreviewFrames,
  ) => unknown
}

export interface UseTimingStripDragReturn {
  timingStripPreviewFrames: PreviewFrames
  handleTimingStripSelectionChange: (selectedIds: Set<string>) => void
  handleTimingStripSlideStart: (selectedIds: string[]) => void
  handleTimingStripSlideChange: (deltaFrames: number, selectedIds: string[]) => void
  handleTimingStripSlideEnd: (selectedIds: string[]) => void
  handleTimingStripSlideCancel: () => void
}

export function useTimingStripDrag({
  disabled,
  onKeyframeMove,
  onSelectionChange,
  onDragStart,
  onDragEnd,
  onDragCancel,
  buildSelectionFramePreview,
  commitSelectionFramePreview,
}: UseTimingStripDragOptions): UseTimingStripDragReturn {
  const [timingStripPreviewFrames, setTimingStripPreviewFrames] = useState<PreviewFrames>(null)
  const activeSlide = useRef<{ frames: PreviewFrames } | null>(null)

  const handleTimingStripSelectionChange = useCallback(
    (selectedIds: Set<string>) => {
      onSelectionChange?.(selectedIds)
    },
    [onSelectionChange],
  )

  const handleTimingStripSlideStart = useCallback(
    (selectedIds: string[]) => {
      if (activeSlide.current || disabled || !onKeyframeMove || selectedIds.length === 0) {
        return
      }

      activeSlide.current = { frames: null }
      onDragStart?.()
    },
    [disabled, onDragStart, onKeyframeMove],
  )

  const handleTimingStripSlideChange = useCallback(
    (deltaFrames: number, selectedIds: string[]) => {
      if (!activeSlide.current) return
      const preview = buildSelectionFramePreview(selectedIds, deltaFrames)
      activeSlide.current.frames = preview.previewFrames
      setTimingStripPreviewFrames(preview.previewFrames)
    },
    [buildSelectionFramePreview],
  )

  const handleTimingStripSlideEnd = useCallback(
    (selectedIds: string[]) => {
      const slide = activeSlide.current
      if (!slide) return
      activeSlide.current = null
      commitSelectionFramePreview(selectedIds, slide.frames)
      setTimingStripPreviewFrames(null)
      onDragEnd?.()
    },
    [commitSelectionFramePreview, onDragEnd],
  )

  const handleTimingStripSlideCancel = useCallback(() => {
    if (!activeSlide.current) return
    activeSlide.current = null
    setTimingStripPreviewFrames(null)
    onDragCancel?.()
  }, [onDragCancel])

  return {
    timingStripPreviewFrames,
    handleTimingStripSlideCancel,
    handleTimingStripSelectionChange,
    handleTimingStripSlideStart,
    handleTimingStripSlideChange,
    handleTimingStripSlideEnd,
  }
}
