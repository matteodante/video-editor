import { isNullLayer } from '@/shared/timeline/null-layer'
import { useMemo, useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { TimelineItem } from '@/types/timeline'
import type { CropSettings } from '@/types/transform'
import type { GizmoHandle, Transform, CoordinateParams } from '../types/gizmo'
import { useGizmoStore } from '../stores/gizmo-store'
import { useItemGizmoPreview } from '../stores/use-item-gizmo-preview'
import {
  resolveAnimatedCrop,
  useAnimatedTransform,
  useSessionEvaluatedItem,
} from '@/features/preview/deps/keyframes'
import { useKeyframesStore } from '@/features/preview/deps/timeline-store'
import { useEscapeCancel } from '../hooks/use-drag-interaction'
import { GizmoHandles } from './gizmo-handles'
import {
  getEffectiveScale,
  getDisplayAnchor,
  transformToScreenBounds,
  screenToCanvas,
  getScaleCursor,
} from '../utils/coordinate-transform'
import {
  attachWindowTransformInteraction,
  suppressPendingReleaseClick,
  suppressReleaseClick,
} from '../utils/gizmo-transform-interaction'
import { notifyOnBlockedMouseDragIntent } from '../utils/mouse-drag-intent'
import { getSourceDimensions, hasCornerPin } from '@/features/preview/deps/composition-runtime'
import { expandTextTransformForPreview } from '../utils/text-layout'
import {
  calculateMediaCropLayout,
  resolveCropSettings,
  resolveMediaCropFitMode,
} from '@/shared/utils/media-crop'
import {
  calculateCropFromDrag,
  clearCropPreview,
  cropHandleRect,
  sourceCropEdge,
  type CropEdge,
} from '../utils/crop-gizmo'
import { prepareScaleStartTransform } from '../utils/transform-calculations'

const CROP_EVAL_PROPERTIES = [
  'cropLeft',
  'cropRight',
  'cropTop',
  'cropBottom',
  'cropSoftness',
] as const

interface TransformGizmoProps {
  item: TimelineItem
  coordParams: CoordinateParams
  onTransformStart: () => void
  onTransformEnd: (
    transform: Transform,
    operation: 'move' | 'resize' | 'rotate' | 'anchor',
    startTransform: Transform,
  ) => void
  onCropEnd: (edge: CropEdge, ratio: number) => void
  isPlaying?: boolean
  translateBlocked?: boolean
  translateBlockedLabel?: string
  onTranslateBlocked?: () => void
}

export function TransformGizmo({
  item,
  coordParams,
  onTransformStart,
  onTransformEnd,
  onCropEnd,
  isPlaying = false,
  translateBlocked = false,
  translateBlockedLabel,
  onTranslateBlocked,
}: TransformGizmoProps) {
  const { activeGizmo, previewTransform, itemPreview } = useItemGizmoPreview(item.id, {
    imperativeTranslate: true,
  })
  const startTranslate = useGizmoStore((s) => s.startTranslate)
  const startScale = useGizmoStore((s) => s.startScale)
  const startRotate = useGizmoStore((s) => s.startRotate)
  const updateInteraction = useGizmoStore((s) => s.updateInteraction)
  const endInteraction = useGizmoStore((s) => s.endInteraction)
  const clearInteraction = useGizmoStore((s) => s.clearInteraction)
  const cancelInteraction = useGizmoStore((s) => s.cancelInteraction)
  const setPropertiesPreviewNew = useGizmoStore((s) => s.setPropertiesPreviewNew)
  const startAnchor = useGizmoStore((s) => s.startAnchor)
  const [activeCropEdge, setActiveCropEdge] = useState<CropEdge | null>(null)
  const cancelTransformInteractionRef = useRef<
    ((options?: { suppressNextRelease?: boolean }) => void) | null
  >(null)
  const cancelCropInteractionRef = useRef<((suppressNextRelease?: boolean) => void) | null>(null)
  const transformNodeRef = useRef<HTMLDivElement>(null)
  const acknowledgedHandoffRef = useRef<number | null>(null)

  const isTransformInteracting = activeGizmo?.itemId === item.id
  const isInteracting = isTransformInteracting || activeCropEdge !== null

  const { transform: animatedTransform, relativeFrame } = useAnimatedTransform(
    item,
    coordParams.projectSize,
  )
  const itemKeyframes = useKeyframesStore((state) => state.keyframesByItemId[item.id])

  const currentTransform = useMemo((): Transform => {
    if (isTransformInteracting && previewTransform) {
      return previewTransform
    }

    let baseTransform: Transform = {
      x: animatedTransform.x,
      y: animatedTransform.y,
      width: animatedTransform.width,
      height: animatedTransform.height,
      anchorX: animatedTransform.anchorX,
      anchorY: animatedTransform.anchorY,
      rotation: animatedTransform.rotation,
      flipHorizontal: animatedTransform.flipHorizontal ?? item.transform?.flipHorizontal,
      flipVertical: animatedTransform.flipVertical ?? item.transform?.flipVertical,
      opacity: animatedTransform.opacity,
      cornerRadius: animatedTransform.cornerRadius,
    }

    if (item.type === 'text' && itemPreview?.properties && !hasCornerPin(item.cornerPin)) {
      baseTransform = expandTextTransformForPreview(
        item,
        {
          ...baseTransform,
          anchorX: baseTransform.anchorX ?? baseTransform.width / 2,
          anchorY: baseTransform.anchorY ?? baseTransform.height / 2,
          cornerRadius: baseTransform.cornerRadius ?? 0,
        },
        itemPreview?.properties,
      )
    }

    const transformPreview = itemPreview?.transform
    if (transformPreview) {
      return { ...baseTransform, ...transformPreview }
    }

    return baseTransform
  }, [animatedTransform, isTransformInteracting, previewTransform, item, itemPreview])
  const renderedTransformRef = useRef(currentTransform)

  const syncTranslatePresentation = useCallback(
    (state: ReturnType<typeof useGizmoStore.getState>) => {
      const transformNode = transformNodeRef.current
      if (!transformNode) return

      const active = state.activeGizmo
      const handoff = state.presentationHandoff
      const liveTransform =
        active?.itemId === item.id && active.mode === 'translate'
          ? state.previewTransform
          : null
      const settlingTransform =
        !liveTransform && handoff?.itemId === item.id && handoff.mode === 'translate'
          ? handoff.finalTransform
          : null
      const interactionId = liveTransform
        ? active!.interactionId
        : settlingTransform
          ? handoff!.interactionId
          : null

      if (
        interactionId === null ||
        (!liveTransform && acknowledgedHandoffRef.current === interactionId)
      ) {
        transformNode.style.removeProperty('translate')
        return
      }
      if (liveTransform) acknowledgedHandoffRef.current = null

      const target = liveTransform ?? settlingTransform!
      const scale = getEffectiveScale(coordParams)
      const x = (target.x - renderedTransformRef.current.x) * scale
      const y = (target.y - renderedTransformRef.current.y) * scale
      if (!liveTransform && Math.abs(x) < 0.01 && Math.abs(y) < 0.01) {
        acknowledgedHandoffRef.current = interactionId
        transformNode.style.removeProperty('translate')
        requestAnimationFrame(() =>
          useGizmoStore.getState().completePresentationHandoff(interactionId),
        )
        return
      }
      transformNode.style.setProperty('translate', `${x}px ${y}px`)
    },
    [coordParams, item.id],
  )

  useLayoutEffect(() => {
    renderedTransformRef.current = currentTransform
    syncTranslatePresentation(useGizmoStore.getState())
  }, [currentTransform, syncTranslatePresentation])

  useEffect(
    () => useGizmoStore.subscribe(syncTranslatePresentation),
    [syncTranslatePresentation],
  )

  const sourceDimensions = useMemo(() => {
    if (item.type !== 'video' && item.type !== 'image' && item.type !== 'composition') return null
    return (
      getSourceDimensions(item) ?? {
        width: Math.max(1, currentTransform.width),
        height: Math.max(1, currentTransform.height),
      }
    )
  }, [currentTransform.height, currentTransform.width, item])

  const globalFrame = item.from + relativeFrame
  const cropSessionEvaluated = useSessionEvaluatedItem(
    sourceDimensions ? item.id : null,
    globalFrame,
    CROP_EVAL_PROPERTIES,
  )

  const animatedCrop = useMemo(() => {
    if (!sourceDimensions) return undefined
    void cropSessionEvaluated
    return resolveAnimatedCrop(
      item.crop,
      itemKeyframes,
      relativeFrame,
      sourceDimensions,
      globalFrame,
    )
  }, [cropSessionEvaluated, globalFrame, item.crop, itemKeyframes, relativeFrame, sourceDimensions])

  const currentCrop =
    itemPreview?.properties && 'crop' in itemPreview.properties
      ? itemPreview.properties.crop
      : animatedCrop
  const flipHorizontal = currentTransform.flipHorizontal ?? item.transform?.flipHorizontal ?? false
  const flipVertical = currentTransform.flipVertical ?? item.transform?.flipVertical ?? false

  const cropLayout = useMemo(() => {
    if (!sourceDimensions || hasCornerPin(item.cornerPin)) return null
    const fitMode = resolveMediaCropFitMode(
      item.type === 'video' || item.type === 'image'
        ? item
        : { type: item.type, transform: item.transform },
      currentTransform.aspectRatioLocked,
    )
    return calculateMediaCropLayout(
      sourceDimensions.width,
      sourceDimensions.height,
      currentTransform.width,
      currentTransform.height,
      currentCrop,
      fitMode,
    )
  }, [
    currentCrop,
    currentTransform.aspectRatioLocked,
    currentTransform.height,
    currentTransform.width,
    item,
    sourceDimensions,
  ])

  const screenBounds = useMemo(() => {
    const bounds = transformToScreenBounds(currentTransform, coordParams)

    if (item.type === 'shape') {
      const previewStroke = itemPreview?.properties?.strokeWidth
      const strokeWidth = previewStroke ?? item.strokeWidth ?? 0

      if (strokeWidth > 0) {
        const scale = coordParams.playerSize.width / coordParams.projectSize.width
        const screenStroke = strokeWidth * scale

        bounds.left -= screenStroke / 2
        bounds.top -= screenStroke / 2
        bounds.width += screenStroke
        bounds.height += screenStroke
      }
    }

    return bounds
  }, [currentTransform, coordParams, item, itemPreview])

  const pivot = getDisplayAnchor(currentTransform)
  const scale = getEffectiveScale(coordParams)
  const pivotX = (screenBounds.width - currentTransform.width * scale) / 2 + pivot.x * scale
  const pivotY = (screenBounds.height - currentTransform.height * scale) / 2 + pivot.y * scale

  const toCanvasPoint = useCallback(
    (e: React.MouseEvent | MouseEvent) => {
      return screenToCanvas(e.clientX, e.clientY, coordParams)
    },
    [coordParams],
  )

  const strokeWidth = item.type === 'shape' ? (item.strokeWidth ?? 0) : 0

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
      const startTransformSnapshot = { ...currentTransform }
      const interactionId = startTranslate(
        item.id,
        point,
        currentTransform,
        strokeWidth,
        item.type,
      )
      onTransformStart()
      document.body.style.cursor = 'move'

      cancelTransformInteractionRef.current = attachWindowTransformInteraction({
        toCanvasPoint,
        updateInteraction,
        startTransform: startTransformSnapshot,
        endInteraction,
        onTransformEnd,
        operation: 'move',
        afterFinish: () => {
          cancelTransformInteractionRef.current = null
          clearInteraction(interactionId)
        },
      })
    },
    [
      item.id,
      item.type,
      currentTransform,
      toCanvasPoint,
      startTranslate,
      updateInteraction,
      endInteraction,
      clearInteraction,
      onTransformStart,
      onTransformEnd,
      strokeWidth,
      translateBlocked,
      onTranslateBlocked,
    ],
  )

  const handleScaleStart = useCallback(
    (handle: GizmoHandle, e: React.MouseEvent) => {
      e.stopPropagation()
      e.preventDefault()
      const point = toCanvasPoint(e)
      const scaleStartTransform = prepareScaleStartTransform(
        currentTransform,
        item,
        itemKeyframes,
        itemPreview?.transform,
      )
      const startTransformSnapshot = { ...scaleStartTransform }
      const interactionId = startScale(
        item.id,
        handle,
        point,
        scaleStartTransform,
        item.type,
        item.transform?.aspectRatioLocked,
        strokeWidth,
      )
      onTransformStart()
      document.body.style.cursor = getScaleCursor(handle, currentTransform.rotation)

      cancelTransformInteractionRef.current = attachWindowTransformInteraction({
        toCanvasPoint,
        updateInteraction,
        startTransform: startTransformSnapshot,
        endInteraction,
        onTransformEnd,
        operation: 'resize',
        afterFinish: () => {
          cancelTransformInteractionRef.current = null
          requestAnimationFrame(() => {
            requestAnimationFrame(() => {
              clearInteraction(interactionId)
            })
          })
        },
      })
    },
    [
      item,
      itemKeyframes,
      itemPreview?.transform,
      currentTransform,
      toCanvasPoint,
      startScale,
      updateInteraction,
      endInteraction,
      clearInteraction,
      onTransformStart,
      onTransformEnd,
      strokeWidth,
    ],
  )

  const handlePivotStart = useCallback(
    (e: React.MouseEvent, operation: 'anchor' | 'rotate') => {
      e.stopPropagation()
      e.preventDefault()
      const point = toCanvasPoint(e)
      const startTransformSnapshot = { ...currentTransform }
      const interactionId = operation === 'anchor'
        ? startAnchor(item.id, point, currentTransform)
        : startRotate(item.id, point, currentTransform, strokeWidth, item.type)
      onTransformStart()
      document.body.style.cursor = operation === 'anchor' ? 'move' : 'crosshair'

      cancelTransformInteractionRef.current = attachWindowTransformInteraction({
        toCanvasPoint,
        updateInteraction,
        startTransform: startTransformSnapshot,
        endInteraction,
        onTransformEnd,
        operation,
        afterFinish: () => {
          cancelTransformInteractionRef.current = null
          requestAnimationFrame(() => {
            requestAnimationFrame(() => {
              clearInteraction(interactionId)
            })
          })
        },
      })
    },
    [
      item.id,
      item.type,
      currentTransform,
      toCanvasPoint,
      startRotate,
      startAnchor,
      updateInteraction,
      endInteraction,
      clearInteraction,
      onTransformStart,
      onTransformEnd,
      strokeWidth,
    ],
  )

  const handleCropStart = useCallback(
    (visibleEdge: CropEdge, e: React.MouseEvent) => {
      if (!cropLayout || !sourceDimensions) return
      e.stopPropagation()
      e.preventDefault()

      const startPoint = toCanvasPoint(e)
      const startCrop = resolveCropSettings(currentCrop)
      const edge = sourceCropEdge(visibleEdge, flipHorizontal, flipVertical)
      let latestCrop: CropSettings = startCrop
      let latestMouseEvent: MouseEvent | null = null
      let animationFrame: number | null = null
      let finished = false

      const updateFromEvent = (moveEvent: MouseEvent) => {
        const dragged = calculateCropFromDrag({
          edge,
          startCrop,
          startPoint,
          currentPoint: toCanvasPoint(moveEvent),
          rotation: currentTransform.rotation,
          flipHorizontal,
          flipVertical,
          mediaRect: cropLayout.mediaRect,
          sourceDimension:
            edge === 'left' || edge === 'right' ? sourceDimensions.width : sourceDimensions.height,
        })
        latestCrop = { ...dragged, refit: currentCrop?.refit }
        setPropertiesPreviewNew({ [item.id]: { crop: latestCrop } })
      }

      const flushLatestEvent = () => {
        if (animationFrame !== null) {
          cancelAnimationFrame(animationFrame)
          animationFrame = null
        }
        if (latestMouseEvent) {
          updateFromEvent(latestMouseEvent)
          latestMouseEvent = null
        }
      }

      const removeListeners = () => {
        window.removeEventListener('mousemove', handleMouseMove)
        window.removeEventListener('mouseup', handleMouseUp)
        window.removeEventListener('blur', handleBlur)
        cancelCropInteractionRef.current = null
      }

      const finish = (commit: boolean, suppressNextRelease = false) => {
        if (finished) return
        finished = true
        if (commit) {
          flushLatestEvent()
          suppressReleaseClick()
        } else {
          if (animationFrame !== null) cancelAnimationFrame(animationFrame)
          if (suppressNextRelease) suppressPendingReleaseClick()
        }
        removeListeners()
        document.body.style.cursor = ''
        setActiveCropEdge(null)

        try {
          if (commit && Math.abs(latestCrop[edge]! - startCrop[edge]) > 0.000001) {
            onCropEnd(edge, latestCrop[edge]!)
          }
        } finally {
          clearCropPreview(item.id, latestCrop)
        }
      }

      const handleMouseMove = (moveEvent: MouseEvent) => {
        latestMouseEvent = moveEvent
        if (animationFrame !== null) return
        animationFrame = requestAnimationFrame(() => {
          animationFrame = null
          if (!latestMouseEvent) return
          const eventToApply = latestMouseEvent
          latestMouseEvent = null
          updateFromEvent(eventToApply)
        })
      }
      const handleMouseUp = (upEvent: MouseEvent) => {
        latestMouseEvent = upEvent
        finish(true)
      }

      const handleBlur = () => finish(false)
      cancelCropInteractionRef.current = (suppressNextRelease = false) =>
        finish(false, suppressNextRelease)
      setActiveCropEdge(edge)
      onTransformStart()
      document.body.style.cursor = getScaleCursor(
        edge === 'left' ? 'w' : edge === 'right' ? 'e' : edge === 'top' ? 'n' : 's',
        currentTransform.rotation,
      )
      window.addEventListener('mousemove', handleMouseMove)
      window.addEventListener('mouseup', handleMouseUp)
      window.addEventListener('blur', handleBlur)
    },
    [
      cropLayout,
      currentCrop,
      currentTransform.rotation,
      flipHorizontal,
      flipVertical,
      item.id,
      onCropEnd,
      onTransformStart,
      setPropertiesPreviewNew,
      sourceDimensions,
      toCanvasPoint,
    ],
  )

  useEffect(
    () => () => {
      if (cancelTransformInteractionRef.current) {
        cancelTransformInteractionRef.current()
        if (useGizmoStore.getState().activeGizmo?.itemId === item.id) cancelInteraction()
      }
      cancelCropInteractionRef.current?.(false)
    },
    [item.id, cancelInteraction],
  )

  useEscapeCancel(
    isInteracting,
    useCallback(() => {
      if (cancelCropInteractionRef.current) {
        cancelCropInteractionRef.current(true)
        return
      }
      if (cancelTransformInteractionRef.current) {
        cancelTransformInteractionRef.current({ suppressNextRelease: true })
        cancelInteraction()
        return
      }
      cancelInteraction()
      document.body.style.cursor = ''
      suppressPendingReleaseClick()
    }, [cancelInteraction]),
  )

  return (
    <div
      ref={transformNodeRef}
      className="absolute transition-opacity duration-150"
      style={{
        left: screenBounds.left,
        top: screenBounds.top,
        width: screenBounds.width,
        height: screenBounds.height,
        transform: `rotate(${currentTransform.rotation}deg)`,
        transformOrigin: `${pivotX}px ${pivotY}px`,
        opacity: isPlaying ? 0 : 1,
        zIndex: 100,
        pointerEvents: 'auto',
      }}
      onMouseDown={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
    >
      {isNullLayer(item) && (
        <div className="pointer-events-none absolute inset-0" data-testid="null-controller-gizmo">
          <div className="absolute left-1/2 top-0 h-full w-px -translate-x-1/2 bg-primary/70" />
          <div className="absolute left-0 top-1/2 h-px w-full -translate-y-1/2 bg-primary/70" />
          <div className="absolute left-1/2 top-1/2 h-3 w-3 -translate-x-1/2 -translate-y-1/2 rotate-45 border border-primary bg-background/80" />
        </div>
      )}
      <GizmoHandles
        bounds={screenBounds}
        rotation={currentTransform.rotation}
        isInteracting={isInteracting}
        isMask={item.type === 'shape' && item.isMask}
        onTranslateStart={handleTranslateStart}
        translateBlocked={translateBlocked}
        translateBlockedLabel={translateBlockedLabel}
        onScaleStart={handleScaleStart}
        onRotateStart={(event) => handlePivotStart(event, 'rotate')}
        cropRect={
          cropLayout
            ? cropHandleRect(
                cropLayout.cropViewportRect,
                currentTransform,
                flipHorizontal,
                flipVertical,
                getEffectiveScale(coordParams),
              )
            : undefined
        }
        onCropStart={cropLayout ? handleCropStart : undefined}
      />
      <button
        type="button"
        aria-label="Move anchor point"
        title="Move anchor point"
        data-testid="anchor-point-handle"
        className="absolute h-3 w-3 -translate-x-1/2 -translate-y-1/2 cursor-move rounded-full border border-primary bg-background shadow-[0_0_0_1px_rgba(0,0,0,0.45)]"
        style={{
          // Above the translate surface in DOM order, below resize and crop handles.
          zIndex: 101,
          left: pivotX,
          top: pivotY,
        }}
        onMouseDown={(event) => handlePivotStart(event, 'anchor')}
      >
        <span className="pointer-events-none absolute left-1/2 top-[-3px] h-[16px] w-px -translate-x-1/2 bg-primary" />
        <span className="pointer-events-none absolute left-[-3px] top-1/2 h-px w-[16px] -translate-y-1/2 bg-primary" />
      </button>
    </div>
  )
}
