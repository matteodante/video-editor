import { memo, useCallback, useMemo, useState, useRef, useEffect, useLayoutEffect } from 'react'
import type { Transition } from '@/types/transition'
import { useShallow } from 'zustand/react/shallow'
import { perfMarkRender } from '@/shared/logging/perf-marks'
import { useTimelineSettingsStore } from '../stores/timeline-settings-store'
import { removeTransition, updateTransition } from '../stores/timeline-actions'
import { useItemsStore } from '../stores/items-store'
import { useRollingEditPreviewStore } from '../stores/rolling-edit-preview-store'
import { useRippleEditPreviewStore } from '../stores/ripple-edit-preview-store'
import { useSlideEditPreviewStore } from '../stores/slide-edit-preview-store'
import { useTransitionBreakPreviewStore } from '../stores/transition-break-preview-store'
import { useTrackPushPreviewStore } from '../stores/track-push-preview-store'
import { useSelectionStore } from '@/shared/state/selection'
import {
  TRANSITION_DRAG_MIME,
  useTransitionDragStore,
  type DraggedTransitionDescriptor,
} from '@/shared/state/transition-drag'
import { useTimelineCommittedZoomContext } from '../contexts/timeline-zoom-context'
import { useZoomStore } from '../stores/zoom-store'
import { useTransitionResize } from '../hooks/use-transition-resize'
import { dragOffsetRef } from '../hooks/use-timeline-drag'
import type { SelectionState, SelectionActions } from '@/shared/state/selection'
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuTrigger,
} from '@/components/ui/context-menu'
import { cn } from '@/shared/ui/cn'
import { EDITOR_LAYOUT_CSS_VALUES } from '@/config/editor-layout'
import { Trash2 } from 'lucide-react'
import {
  applyPreviewGeometryToClip,
  getTransitionBridgeBounds,
  type PreviewGeometry,
} from '../utils/transition-preview-geometry'
import { useLinkedEditPreviewStore } from '../stores/linked-edit-preview-store'

interface TransitionItemProps {
  transition: Transition
  trackHidden?: boolean
}

const BRIDGE_SELECT_SIDE_INSET = 6
const CUT_PASS_THROUGH_ZONE = 24

interface TransitionPositionInputs {
  leftClip: PreviewGeometry
  rightClip: PreviewGeometry
  previewDuration: number
  alignment: number | undefined
  fps: number
}

interface TransitionPixelPosition {
  left: number
  width: number
  cutOffset: number
}

function frameToPixelsAtScale(frame: number, fps: number, pixelsPerSecond: number): number {
  return fps > 0 ? (frame / fps) * pixelsPerSecond : 0
}

function getTransitionPixelPosition(
  inputs: TransitionPositionInputs,
  pixelsPerSecond: number,
): TransitionPixelPosition {
  const { leftClip, rightClip, previewDuration, alignment, fps } = inputs
  const bridge = getTransitionBridgeBounds(
    leftClip.from,
    leftClip.durationInFrames,
    rightClip.from,
    previewDuration,
    alignment,
  )
  const bridgeRight = frameToPixelsAtScale(bridge.rightFrame, fps, pixelsPerSecond)
  const bridgeLeft = frameToPixelsAtScale(bridge.leftFrame, fps, pixelsPerSecond)
  const naturalWidth = bridgeRight - bridgeLeft
  const leftEnd = leftClip.from + leftClip.durationInFrames
  const leftClipStart = Math.round(frameToPixelsAtScale(leftClip.from, fps, pixelsPerSecond))
  const rightClipEnd = Math.round(
    frameToPixelsAtScale(rightClip.from + rightClip.durationInFrames, fps, pixelsPerSecond),
  )
  const cutFrame = Math.abs(leftEnd - rightClip.from) <= 1 ? rightClip.from : leftEnd
  const cutPx = Math.round(frameToPixelsAtScale(cutFrame, fps, pixelsPerSecond))

  const minWidth = 10
  const maxVisualWidth = Math.max(naturalWidth, rightClipEnd - leftClipStart)
  const effectiveWidth = Math.min(Math.max(naturalWidth, minWidth), maxVisualWidth)
  const centeredLeft =
    naturalWidth >= effectiveWidth
      ? bridgeLeft
      : Math.round((bridgeLeft + bridgeRight) / 2 - effectiveWidth / 2)
  const left = Math.min(Math.max(centeredLeft, leftClipStart), rightClipEnd - effectiveWidth)

  return {
    left,
    width: effectiveWidth,
    cutOffset: cutPx - left,
  }
}

function getTransitionSelectGeometry(position: TransitionPixelPosition) {
  const leftSelectWidth = Math.max(
    0,
    position.cutOffset - CUT_PASS_THROUGH_ZONE / 2 - BRIDGE_SELECT_SIDE_INSET,
  )
  const rightSelectLeft = Math.min(
    position.width - BRIDGE_SELECT_SIDE_INSET,
    position.cutOffset + CUT_PASS_THROUGH_ZONE / 2,
  )
  const rightSelectWidth = Math.max(0, position.width - BRIDGE_SELECT_SIDE_INSET - rightSelectLeft)
  return { leftSelectWidth, rightSelectLeft, rightSelectWidth }
}

function applyTransitionPixelPosition(
  container: HTMLDivElement,
  position: TransitionPixelPosition,
) {
  const selectGeometry = getTransitionSelectGeometry(position)
  container.style.left = `${position.left}px`
  container.style.width = `${position.width}px`
  container.style.setProperty(
    '--transition-left-select-width',
    `${selectGeometry.leftSelectWidth}px`,
  )
  container.style.setProperty(
    '--transition-right-select-left',
    `${selectGeometry.rightSelectLeft}px`,
  )
  container.style.setProperty(
    '--transition-right-select-width',
    `${selectGeometry.rightSelectWidth}px`,
  )
}

function readDraggedTransitionDescriptor(
  event: React.DragEvent,
): DraggedTransitionDescriptor | null {
  const cached = useTransitionDragStore.getState().draggedTransition
  if (cached) return cached

  const raw = event.dataTransfer.getData(TRANSITION_DRAG_MIME)
  if (!raw) return null

  try {
    const parsed = JSON.parse(raw) as Partial<DraggedTransitionDescriptor>
    if (typeof parsed.presentation !== 'string') return null
    return {
      presentation: parsed.presentation,
      direction: parsed.direction,
    }
  } catch {
    return null
  }
}

export const TransitionItem = memo(function TransitionItem({
  transition,
  trackHidden = false,
}: TransitionItemProps) {
  perfMarkRender('TransitionItem')
  const { pixelsPerSecond } = useTimelineCommittedZoomContext()
  const fps = useTimelineSettingsStore((s) => s.fps)

  const leftClip = useItemsStore(
    useCallback((s) => s.itemById[transition.leftClipId], [transition.leftClipId]),
  )
  const rightClip = useItemsStore(
    useCallback((s) => s.itemById[transition.rightClipId], [transition.rightClipId]),
  )

  const isSelected = useSelectionStore(
    useCallback((s: SelectionState) => s.selectedTransitionId === transition.id, [transition.id]),
  )
  const selectTransition = useSelectionStore((s: SelectionActions) => s.selectTransition)

  const { isResizing, handleResizeStart, previewDuration } = useTransitionResize(transition)

  const rollingPreview = useRollingEditPreviewStore(
    useShallow(
      useCallback(
        (s) => {
          const touches =
            s.trimmedItemId === transition.leftClipId ||
            s.trimmedItemId === transition.rightClipId ||
            s.neighborItemId === transition.leftClipId ||
            s.neighborItemId === transition.rightClipId

          if (!touches) {
            return {
              trimmedItemId: null as string | null,
              neighborItemId: null as string | null,
              handle: null as 'start' | 'end' | null,
              delta: 0,
            }
          }

          return {
            trimmedItemId: s.trimmedItemId,
            neighborItemId: s.neighborItemId,
            handle: s.handle,
            delta: s.neighborDelta,
          }
        },
        [transition.leftClipId, transition.rightClipId],
      ),
    ),
  )

  const slidePreview = useSlideEditPreviewStore(
    useShallow(
      useCallback(
        (s) => {
          const touches =
            s.itemId === transition.leftClipId ||
            s.itemId === transition.rightClipId ||
            s.leftNeighborId === transition.leftClipId ||
            s.leftNeighborId === transition.rightClipId ||
            s.rightNeighborId === transition.leftClipId ||
            s.rightNeighborId === transition.rightClipId

          if (!touches) {
            return {
              itemId: null as string | null,
              leftNeighborId: null as string | null,
              rightNeighborId: null as string | null,
              delta: 0,
            }
          }

          return {
            itemId: s.itemId,
            leftNeighborId: s.leftNeighborId,
            rightNeighborId: s.rightNeighborId,
            delta: s.slideDelta,
          }
        },
        [transition.leftClipId, transition.rightClipId],
      ),
    ),
  )

  const ripplePreview = useRippleEditPreviewStore(
    useShallow(
      useCallback(
        (s) => {
          const leftDownstream = s.downstreamItemIds.has(transition.leftClipId)
          const rightDownstream = s.downstreamItemIds.has(transition.rightClipId)
          const touches =
            s.trimmedItemId === transition.leftClipId ||
            s.trimmedItemId === transition.rightClipId ||
            leftDownstream ||
            rightDownstream

          if (!touches) {
            return {
              trimmedItemId: null as string | null,
              delta: 0,
              leftDownstream: false,
              rightDownstream: false,
            }
          }

          return {
            trimmedItemId: s.trimmedItemId,
            delta: s.delta,
            leftDownstream,
            rightDownstream,
          }
        },
        [transition.leftClipId, transition.rightClipId],
      ),
    ),
  )

  const isHiddenForBreakPreview = useTransitionBreakPreviewStore(
    useCallback(
      (s) =>
        (s.itemId === transition.leftClipId && s.handle === 'end') ||
        (s.itemId === transition.rightClipId && s.handle === 'start'),
      [transition.leftClipId, transition.rightClipId],
    ),
  )

  const leftLinkedEditPreview = useLinkedEditPreviewStore(
    useShallow(
      useCallback(
        (s) => {
          const update = s.updatesById[transition.leftClipId]
          if (!update) return null
          return {
            from: update.from,
            durationInFrames: update.durationInFrames,
            hidden: update.hidden,
          }
        },
        [transition.leftClipId],
      ),
    ),
  )
  const rightLinkedEditPreview = useLinkedEditPreviewStore(
    useShallow(
      useCallback(
        (s) => {
          const update = s.updatesById[transition.rightClipId]
          if (!update) return null
          return {
            from: update.from,
            durationInFrames: update.durationInFrames,
            hidden: update.hidden,
          }
        },
        [transition.rightClipId],
      ),
    ),
  )

  const trackPushLeft = useTrackPushPreviewStore(
    useShallow(
      useCallback(
        (s) =>
          s.shiftedItemIds.has(transition.leftClipId)
            ? { delta: s.delta, isShifted: true as const }
            : undefined,
        [transition.leftClipId],
      ),
    ),
  )
  const trackPushRight = useTrackPushPreviewStore(
    useShallow(
      useCallback(
        (s) =>
          s.shiftedItemIds.has(transition.rightClipId)
            ? { delta: s.delta, isShifted: true as const }
            : undefined,
        [transition.rightClipId],
      ),
    ),
  )

  const [hoveredEdge, setHoveredEdge] = useState<'left' | 'right' | null>(null)
  const [isBridgeHovered, setIsBridgeHovered] = useState(false)

  const containerRef = useRef<HTMLDivElement>(null)
  const rafIdRef = useRef<number | null>(null)
  const draggedSide = useSelectionStore(
    useCallback(
      (state: SelectionState): 'left' | 'right' | null => {
        if (!state.dragState?.isDragging) {
          return null
        }

        const draggedItemIdSet =
          state.dragState.draggedItemIdSet ?? new Set(state.dragState.draggedItemIds)
        if (draggedItemIdSet.has(transition.leftClipId)) return 'left'
        if (draggedItemIdSet.has(transition.rightClipId)) return 'right'
        return null
      },
      [transition.leftClipId, transition.rightClipId],
    ),
  )

  const positionShiftXRef = useRef(0)
  positionShiftXRef.current =
    draggedSide === 'left' && leftClip && leftLinkedEditPreview?.from != null
      ? frameToPixelsAtScale(leftLinkedEditPreview.from - leftClip.from, fps, pixelsPerSecond)
      : draggedSide === 'right' && rightClip && rightLinkedEditPreview?.from != null
        ? frameToPixelsAtScale(rightLinkedEditPreview.from - rightClip.from, fps, pixelsPerSecond)
        : 0

  useEffect(() => {
    const container = containerRef.current
    const updateDragOffset = () => {
      if (!container) return
      const offset = dragOffsetRef.current
      const x = offset.x - positionShiftXRef.current
      container.style.transform = `translate(${x}px, ${offset.y}px)`
      rafIdRef.current = requestAnimationFrame(updateDragOffset)
    }

    if (!draggedSide) {
      if (rafIdRef.current) {
        cancelAnimationFrame(rafIdRef.current)
        rafIdRef.current = null
      }
      if (container) {
        container.style.transform = ''
      }
      return
    }

    rafIdRef.current = requestAnimationFrame(updateDragOffset)

    return () => {
      if (rafIdRef.current) {
        cancelAnimationFrame(rafIdRef.current)
        rafIdRef.current = null
      }
      if (container) {
        container.style.transform = ''
      }
    }
  }, [draggedSide])
  const effectiveLeftClip = useMemo(() => {
    if (!leftClip) return null
    if (leftLinkedEditPreview?.hidden) return null
    return applyPreviewGeometryToClip(leftClip.id, leftClip.from, leftClip.durationInFrames, {
      rolling: rollingPreview,
      slide: slidePreview,
      ripple: {
        trimmedItemId: ripplePreview.trimmedItemId,
        delta: ripplePreview.delta,
        isDownstream: ripplePreview.leftDownstream,
      },
      linkedEdit: leftLinkedEditPreview,
      trackPush: trackPushLeft,
    })
  }, [leftClip, rollingPreview, slidePreview, ripplePreview, leftLinkedEditPreview, trackPushLeft])

  const effectiveRightClip = useMemo(() => {
    if (!rightClip) return null
    if (rightLinkedEditPreview?.hidden) return null
    return applyPreviewGeometryToClip(rightClip.id, rightClip.from, rightClip.durationInFrames, {
      rolling: rollingPreview,
      slide: slidePreview,
      ripple: {
        trimmedItemId: ripplePreview.trimmedItemId,
        delta: ripplePreview.delta,
        isDownstream: ripplePreview.rightDownstream,
      },
      linkedEdit: rightLinkedEditPreview,
      trackPush: trackPushRight,
    })
  }, [
    rightClip,
    rollingPreview,
    slidePreview,
    ripplePreview,
    rightLinkedEditPreview,
    trackPushRight,
  ])

  const positionInputs = useMemo<TransitionPositionInputs | null>(() => {
    if (!effectiveLeftClip || !effectiveRightClip) return null
    return {
      leftClip: effectiveLeftClip,
      rightClip: effectiveRightClip,
      previewDuration,
      alignment: transition.alignment,
      fps,
    }
  }, [effectiveLeftClip, effectiveRightClip, previewDuration, transition.alignment, fps])
  const position = useMemo(
    () => (positionInputs ? getTransitionPixelPosition(positionInputs, pixelsPerSecond) : null),
    [pixelsPerSecond, positionInputs],
  )
  const committedPositionInputsRef = useRef(positionInputs)

  useLayoutEffect(() => {
    committedPositionInputsRef.current = positionInputs
    const container = containerRef.current
    if (!container || !positionInputs) return
    applyTransitionPixelPosition(
      container,
      getTransitionPixelPosition(positionInputs, useZoomStore.getState().pixelsPerSecond),
    )
  }, [positionInputs])

  useEffect(() => {
    return useZoomStore.subscribe((state, previousState) => {
      if (state.pixelsPerSecond === previousState.pixelsPerSecond) return
      const container = containerRef.current
      const inputs = committedPositionInputsRef.current
      if (!container || !inputs) return
      applyTransitionPixelPosition(
        container,
        getTransitionPixelPosition(inputs, state.pixelsPerSecond),
      )
    })
  }, [])

  const durationSec = useMemo(() => {
    return (previewDuration / fps).toFixed(1)
  }, [previewDuration, fps])
  const draggedTransition = useTransitionDragStore((s) => s.draggedTransition)
  const dragPreviewMatches = useTransitionDragStore(
    useCallback((s) => s.preview?.existingTransitionId === transition.id, [transition.id]),
  )

  const handleClick = useCallback(
    (e: React.MouseEvent) => {
      e.stopPropagation()
      if (!isResizing) {
        selectTransition(transition.id)
      }
    },
    [transition.id, selectTransition, isResizing],
  )

  const stopEvent = useCallback((e: React.MouseEvent) => {
    e.preventDefault()
    e.stopPropagation()
  }, [])

  const handleMouseDown = useCallback((e: React.MouseEvent) => {
    e.stopPropagation()
  }, [])

  const handleResizeMouseDown = useCallback(
    (e: React.MouseEvent, handle: 'left' | 'right') => {
      selectTransition(transition.id)
      handleResizeStart(e, handle)
    },
    [handleResizeStart, selectTransition, transition.id],
  )

  const handleDelete = useCallback(() => {
    removeTransition(transition.id)
  }, [transition.id])

  const handleDragOver = useCallback(
    (e: React.DragEvent<HTMLDivElement>) => {
      const dragDescriptor = readDraggedTransitionDescriptor(e)
      if (!dragDescriptor || !draggedTransition) return

      e.preventDefault()
      e.stopPropagation()
      e.dataTransfer.dropEffect = 'copy'
      const dragState = useTransitionDragStore.getState()
      dragState.setInvalidHint(null)
      dragState.setPreview({
        leftClipId: transition.leftClipId,
        rightClipId: transition.rightClipId,
        durationInFrames: transition.durationInFrames,
        alignment: transition.alignment ?? 0.5,
        existingTransitionId: transition.id,
      })
    },
    [draggedTransition, transition],
  )

  const handleDragLeave = useCallback(() => {
    const dragState = useTransitionDragStore.getState()
    if (dragState.preview?.existingTransitionId === transition.id) {
      dragState.clearPreview()
    }
    dragState.setInvalidHint(null)
  }, [transition.id])

  const handleDrop = useCallback(
    (e: React.DragEvent<HTMLDivElement>) => {
      const dragDescriptor = readDraggedTransitionDescriptor(e)
      if (!dragDescriptor) return

      e.preventDefault()
      e.stopPropagation()
      updateTransition(transition.id, {
        presentation: dragDescriptor.presentation,
        direction: dragDescriptor.direction,
      })
      useTransitionDragStore.getState().clearDrag()
    },
    [transition.id],
  )

  if (!position || !effectiveLeftClip || !effectiveRightClip || isHiddenForBreakPreview) {
    return null
  }

  const presentationLabel =
    transition.presentation?.charAt(0).toUpperCase() + transition.presentation?.slice(1) || 'Fade'

  const cursor = hoveredEdge ? 'ew-resize' : 'pointer'
  const showOrangeBridge = isSelected || isBridgeHovered || hoveredEdge !== null
  const rawAlignment = transition.alignment
  const alignment =
    typeof rawAlignment === 'number' && Number.isFinite(rawAlignment)
      ? Math.max(0, Math.min(1, rawAlignment))
      : 0.5
  const showLeftResizeHandle = alignment > 0
  const showRightResizeHandle = alignment < 1
  const { leftSelectWidth, rightSelectLeft, rightSelectWidth } =
    getTransitionSelectGeometry(position)

  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>
        <div
          ref={containerRef}
          data-transition-id={transition.id}
          className={cn(
            'absolute inset-y-0 overflow-visible rounded-sm pointer-events-none',
            isSelected && 'ring-2 ring-inset ring-orange-400',
            dragPreviewMatches && 'ring-2 ring-inset ring-amber-300',
            isResizing && 'ring-2 ring-inset ring-purple-400',
          )}
          style={
            {
              left: `${position.left}px`,
              width: `${position.width}px`,
              '--transition-left-select-width': `${leftSelectWidth}px`,
              '--transition-right-select-left': `${rightSelectLeft}px`,
              '--transition-right-select-width': `${rightSelectWidth}px`,
              top: `calc(${EDITOR_LAYOUT_CSS_VALUES.timelineClipLabelRowHeight} + 1px)`,
              bottom: '1px',
              zIndex: isResizing ? 50 : 10,
              opacity: trackHidden ? 0.3 : undefined,
              cursor: isResizing ? 'ew-resize' : undefined,
            } as React.CSSProperties
          }
          title={`${presentationLabel} (${durationSec}s)`}
        >
          <div
            className={cn(
              'pointer-events-none relative h-full w-full rounded-sm border transition-colors',
              showOrangeBridge
                ? 'border-orange-400/90 bg-orange-500/10 shadow-[0_0_0_1px_rgba(251,146,60,0.18)]'
                : 'border-slate-100/80 shadow-[0_0_0_1px_rgba(248,250,252,0.1)]',
            )}
          >
            <div className="absolute inset-x-0 top-0 h-px bg-slate-50/70" />
            <div className="absolute inset-x-0 bottom-0 h-px bg-slate-900/15" />
          </div>

          {leftSelectWidth > 0 && (
            <div
              className="absolute inset-y-0 pointer-events-auto"
              style={{
                left: `${BRIDGE_SELECT_SIDE_INSET}px`,
                width: 'var(--transition-left-select-width)',
                cursor: isResizing ? 'ew-resize' : cursor,
              }}
              onMouseEnter={() => setIsBridgeHovered(true)}
              onMouseLeave={() => setIsBridgeHovered(false)}
              onMouseDown={handleMouseDown}
              onClick={handleClick}
              onDragOver={handleDragOver}
              onDragLeave={handleDragLeave}
              onDrop={handleDrop}
            />
          )}

          {rightSelectWidth > 0 && (
            <div
              className="absolute inset-y-0 pointer-events-auto"
              style={{
                left: 'var(--transition-right-select-left)',
                width: 'var(--transition-right-select-width)',
                cursor: isResizing ? 'ew-resize' : cursor,
              }}
              onMouseEnter={() => setIsBridgeHovered(true)}
              onMouseLeave={() => setIsBridgeHovered(false)}
              onMouseDown={handleMouseDown}
              onClick={handleClick}
              onDragOver={handleDragOver}
              onDragLeave={handleDragLeave}
              onDrop={handleDrop}
            />
          )}

          {draggedTransition && (
            <div
              className="absolute inset-0 pointer-events-auto"
              data-transition-hit-zone="bridge-drop"
              style={{ cursor: 'copy' }}
              onMouseEnter={() => setIsBridgeHovered(true)}
              onMouseLeave={() => setIsBridgeHovered(false)}
              onDragOver={handleDragOver}
              onDragLeave={handleDragLeave}
              onDrop={handleDrop}
            />
          )}

          {showLeftResizeHandle && (
            <div
              className="absolute left-0 top-0 bottom-0 w-2 cursor-ew-resize rounded-l pointer-events-auto"
              data-transition-hit-zone="left-edge"
              onMouseEnter={() => {
                setHoveredEdge('left')
                setIsBridgeHovered(true)
              }}
              onMouseLeave={() => {
                if (!isResizing) setHoveredEdge(null)
                setIsBridgeHovered(false)
              }}
              onMouseDown={(e) => handleResizeMouseDown(e, 'left')}
              onMouseUp={stopEvent}
              onClick={stopEvent}
            />
          )}

          {showRightResizeHandle && (
            <div
              className="absolute right-0 top-0 bottom-0 w-2 cursor-ew-resize rounded-r pointer-events-auto"
              data-transition-hit-zone="right-edge"
              onMouseEnter={() => {
                setHoveredEdge('right')
                setIsBridgeHovered(true)
              }}
              onMouseLeave={() => {
                if (!isResizing) setHoveredEdge(null)
                setIsBridgeHovered(false)
              }}
              onMouseDown={(e) => handleResizeMouseDown(e, 'right')}
              onMouseUp={stopEvent}
              onClick={stopEvent}
            />
          )}
        </div>
      </ContextMenuTrigger>

      <ContextMenuContent>
        <ContextMenuItem onClick={handleDelete} className="text-destructive">
          <Trash2 className="w-4 h-4 mr-2" />
          Remove Transition
        </ContextMenuItem>
      </ContextMenuContent>
    </ContextMenu>
  )
})
