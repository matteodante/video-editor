import { useMemo, useCallback, useState, useRef, useEffect } from 'react'
import { flushSync } from 'react-dom'
import { resolveAnimatedTextItem } from '@/features/preview/deps/keyframes'
import {
  useItemsStore,
  useKeyframesStore,
  useTimelineSettingsStore,
} from '@/features/preview/deps/timeline-store'
import { useResolvedPlaybackFrame } from '@/shared/state/playback/use-resolved-playback-frame'
import type { TimelineItem } from '@/types/timeline'
import type {
  GizmoHandle,
  Transform,
  CoordinateParams,
  Point,
  GroupTransformState,
} from '../types/gizmo'
import { useVisualTransforms } from '../hooks/use-visual-transform'
import { resolveGizmoWorldPreviewAsLocal } from '../utils/gizmo-world-preview'
import { prepareScaleStartTransform } from '../utils/transform-calculations'
import { useEscapeCancel } from '../hooks/use-drag-interaction'
import { GizmoHandles } from './gizmo-handles'
import { screenToCanvas, getEffectiveScale, getScaleCursor } from '../utils/coordinate-transform'
import {
  calculateGroupBounds,
  initializeGroupState,
  applyGroupTranslation,
  applyGroupScale,
  applyGroupRotation,
  calculateGroupScaleFactor,
  calculateGroupRotationDelta,
} from '../utils/group-transform-calculations'
import {
  applyGroupTranslationSnapping,
  applyGroupScaleSnapping,
  type SnapLine,
} from '../utils/canvas-snap-utils'
import { useGizmoStore, type ItemPreview } from '../stores/gizmo-store'
import { notifyOnBlockedMouseDragIntent } from '../utils/mouse-drag-intent'
import {
  suppressPendingReleaseClick,
  suppressReleaseClick,
} from '../utils/gizmo-transform-interaction'
import {
  buildGroupScaledTextProperties,
  type GroupScaledTextProperties,
} from '../utils/group-text-scale'

interface GroupGizmoProps {
  items: TimelineItem[]
  coordParams: CoordinateParams
  onTransformStart: () => void
  onTransformEnd: (
    transforms: Map<string, Transform>,
    operation: 'move' | 'resize' | 'rotate',
    startTransforms: ReadonlyMap<string, Transform>,
    textUpdates?: ReadonlyMap<string, GroupScaledTextProperties>,
  ) => void
  onItemClick?: (itemId: string) => void
  isPlaying?: boolean
  translateBlocked?: boolean
  translateBlockedLabel?: string
  onTranslateBlocked?: () => void
}

type InteractionMode = 'idle' | 'translate' | 'scale' | 'rotate'

export function GroupGizmo({
  items,
  coordParams,
  onTransformStart,
  onTransformEnd,
  onItemClick,
  isPlaying = false,
  translateBlocked = false,
  translateBlockedLabel,
  onTranslateBlocked,
}: GroupGizmoProps) {
  const [interactionMode, setInteractionMode] = useState<InteractionMode>('idle')
  const groupStateRef = useRef<GroupTransformState | null>(null)
  const startPointRef = useRef<Point | null>(null)
  const startTransformsRef = useRef<Map<string, Transform>>(new Map())

  const previewTransformsRef = useRef<Map<string, Transform> | null>(null)
  const previewTextUpdatesRef = useRef<Map<string, GroupScaledTextProperties> | null>(null)

  const setPreview = useGizmoStore((s) => s.setPreview)
  const clearPreview = useGizmoStore((s) => s.clearPreview)
  const setSnapLines = useGizmoStore((s) => s.setSnapLines)

  const snapLinesRef = useRef<SnapLine[]>([])

  const { projectSize } = coordParams
  const scale = getEffectiveScale(coordParams)
  const fps = useTimelineSettingsStore((state) => state.fps)
  const animationFrame = useResolvedPlaybackFrame()
  const keyframesByItemId = useKeyframesStore((state) => state.keyframesByItemId)

  const resolvedItems = useMemo(
    () =>
      items.map((item) =>
        item.type === 'text'
          ? resolveAnimatedTextItem(
              item,
              keyframesByItemId[item.id],
              animationFrame - item.from,
              { width: projectSize.width, height: projectSize.height, fps },
            )
          : item,
      ),
    [animationFrame, fps, items, keyframesByItemId, projectSize.height, projectSize.width],
  )

  const visualTransforms = useVisualTransforms(items, projectSize)

  const itemTransforms = useMemo(() => {
    const transforms = new Map<string, Transform>()
    for (const [id, resolved] of visualTransforms) {
      transforms.set(id, {
        x: resolved.x,
        y: resolved.y,
        width: resolved.width,
        height: resolved.height,
        anchorX: resolved.anchorX,
        anchorY: resolved.anchorY,
        rotation: resolved.rotation,
        flipHorizontal: resolved.flipHorizontal,
        flipVertical: resolved.flipVertical,
        opacity: resolved.opacity,
        cornerRadius: resolved.cornerRadius,
      })
    }
    return transforms
  }, [visualTransforms])

  const mapToPreviewRecord = useCallback(
    (
      transforms: Map<string, Transform>,
      textUpdates?: ReadonlyMap<string, GroupScaledTextProperties>,
    ): Record<string, ItemPreview> => {
      const record: Record<string, ItemPreview> = {}
      const { itemById } = useItemsStore.getState()
      for (const [id, transform] of transforms) {
        const local = itemById[id]?.transformParent
          ? resolveGizmoWorldPreviewAsLocal({
              itemId: id, worldPreviewTransform: transform, worldPreviews: transforms,
              frame: animationFrame, canvas: { ...projectSize, fps },
              getItem: key => itemById[key], getKeyframes: key => keyframesByItemId[key],
            })
          : transform
        record[id] = { transform: local, properties: textUpdates?.get(id) }
      }
      return record
    },
    [animationFrame, projectSize, fps, keyframesByItemId],
  )

  const setPreviewTransforms = useCallback(
    (
      transforms: Map<string, Transform> | null,
      textUpdates: Map<string, GroupScaledTextProperties> | null = null,
    ) => {
      previewTransformsRef.current = transforms
      previewTextUpdatesRef.current = textUpdates
      if (transforms) {
        setPreview(mapToPreviewRecord(transforms, textUpdates ?? undefined))
      } else {
        clearPreview()
      }
    },
    [setPreview, clearPreview, mapToPreviewRecord],
  )

  const currentTransforms = itemTransforms

  const groupBounds = useMemo(() => {
    return calculateGroupBounds(currentTransforms, projectSize.width, projectSize.height)
  }, [currentTransforms, projectSize])

  const screenBounds = useMemo(() => {
    const bounds = {
      left: groupBounds.left * scale,
      top: groupBounds.top * scale,
      width: groupBounds.width * scale,
      height: groupBounds.height * scale,
    }

    let maxStrokeWidth = 0
    for (const item of items) {
      if (item.type === 'shape' && item.strokeWidth) {
        maxStrokeWidth = Math.max(maxStrokeWidth, item.strokeWidth)
      }
    }

    if (maxStrokeWidth > 0) {
      const screenStroke = maxStrokeWidth * scale
      bounds.left -= screenStroke / 2
      bounds.top -= screenStroke / 2
      bounds.width += screenStroke
      bounds.height += screenStroke
    }

    return bounds
  }, [groupBounds, scale, items])

  const groupRotation = 0

  const toCanvasPoint = useCallback(
    (e: React.MouseEvent | MouseEvent) => {
      return screenToCanvas(e.clientX, e.clientY, coordParams)
    },
    [coordParams],
  )

  const transformsChanged = useCallback(
    (a: Map<string, Transform>, b: Map<string, Transform>): boolean => {
      const tolerance = 0.01
      for (const [id, transformA] of a) {
        const transformB = b.get(id)
        if (!transformB) return true
        if (
          Math.abs(transformA.x - transformB.x) > tolerance ||
          Math.abs(transformA.y - transformB.y) > tolerance ||
          Math.abs(transformA.width - transformB.width) > tolerance ||
          Math.abs(transformA.height - transformB.height) > tolerance ||
          Math.abs(transformA.rotation - transformB.rotation) > tolerance
        ) {
          return true
        }
      }
      return false
    },
    [],
  )

  const resetInteractionState = useCallback(() => {
    setInteractionMode('idle')
    setPreviewTransforms(null)
    groupStateRef.current = null
    startPointRef.current = null
  }, [setPreviewTransforms])

  const cancelInteractionRef = useRef<((suppressNextRelease?: boolean) => void) | null>(null)

  useEffect(
    () => () => {
      cancelInteractionRef.current?.(false)
    },
    [],
  )

  const finishTransformInteraction = useCallback(
    (operation: 'move' | 'resize' | 'rotate', options: { clearSnapLines?: boolean } = {}) => {
      document.body.style.cursor = ''
      if (options.clearSnapLines) {
        snapLinesRef.current = []
        setSnapLines([])
      }

      const finalTransforms = previewTransformsRef.current ?? itemTransforms
      if (transformsChanged(startTransformsRef.current, finalTransforms)) {
        flushSync(() => {
          onTransformEnd(finalTransforms, operation, startTransformsRef.current, previewTextUpdatesRef.current ?? undefined)
        })
      }

      resetInteractionState()
    },
    [itemTransforms, onTransformEnd, resetInteractionState, setSnapLines, transformsChanged],
  )

  const findItemAtPoint = useCallback(
    (canvasPoint: Point): string | null => {
      const canvasCenterX = projectSize.width / 2
      const canvasCenterY = projectSize.height / 2

      for (let i = items.length - 1; i >= 0; i--) {
        const item = items[i]
        if (!item) continue
        const transform = itemTransforms.get(item.id)
        if (!transform) continue

        const itemCenterX = canvasCenterX + transform.x
        const itemCenterY = canvasCenterY + transform.y

        const left = itemCenterX - transform.width / 2
        const right = itemCenterX + transform.width / 2
        const top = itemCenterY - transform.height / 2
        const bottom = itemCenterY + transform.height / 2

        if (
          canvasPoint.x >= left &&
          canvasPoint.x <= right &&
          canvasPoint.y >= top &&
          canvasPoint.y <= bottom
        ) {
          return item.id
        }
      }
      return null
    },
    [items, itemTransforms, projectSize],
  )

  const handleTranslateStart = useCallback(
    (e: React.MouseEvent) => {
      e.stopPropagation()
      e.preventDefault()
      if (translateBlocked) {
        if (onTranslateBlocked) {
          notifyOnBlockedMouseDragIntent(e, onTranslateBlocked)
        }
        return
      }

      const point = toCanvasPoint(e)
      const groupState = initializeGroupState(
        items.map((i) => i.id),
        itemTransforms,
        projectSize.width,
        projectSize.height,
      )

      groupStateRef.current = groupState
      startPointRef.current = point
      startTransformsRef.current = new Map(itemTransforms)
      setInteractionMode('translate')
      onTransformStart()
      document.body.style.cursor = 'move'

      let hasDragged = false
      const dragThreshold = 5
      const startScreenX = e.clientX
      const startScreenY = e.clientY

      let finished = false
      const cleanupListeners = () => {
        window.removeEventListener('mousemove', handleMouseMove)
        window.removeEventListener('mouseup', handleMouseUp)
        cancelInteractionRef.current = null
      }

      const handleMouseMove = (moveEvent: MouseEvent) => {
        if (finished) return
        if (!hasDragged) {
          const screenDeltaX = Math.abs(moveEvent.clientX - startScreenX)
          const screenDeltaY = Math.abs(moveEvent.clientY - startScreenY)
          if (screenDeltaX > dragThreshold || screenDeltaY > dragThreshold) {
            hasDragged = true
          }
        }

        const movePoint = toCanvasPoint(moveEvent)
        let deltaX = movePoint.x - point.x
        let deltaY = movePoint.y - point.y

        const { snappingEnabled } = useGizmoStore.getState()
        let snapLines: SnapLine[] = []
        if (snappingEnabled && !moveEvent.altKey) {
          const tentative = applyGroupTranslation(groupState, deltaX, deltaY)
          const tentativeBounds = calculateGroupBounds(
            tentative,
            projectSize.width,
            projectSize.height,
          )
          const { otherItemBounds } = useGizmoStore.getState()
          const snap = applyGroupTranslationSnapping(
            tentativeBounds,
            projectSize.width,
            projectSize.height,
            snapLinesRef.current,
            scale,
            otherItemBounds,
          )
          snapLines = snap.snapLines.filter((line) => line.type === 'vertical' ? deltaX !== 0 : deltaY !== 0)
          if (deltaX !== 0) deltaX += snap.deltaX
          if (deltaY !== 0) deltaY += snap.deltaY
        }
        snapLinesRef.current = snapLines
        setSnapLines(snapLines)

        const newTransforms = applyGroupTranslation(groupState, deltaX, deltaY)
        setPreviewTransforms(newTransforms)
      }

      const handleMouseUp = () => {
        if (finished) return
        finished = true
        cleanupListeners()
        document.body.style.cursor = ''
        snapLinesRef.current = []
        setSnapLines([])

        if (!hasDragged && onItemClick) {
          const clickedItemId = findItemAtPoint(point)
          if (clickedItemId) {
            suppressReleaseClick()
            resetInteractionState()
            onItemClick(clickedItemId)
            return
          }
        }

        suppressReleaseClick()
        finishTransformInteraction('move', { clearSnapLines: true })
      }

      cancelInteractionRef.current = (suppressNextRelease = false) => {
        if (finished) return
        finished = true
        cleanupListeners()
        if (suppressNextRelease) suppressPendingReleaseClick()
      }

      window.addEventListener('mousemove', handleMouseMove)
      window.addEventListener('mouseup', handleMouseUp)
    },
    [
      items,
      itemTransforms,
      projectSize,
      toCanvasPoint,
      onTransformStart,
      resetInteractionState,
      finishTransformInteraction,
      setPreviewTransforms,
      setSnapLines,
      onItemClick,
      findItemAtPoint,
      scale,
      translateBlocked,
      onTranslateBlocked,
    ],
  )

  const handleScaleStart = useCallback(
    (handle: GizmoHandle, e: React.MouseEvent) => {
      e.stopPropagation()
      e.preventDefault()

      const point = toCanvasPoint(e)
      const scaleStarts = new Map(itemTransforms)
      for (const item of items) {
        const initial = itemTransforms.get(item.id)
        if (initial) scaleStarts.set(item.id, prepareScaleStartTransform(initial, item, keyframesByItemId[item.id], undefined))
      }
      const groupState = initializeGroupState(
        items.map((i) => i.id),
        scaleStarts,
        projectSize.width,
        projectSize.height,
      )

      groupStateRef.current = groupState
      startPointRef.current = point
      startTransformsRef.current = new Map(itemTransforms)
      setInteractionMode('scale')
      onTransformStart()
      document.body.style.cursor = getScaleCursor(handle, groupRotation)

      let finished = false
      const cleanupListeners = () => {
        window.removeEventListener('mousemove', handleMouseMove)
        window.removeEventListener('mouseup', handleMouseUp)
        cancelInteractionRef.current = null
      }

      const handleMouseMove = (moveEvent: MouseEvent) => {
        if (finished) return
        const movePoint = toCanvasPoint(moveEvent)
        let scaleFactor = calculateGroupScaleFactor(groupState, point, movePoint)
        const maintainAspectRatio = !moveEvent.shiftKey

        const { snappingEnabled } = useGizmoStore.getState()
        let snapLines: SnapLine[] = []
        if (snappingEnabled && maintainAspectRatio && !moveEvent.altKey) {
          const tentative = applyGroupScale(
            groupState,
            scaleFactor,
            scaleFactor,
            projectSize.width,
            projectSize.height,
            true,
          )
          const tentativeBounds = calculateGroupBounds(
            tentative,
            projectSize.width,
            projectSize.height,
          )
          const snap = applyGroupScaleSnapping(
            tentativeBounds,
            groupState.groupCenter,
            groupState.groupBounds.width,
            groupState.groupBounds.height,
            projectSize.width,
            projectSize.height,
            snapLinesRef.current,
            scale,
          )
          scaleFactor = snap.scaleFactor
          snapLines = snap.snapLines
        }
        snapLinesRef.current = snapLines
        setSnapLines(snapLines)

        const newTransforms = applyGroupScale(
          groupState,
          scaleFactor,
          scaleFactor,
          projectSize.width,
          projectSize.height,
          maintainAspectRatio,
        )
        setPreviewTransforms(
          newTransforms,
          buildGroupScaledTextProperties(resolvedItems, groupState.itemTransforms, newTransforms),
        )
      }

      const handleMouseUp = () => {
        if (finished) return
        finished = true
        cleanupListeners()
        suppressReleaseClick()
        finishTransformInteraction('resize', { clearSnapLines: true })
      }

      cancelInteractionRef.current = (suppressNextRelease = false) => {
        if (finished) return
        finished = true
        cleanupListeners()
        if (suppressNextRelease) suppressPendingReleaseClick()
      }

      window.addEventListener('mousemove', handleMouseMove)
      window.addEventListener('mouseup', handleMouseUp)
    },
    [
      items,
      resolvedItems,
      keyframesByItemId,
      itemTransforms,
      projectSize,
      toCanvasPoint,
      onTransformStart,
      groupRotation,
      finishTransformInteraction,
      setPreviewTransforms,
      setSnapLines,
      scale,
    ],
  )

  const handleRotateStart = useCallback(
    (e: React.MouseEvent) => {
      e.stopPropagation()
      e.preventDefault()

      const point = toCanvasPoint(e)
      const groupState = initializeGroupState(
        items.map((i) => i.id),
        itemTransforms,
        projectSize.width,
        projectSize.height,
      )

      groupStateRef.current = groupState
      startPointRef.current = point
      startTransformsRef.current = new Map(itemTransforms)
      setInteractionMode('rotate')
      onTransformStart()
      document.body.style.cursor = 'crosshair'

      let previousDelta = 0
      let finished = false
      const cleanupListeners = () => {
        window.removeEventListener('mousemove', handleMouseMove)
        window.removeEventListener('mouseup', handleMouseUp)
        cancelInteractionRef.current = null
      }

      const handleMouseMove = (moveEvent: MouseEvent) => {
        if (finished) return
        const movePoint = toCanvasPoint(moveEvent)
        let rotationDelta = calculateGroupRotationDelta(groupState, point, movePoint, previousDelta)
        previousDelta = rotationDelta

        const { snappingEnabled } = useGizmoStore.getState()
        if (snappingEnabled && !moveEvent.altKey) {
          rotationDelta = Math.round(rotationDelta / 15) * 15
        }

        const newTransforms = applyGroupRotation(
          groupState,
          rotationDelta,
          projectSize.width,
          projectSize.height,
        )
        setPreviewTransforms(newTransforms)
      }

      const handleMouseUp = () => {
        if (finished) return
        finished = true
        cleanupListeners()
        suppressReleaseClick()
        finishTransformInteraction('rotate')
      }

      cancelInteractionRef.current = (suppressNextRelease = false) => {
        if (finished) return
        finished = true
        cleanupListeners()
        if (suppressNextRelease) suppressPendingReleaseClick()
      }

      window.addEventListener('mousemove', handleMouseMove)
      window.addEventListener('mouseup', handleMouseUp)
    },
    [
      items,
      itemTransforms,
      projectSize,
      toCanvasPoint,
      onTransformStart,
      finishTransformInteraction,
      setPreviewTransforms,
    ],
  )

  useEscapeCancel(
    interactionMode !== 'idle',
    useCallback(() => {
      cancelInteractionRef.current?.(true)
      setInteractionMode('idle')
      setPreviewTransforms(null)
      snapLinesRef.current = []
      setSnapLines([])
      groupStateRef.current = null
      startPointRef.current = null
      document.body.style.cursor = ''
    }, [setPreviewTransforms, setSnapLines]),
  )

  const isInteracting = interactionMode !== 'idle'

  return (
    <div
      className="absolute transition-opacity duration-150"
      style={{
        left: screenBounds.left,
        top: screenBounds.top,
        width: screenBounds.width,
        height: screenBounds.height,
        opacity: isPlaying ? 0 : 1,
        zIndex: 100,
        pointerEvents: 'auto',
      }}
      onMouseDown={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
    >
      <GizmoHandles
        bounds={screenBounds}
        rotation={groupRotation}
        isInteracting={isInteracting}
        onTranslateStart={handleTranslateStart}
        translateBlocked={translateBlocked}
        translateBlockedLabel={translateBlockedLabel}
        onScaleStart={handleScaleStart}
        onRotateStart={handleRotateStart}
      />
    </div>
  )
}
