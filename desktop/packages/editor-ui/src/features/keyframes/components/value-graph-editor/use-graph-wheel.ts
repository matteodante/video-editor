import { useCallback, useEffect, useRef } from 'react'
import type { GraphViewport } from './types'
import {
  FRAME_ZOOM_IN_FACTOR,
  FRAME_ZOOM_OUT_FACTOR,
  type BezierDragStartState,
  type DragStartState,
} from './graph-interaction-types'

interface GraphDimensionsSlice {
  graphWidth: number
  graphHeight: number
  frameRange: number
  valueRange: number
}

interface UseGraphWheelOptions {
  disabled: boolean
  viewport: GraphViewport
  graphDimensions: GraphDimensionsSlice
  screenToGraph: (screenX: number, screenY: number) => { frame: number; value: number }
  clampViewportToBounds: (next: GraphViewport) => GraphViewport
  ensureKeyframesRemainVisible: (next: GraphViewport) => GraphViewport
  dragStartRef: React.RefObject<DragStartState | null>
  bezierDragStartRef: React.RefObject<BezierDragStartState | null>
  onViewportChange?: (viewport: GraphViewport) => void
}

export interface UseGraphWheelReturn {
  handleWheel: (event: React.WheelEvent) => void
}

export function useGraphWheel({
  disabled,
  viewport,
  graphDimensions,
  screenToGraph,
  clampViewportToBounds,
  ensureKeyframesRemainVisible,
  dragStartRef,
  bezierDragStartRef,
  onViewportChange,
}: UseGraphWheelOptions): UseGraphWheelReturn {
  const onViewportChangeRef = useRef(onViewportChange)
  useEffect(() => {
    onViewportChangeRef.current = onViewportChange
  }, [onViewportChange])

  const handleWheel = useCallback(
    (event: React.WheelEvent) => {
      if (disabled) return
      if (dragStartRef.current || bezierDragStartRef.current) return

      event.preventDefault()

      const rect = event.currentTarget.getBoundingClientRect()
      const mouseX = event.clientX - rect.left
      const mouseY = event.clientY - rect.top

      const { frameRange, graphWidth, graphHeight, valueRange } = graphDimensions
      const { frame: mouseFrame } = screenToGraph(mouseX, mouseY)

      if (event.ctrlKey || event.metaKey) {
        const zoomFactor = event.deltaY > 0 ? FRAME_ZOOM_OUT_FACTOR : FRAME_ZOOM_IN_FACTOR
        const newFrameRange = frameRange * zoomFactor
        const frameRatioBefore = (mouseFrame - viewport.startFrame) / frameRange
        const unclampedStartFrame = mouseFrame - newFrameRange * frameRatioBefore
        const nextViewport = ensureKeyframesRemainVisible({
          ...viewport,
          startFrame: Math.max(0, unclampedStartFrame),
          endFrame: Math.max(0, unclampedStartFrame) + newFrameRange,
          minValue: viewport.minValue,
          maxValue: viewport.maxValue,
        })

        onViewportChangeRef.current?.({
          ...nextViewport,
          minValue: viewport.minValue,
          maxValue: viewport.maxValue,
        })
        return
      }

      const horizontalDelta = event.deltaX !== 0 ? event.deltaX : event.shiftKey ? event.deltaY : 0
      if (horizontalDelta !== 0) {
        const deltaFrames = Math.round((horizontalDelta / Math.max(1, graphWidth)) * frameRange)
        onViewportChangeRef.current?.(
          clampViewportToBounds({
            ...viewport,
            startFrame: viewport.startFrame + deltaFrames,
            endFrame: viewport.endFrame + deltaFrames,
          }),
        )
        return
      }

      const deltaValue = (event.deltaY / Math.max(1, graphHeight)) * valueRange
      onViewportChangeRef.current?.(
        clampViewportToBounds({
          ...viewport,
          minValue: viewport.minValue - deltaValue,
          maxValue: viewport.maxValue - deltaValue,
        }),
      )
    },
    [
      disabled,
      viewport,
      screenToGraph,
      graphDimensions,
      ensureKeyframesRemainVisible,
      clampViewportToBounds,
      dragStartRef,
      bezierDragStartRef,
    ],
  )

  return { handleWheel }
}
