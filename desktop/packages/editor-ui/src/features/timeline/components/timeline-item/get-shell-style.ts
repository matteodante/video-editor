import type { CSSProperties } from 'react'
import { DRAG_OPACITY } from '../../constants'
import { dragOffsetRef, dragPreviewOffsetByItemRef } from '../../hooks/use-timeline-drag'

interface ShellStyleSignals {
  itemId: string
  isBeingDragged: boolean
  isAltDrag: boolean
  isDragging: boolean
  dragOffset: { x: number; y: number }
  shouldDimForDrag: boolean
  itemDisabled?: boolean
  trackHidden: boolean
  trackLocked: boolean
  isCompactShell: boolean
}

function resolveShellDragTransform({
  itemId,
  isBeingDragged,
  isAltDrag,
  isDragging,
  dragOffset,
}: ShellStyleSignals): CSSProperties['transform'] {
  if (!isBeingDragged || isAltDrag) return undefined

  const offset = isDragging
    ? dragOffset
    : (dragPreviewOffsetByItemRef.current[itemId] ?? dragOffsetRef.current)

  return `translate(${offset.x}px, ${offset.y}px)`
}

function resolveShellOpacity({
  shouldDimForDrag,
  itemDisabled,
  trackHidden,
  trackLocked,
}: ShellStyleSignals): CSSProperties['opacity'] {
  if (shouldDimForDrag) return DRAG_OPACITY
  if (trackHidden) return 0.3
  if (itemDisabled) return 0.38
  if (trackLocked) return 0.6
  return 1
}

export function getTimelineItemShellStyle(signals: ShellStyleSignals): CSSProperties {
  const { isBeingDragged, isCompactShell } = signals

  return {
    transform: resolveShellDragTransform(signals),
    opacity: resolveShellOpacity(signals),
    pointerEvents: isBeingDragged ? 'none' : 'auto',
    zIndex: isBeingDragged ? 50 : undefined,
    transition: isBeingDragged ? 'none' : undefined,
    contain: isCompactShell ? 'layout style' : 'layout style paint',
    contentVisibility: isCompactShell ? 'visible' : 'auto',
  }
}
