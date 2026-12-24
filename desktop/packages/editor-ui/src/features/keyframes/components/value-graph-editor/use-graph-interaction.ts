import { useState, useCallback, useRef, useEffect } from 'react'
import { useGraphSnapping } from './use-graph-snapping'
import { useGraphViewport } from './use-graph-viewport'
import { useGraphWheel } from './use-graph-wheel'
import { useMarquee } from './use-marquee'
import type { GraphBezierHandle, GraphDragState, GraphKeyframePoint } from './types'
import { getPropertyValueLimits } from '@/features/keyframes/property-value-ranges'
import type { BezierControlPoints } from '@/types/keyframe'
import { getBezierPresetForEasing } from '../../utils/easing-presets'
import { updateBezierFromHandle } from './bezier-utils'
import {
  arePreviewValuesEqual,
  DRAG_THRESHOLD,
  type AdjacentSegmentInfo,
  type BezierDragStartState,
  type DragStartState,
  type UseGraphInteractionOptions,
  type UseGraphInteractionReturn,
} from './graph-interaction-types'

export function useGraphInteraction({
  viewport,
  padding,
  points,
  selectedKeyframeIds,
  maxFrame,
  minValue: clampMinValue,
  maxValue: clampMaxValue,
  onViewportChange,
  onSelectionChange,
  onBackgroundClick,
  onKeyframeMove,
  onDuplicateKeyframes,
  constrainFrameDelta,
  onBezierHandleMove,
  onDragStart,
  onDragEnd,
  snapEnabled = false,
  snapFrameTargets = [],
  snapValueTargets = [],
  blockedFrameRanges = [],
  disabled = false,
}: UseGraphInteractionOptions): UseGraphInteractionReturn {
  const [dragState, setDragState] = useState<GraphDragState | null>(null)
  const [isDragging, setIsDragging] = useState(false)
  const [previewValues, setPreviewValues] = useState<Record<
    string,
    { frame: number; value: number }
  > | null>(null)
  const [draggingHandle, setDraggingHandle] = useState<{
    keyframeId: string
    type: 'in' | 'out'
  } | null>(null)
  const [previewBezierConfigs, setPreviewBezierConfigs] = useState<Record<
    string,
    BezierControlPoints
  > | null>(null)
  const [constraintAxis, setConstraintAxis] = useState<'x' | 'y' | null>(null)

  const dragStartRef = useRef<DragStartState | null>(null)
  const bezierDragStartRef = useRef<BezierDragStartState | null>(null)
  const svgRef = useRef<SVGSVGElement | null>(null)
  const pointsRef = useRef(points)
  useEffect(() => {
    pointsRef.current = points
  }, [points])
  const previewValuesRef = useRef<Record<string, { frame: number; value: number }> | null>(null)
  useEffect(() => {
    previewValuesRef.current = previewValues
  }, [previewValues])
  const previewBezierConfigsRef = useRef<Record<string, BezierControlPoints> | null>(null)
  useEffect(() => {
    previewBezierConfigsRef.current = previewBezierConfigs
  }, [previewBezierConfigs])

  const callbacksRef = useRef({
    onKeyframeMove,
    onDuplicateKeyframes,
    onBezierHandleMove,
    onSelectionChange,
    onViewportChange,
    onBackgroundClick,
    onDragStart,
    onDragEnd,
  })
  useEffect(() => {
    callbacksRef.current = {
      onKeyframeMove,
      onDuplicateKeyframes,
      onBezierHandleMove,
      onSelectionChange,
      onViewportChange,
      onBackgroundClick,
      onDragStart,
      onDragEnd,
    }
  }, [
    onKeyframeMove,
    onDuplicateKeyframes,
    onBezierHandleMove,
    onSelectionChange,
    onViewportChange,
    onBackgroundClick,
    onDragStart,
    onDragEnd,
  ])

  const dragStartCalledRef = useRef(false)

  const lastInteractionTimeRef = useRef(0)

  const {
    graphDimensions,
    clampViewportToBounds,
    ensureKeyframesRemainVisible,
    screenToGraph,
    zoomIn,
    zoomOut,
    fitToContent,
  } = useGraphViewport({
    viewport,
    padding,
    points,
    selectedKeyframeIds,
    maxFrame,
    minValue: clampMinValue,
    maxValue: clampMaxValue,
    onViewportChange,
  })

  const { marqueeRect, marqueeStateRef, marqueeJustEndedRef, handleBackgroundPointerDown } =
    useMarquee({
      disabled,
      viewport,
      selectedKeyframeIds,
      pointsRef,
      svgRef,
      dragStartRef,
      bezierDragStartRef,
      onSelectionChange,
    })

  const { snapToTargets, snapThresholds, clampToAvoidBlockedRanges } = useGraphSnapping({
    snapEnabled,
    graphDimensions,
    blockedFrameRanges,
  })

  const handleKeyframePointerDown = useCallback(
    (point: GraphKeyframePoint, event: React.PointerEvent) => {
      if (disabled) return

      event.preventDefault()
      event.stopPropagation()
      lastInteractionTimeRef.current = Date.now()

      const svg = event.currentTarget.closest('svg')
      if (svg) {
        svg.setPointerCapture(event.pointerId)
        svgRef.current = svg as SVGSVGElement
      }

      const selectionForDrag = selectedKeyframeIds.has(point.keyframe.id)
        ? new Set(selectedKeyframeIds)
        : event.shiftKey
          ? new Set([...selectedKeyframeIds, point.keyframe.id])
          : new Set([point.keyframe.id])
      if (!selectedKeyframeIds.has(point.keyframe.id)) {
        callbacksRef.current.onSelectionChange?.(selectionForDrag)
      }

      const draggedPoints = points.filter((candidate) =>
        selectionForDrag.has(candidate.keyframe.id),
      )
      const pointsForDrag = draggedPoints.length > 1 ? draggedPoints : [point]
      const initialKeyframeStates = new Map(
        pointsForDrag.map((dragPoint) => [
          dragPoint.keyframe.id,
          (() => {
            const limits = getPropertyValueLimits(dragPoint.property)
            return {
              itemId: dragPoint.itemId,
              property: dragPoint.property,
              frame: dragPoint.keyframe.frame,
              value: dragPoint.keyframe.value,
              minValue: limits?.min ?? Number.NEGATIVE_INFINITY,
              maxValue: limits?.max ?? Number.POSITIVE_INFINITY,
            }
          })(),
        ]),
      )

      dragStartRef.current = {
        mouseX: event.clientX,
        mouseY: event.clientY,
        initialFrame: point.keyframe.frame,
        initialValue: point.keyframe.value,
        boundingRect: svg?.getBoundingClientRect() || new DOMRect(),
        pointerId: event.pointerId,
        point,
        initialKeyframeStates,
        duplicateOnCommit: !!onDuplicateKeyframes && event.altKey,
      }

      setDragState({
        type: 'keyframe',
        keyframeId: point.keyframe.id,
        draggedKeyframeIds: pointsForDrag.map((dragPoint) => dragPoint.keyframe.id),
        itemId: point.itemId,
        property: point.property,
        startMouseX: event.clientX,
        startMouseY: event.clientY,
        initialFrame: point.keyframe.frame,
        initialValue: point.keyframe.value,
      })
    },
    [disabled, onDuplicateKeyframes, points, selectedKeyframeIds],
  )

  const handleKeyframeClick = useCallback(
    (point: GraphKeyframePoint, event: React.MouseEvent) => {
      if (disabled) return

      let newSelection: Set<string>
      if (event.shiftKey) {
        newSelection = new Set(selectedKeyframeIds)
        if (newSelection.has(point.keyframe.id)) {
          newSelection.delete(point.keyframe.id)
        } else {
          newSelection.add(point.keyframe.id)
        }
      } else if (event.ctrlKey || event.metaKey) {
        newSelection = new Set([...selectedKeyframeIds, point.keyframe.id])
      } else {
        newSelection = new Set([point.keyframe.id])
      }

      callbacksRef.current.onSelectionChange?.(newSelection)
    },
    [disabled, selectedKeyframeIds],
  )

  const handleBezierPointerDown = useCallback(
    (handle: GraphBezierHandle, event: React.PointerEvent) => {
      if (disabled) return

      event.preventDefault()
      event.stopPropagation()
      lastInteractionTimeRef.current = Date.now()

      const point = points.find((p) => p.keyframe.id === handle.keyframeId)
      if (!point) return

      const bezier =
        point.keyframe.easingConfig?.bezier ?? getBezierPresetForEasing(point.keyframe.easing)
      if (!bezier) return

      const sortedPoints = [...points].sort((a, b) => a.keyframe.frame - b.keyframe.frame)
      const pointIndex = sortedPoints.findIndex((p) => p.keyframe.id === handle.keyframeId)
      if (pointIndex === -1 || pointIndex >= sortedPoints.length - 1) return

      const startPoint = sortedPoints[pointIndex]
      const endPoint = sortedPoints[pointIndex + 1]

      const svg = event.currentTarget.closest('svg')
      if (svg) {
        svg.setPointerCapture(event.pointerId)
        svgRef.current = svg as SVGSVGElement
      }

      let adjacent: AdjacentSegmentInfo | null = null
      let midPoint: { x: number; y: number }

      if (handle.type === 'out') {
        midPoint = { x: startPoint!.x, y: startPoint!.y }
        const prevPoint = pointIndex > 0 ? sortedPoints[pointIndex - 1] : undefined
        if (prevPoint) {
          const adjBezier =
            prevPoint.keyframe.easingConfig?.bezier ??
            getBezierPresetForEasing(prevPoint.keyframe.easing)
          if (adjBezier) {
            const segW = startPoint!.x - prevPoint.x
            const segH = startPoint!.y - prevPoint.y
            const oppX = prevPoint.x + adjBezier.x2 * segW
            const oppY = prevPoint.y + adjBezier.y2 * segH
            const dx = oppX - midPoint.x
            const dy = oppY - midPoint.y
            adjacent = {
              keyframeId: prevPoint.keyframe.id,
              itemId: prevPoint.itemId,
              property: prevPoint.property,
              handleType: 'in',
              startPoint: prevPoint,
              endPoint: startPoint!,
              initialBezier: { ...adjBezier },
              initialLength: Math.hypot(dx, dy),
            }
          }
        }
      } else {
        midPoint = { x: endPoint!.x, y: endPoint!.y }
        const nextNextPoint =
          pointIndex + 2 < sortedPoints.length ? sortedPoints[pointIndex + 2] : undefined
        if (nextNextPoint) {
          const adjBezier =
            endPoint!.keyframe.easingConfig?.bezier ??
            getBezierPresetForEasing(endPoint!.keyframe.easing)
          if (adjBezier) {
            const segW = nextNextPoint.x - endPoint!.x
            const segH = nextNextPoint.y - endPoint!.y
            const oppX = endPoint!.x + adjBezier.x1 * segW
            const oppY = endPoint!.y + adjBezier.y1 * segH
            const dx = oppX - midPoint.x
            const dy = oppY - midPoint.y
            adjacent = {
              keyframeId: endPoint!.keyframe.id,
              itemId: endPoint!.itemId,
              property: endPoint!.property,
              handleType: 'out',
              startPoint: endPoint!,
              endPoint: nextNextPoint,
              initialBezier: { ...adjBezier },
              initialLength: Math.hypot(dx, dy),
            }
          }
        }
      }

      bezierDragStartRef.current = {
        mouseX: event.clientX,
        mouseY: event.clientY,
        boundingRect: svg?.getBoundingClientRect() || new DOMRect(),
        pointerId: event.pointerId,
        handle,
        startPoint: startPoint!,
        endPoint: endPoint!,
        initialBezier: { ...bezier },
        adjacent,
        midPoint,
      }

      if (!dragStartCalledRef.current) {
        dragStartCalledRef.current = true
        callbacksRef.current.onDragStart?.()
      }

      setDraggingHandle({ keyframeId: handle.keyframeId, type: handle.type })
      setIsDragging(true)
      setDragState({
        type: 'bezier-handle',
        keyframeId: handle.keyframeId,
        itemId: point.itemId,
        property: point.property,
        handleType: handle.type,
        startMouseX: event.clientX,
        startMouseY: event.clientY,
        initialFrame: point.keyframe.frame,
        initialValue: point.keyframe.value,
        initialControlPoint:
          handle.type === 'out' ? { x: bezier.x1, y: bezier.y1 } : { x: bezier.x2, y: bezier.y2 },
      })
    },
    [disabled, points],
  )

  const handlePointerMove = useCallback(
    (event: React.PointerEvent) => {
      if (disabled) return

      if (dragStartRef.current && dragState?.type === 'keyframe') {
        const { mouseX, mouseY, point, initialKeyframeStates } = dragStartRef.current
        const anchorInitialState = initialKeyframeStates.get(point.keyframe.id)
        if (!anchorInitialState) return

        const graphWidth = viewport.width - padding.left - padding.right
        const graphHeight = viewport.height - padding.top - padding.bottom
        const frameRange = viewport.endFrame - viewport.startFrame
        const valueRange = Math.max(0.0001, viewport.maxValue - viewport.minValue)
        const dx = event.clientX - mouseX
        const dy = event.clientY - mouseY

        if (!isDragging && (Math.abs(dx) > DRAG_THRESHOLD || Math.abs(dy) > DRAG_THRESHOLD)) {
          setIsDragging(true)
          if (!dragStartCalledRef.current && !dragStartRef.current.duplicateOnCommit) {
            dragStartCalledRef.current = true
            callbacksRef.current.onDragStart?.()
          }
        }

        if (!isDragging && !(Math.abs(dx) > DRAG_THRESHOLD || Math.abs(dy) > DRAG_THRESHOLD)) {
          return
        }

        let frameDelta = (dx / graphWidth) * frameRange
        let valueDelta = -(dy / graphHeight) * valueRange

        if (event.altKey && !dragStartRef.current.duplicateOnCommit) {
          frameDelta *= 0.5
          valueDelta *= 0.5
        }

        let newFrame = anchorInitialState.frame + frameDelta
        let newValue = anchorInitialState.value + valueDelta

        if (event.shiftKey) {
          if (Math.abs(dx) > Math.abs(dy)) {
            newValue = anchorInitialState.value
            setConstraintAxis('x')
          } else {
            newFrame = anchorInitialState.frame
            setConstraintAxis('y')
          }
        } else {
          setConstraintAxis(null)
        }

        newFrame = Math.round(newFrame)
        newFrame = Math.max(0, newFrame)
        if (maxFrame !== undefined) {
          newFrame = Math.min(maxFrame - 1, newFrame)
        }

        newValue = Math.max(
          anchorInitialState.minValue,
          Math.min(anchorInitialState.maxValue, newValue),
        )

        if (snapEnabled && !event.ctrlKey && !event.metaKey) {
          const frameSnap = snapToTargets(newFrame, snapFrameTargets, snapThresholds.frameThreshold)
          newFrame = frameSnap.snapped

          const valueSnap = snapToTargets(newValue, snapValueTargets, snapThresholds.valueThreshold)
          newValue = valueSnap.snapped
        }

        newFrame = clampToAvoidBlockedRanges(newFrame, anchorInitialState.frame)

        const constrainedFrameDelta = constrainFrameDelta
          ? constrainFrameDelta(
              newFrame - anchorInitialState.frame,
              Array.from(initialKeyframeStates.keys()),
            )
          : newFrame - anchorInitialState.frame
        newFrame = anchorInitialState.frame + constrainedFrameDelta

        const appliedFrameDelta = newFrame - anchorInitialState.frame
        const appliedValueDelta = newValue - anchorInitialState.value
        const nextPreviewValues: Record<string, { frame: number; value: number }> = {}

        for (const [keyframeId, initialState] of initialKeyframeStates) {
          let nextFrame = Math.round(initialState.frame + appliedFrameDelta)
          nextFrame = Math.max(0, nextFrame)
          if (maxFrame !== undefined) {
            nextFrame = Math.min(maxFrame - 1, nextFrame)
          }
          nextFrame = clampToAvoidBlockedRanges(nextFrame, initialState.frame)

          let nextValue = initialState.value + appliedValueDelta
          nextValue = Math.max(initialState.minValue, Math.min(initialState.maxValue, nextValue))

          nextPreviewValues[keyframeId] = { frame: nextFrame, value: nextValue }
        }

        setPreviewValues((prev) =>
          arePreviewValuesEqual(prev, nextPreviewValues) ? prev : nextPreviewValues,
        )
        return
      }

      if (bezierDragStartRef.current && dragState?.type === 'bezier-handle') {
        const { boundingRect, startPoint, endPoint, handle, initialBezier, adjacent, midPoint } =
          bezierDragStartRef.current

        const mouseX = event.clientX - boundingRect.left
        const mouseY = event.clientY - boundingRect.top

        const segmentWidth = endPoint.x - startPoint.x
        const segmentHeight = endPoint.y - startPoint.y

        if (segmentWidth === 0) return

        let newX = (mouseX - startPoint.x) / segmentWidth
        let newY = segmentHeight === 0 ? 0.5 : (mouseY - startPoint.y) / segmentHeight

        if (event.shiftKey) {
          const initX = handle.type === 'out' ? initialBezier.x1 : initialBezier.x2
          const initY = handle.type === 'out' ? initialBezier.y1 : initialBezier.y2
          const anchorX = handle.type === 'out' ? 0 : 1
          const anchorY = handle.type === 'out' ? 0 : 1
          const dirX = initX - anchorX
          const dirY = initY - anchorY
          const dirLen = Math.hypot(dirX, dirY)
          if (dirLen > 0) {
            const toMouseX = newX - anchorX
            const toMouseY = newY - anchorY
            const dot = (toMouseX * dirX + toMouseY * dirY) / (dirLen * dirLen)
            newX = anchorX + dirX * dot
            newY = anchorY + dirY * dot
          }
        }

        const clampedNewX = Math.max(0, Math.min(1, newX))

        const newBezier = updateBezierFromHandle(initialBezier, handle.type, clampedNewX, newY)

        const nextPreview: Record<string, BezierControlPoints> = {
          [handle.keyframeId]: newBezier,
        }

        if (adjacent && adjacent.initialLength > 0) {
          const handleAbsX = startPoint.x + clampedNewX * segmentWidth
          const handleAbsY = startPoint.y + newY * segmentHeight

          const dx = handleAbsX - midPoint.x
          const dy = handleAbsY - midPoint.y
          const len = Math.hypot(dx, dy)

          if (len > 0) {
            const mirrorX = midPoint.x - (dx / len) * adjacent.initialLength
            const mirrorY = midPoint.y - (dy / len) * adjacent.initialLength

            const adjSegW = adjacent.endPoint.x - adjacent.startPoint.x
            const adjSegH = adjacent.endPoint.y - adjacent.startPoint.y

            if (adjSegW !== 0) {
              const adjRelX = (mirrorX - adjacent.startPoint.x) / adjSegW
              const adjRelY = adjSegH === 0 ? 0.5 : (mirrorY - adjacent.startPoint.y) / adjSegH

              nextPreview[adjacent.keyframeId] = updateBezierFromHandle(
                adjacent.initialBezier,
                adjacent.handleType,
                Math.max(0, Math.min(1, adjRelX)),
                adjRelY,
              )
            }
          }
        }

        setPreviewBezierConfigs(nextPreview)
      }
    },
    [
      disabled,
      dragState,
      isDragging,
      viewport,
      padding,
      maxFrame,
      snapEnabled,
      snapFrameTargets,
      snapValueTargets,
      snapThresholds,
      snapToTargets,
      clampToAvoidBlockedRanges,
      constrainFrameDelta,
    ],
  )

  const dragStateType = dragState?.type
  const handlePointerUp = useCallback(
    (event: React.PointerEvent) => {
      if (
        svgRef.current &&
        (dragStartRef.current || bezierDragStartRef.current || marqueeStateRef.current)
      ) {
        try {
          svgRef.current.releasePointerCapture(event.pointerId)
        } catch {
          // Pointer capture may have been lost
        }
      }

      if (dragStateType === 'keyframe' && dragStartRef.current && previewValuesRef.current) {
        if (dragStartRef.current.duplicateOnCommit) {
          const entries = Array.from(dragStartRef.current.initialKeyframeStates.entries()).flatMap(
            ([keyframeId, initialState]) => {
              const previewValue = previewValuesRef.current?.[keyframeId]
              if (!previewValue) {
                return []
              }

              return [
                {
                  ref: {
                    itemId: initialState.itemId,
                    property: initialState.property,
                    keyframeId,
                  },
                  frame: previewValue.frame,
                  value: previewValue.value,
                },
              ]
            },
          )

          if (entries.length > 0) {
            callbacksRef.current.onDuplicateKeyframes?.(entries)
          }
        } else {
          for (const [keyframeId, initialState] of dragStartRef.current.initialKeyframeStates) {
            const previewValue = previewValuesRef.current[keyframeId]
            if (!previewValue) continue
            callbacksRef.current.onKeyframeMove?.(
              {
                itemId: initialState.itemId,
                property: initialState.property,
                keyframeId,
              },
              previewValue.frame,
              previewValue.value,
            )
          }
        }
      }

      if (
        dragStateType === 'bezier-handle' &&
        bezierDragStartRef.current &&
        previewBezierConfigsRef.current
      ) {
        const { handle, startPoint, adjacent } = bezierDragStartRef.current
        const previews = previewBezierConfigsRef.current

        const primaryBezier = previews[handle.keyframeId]
        if (primaryBezier) {
          callbacksRef.current.onBezierHandleMove?.(
            {
              itemId: startPoint.itemId,
              property: startPoint.property,
              keyframeId: handle.keyframeId,
            },
            primaryBezier,
          )
        }

        if (adjacent) {
          const adjBezier = previews[adjacent.keyframeId]
          if (adjBezier) {
            callbacksRef.current.onBezierHandleMove?.(
              {
                itemId: adjacent.itemId,
                property: adjacent.property,
                keyframeId: adjacent.keyframeId,
              },
              adjBezier,
            )
          }
        }
      }

      if (dragStartCalledRef.current) {
        dragStartCalledRef.current = false
        callbacksRef.current.onDragEnd?.()
      }

      if (dragStartRef.current || bezierDragStartRef.current) {
        lastInteractionTimeRef.current = Date.now()
      }

      dragStartRef.current = null
      bezierDragStartRef.current = null
      svgRef.current = null
      setDragState(null)
      setIsDragging(false)
      setPreviewValues(null)
      setPreviewBezierConfigs(null)
      setDraggingHandle(null)
      setConstraintAxis(null)
    },
    [dragStateType, marqueeStateRef],
  )

  const { handleWheel } = useGraphWheel({
    disabled,
    viewport,
    graphDimensions,
    screenToGraph,
    clampViewportToBounds,
    ensureKeyframesRemainVisible,
    dragStartRef,
    bezierDragStartRef,
    onViewportChange,
  })

  const handleBackgroundClick = useCallback(
    (_event: React.MouseEvent) => {
      if (disabled) return
      if (marqueeJustEndedRef.current) return
      if (Date.now() - lastInteractionTimeRef.current < 300) return
      callbacksRef.current.onSelectionChange?.(new Set())
      callbacksRef.current.onBackgroundClick?.()
    },
    [disabled, marqueeJustEndedRef],
  )

  return {
    dragState,
    isDragging,
    previewValues,
    draggingHandle,
    previewBezierConfigs,
    constraintAxis,
    handleKeyframePointerDown,
    handleKeyframeClick,
    handleBezierPointerDown,
    handlePointerMove,
    handlePointerUp,
    handleWheel,
    handleBackgroundPointerDown,
    handleBackgroundClick,
    lastInteractionTime: lastInteractionTimeRef,
    marqueeRect,
    zoomIn,
    zoomOut,
    fitToContent,
  }
}
