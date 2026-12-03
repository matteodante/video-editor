import type { BezierControlPoints, KeyframeRef } from '@/types/keyframe'
import type { BlockedFrameRange } from '../../utils/transition-region'
import type { KeyframeMarqueeRect } from '../keyframe-marquee'
import type {
  GraphBezierHandle,
  GraphDragState,
  GraphKeyframePoint,
  GraphPadding,
  GraphViewport,
} from './types'

export const DRAG_THRESHOLD = 3

export const SNAP_THRESHOLD_PX = 8
export const FRAME_ZOOM_IN_FACTOR = 0.8
export const FRAME_ZOOM_OUT_FACTOR = 1.25

export interface DragStartState {
  mouseX: number
  mouseY: number
  initialFrame: number
  initialValue: number
  boundingRect: DOMRect
  pointerId: number
  point: GraphKeyframePoint
  initialKeyframeStates: Map<
    string,
    {
      itemId: string
      property: GraphKeyframePoint['property']
      frame: number
      value: number
      minValue: number
      maxValue: number
    }
  >
  duplicateOnCommit: boolean
}

export interface AdjacentSegmentInfo {
  keyframeId: string
  itemId: string
  property: GraphKeyframePoint['property']
  handleType: 'in' | 'out'
  startPoint: GraphKeyframePoint
  endPoint: GraphKeyframePoint
  initialBezier: BezierControlPoints
  initialLength: number
}

export interface BezierDragStartState {
  mouseX: number
  mouseY: number
  boundingRect: DOMRect
  pointerId: number
  handle: GraphBezierHandle
  startPoint: GraphKeyframePoint
  endPoint: GraphKeyframePoint
  initialBezier: BezierControlPoints
  adjacent: AdjacentSegmentInfo | null
  midPoint: { x: number; y: number }
}

export type MarqueeMode = 'replace' | 'add' | 'toggle'

export interface MarqueeState {
  pointerId: number
  startX: number
  startY: number
  currentX: number
  currentY: number
  mode: MarqueeMode
  baseSelection: Set<string>
  started: boolean
}

export interface UseGraphInteractionOptions {
  viewport: GraphViewport
  padding: GraphPadding
  points: GraphKeyframePoint[]
  selectedKeyframeIds: Set<string>
  maxFrame?: number
  minValue?: number
  maxValue?: number
  onViewportChange?: (viewport: GraphViewport) => void
  onSelectionChange?: (keyframeIds: Set<string>) => void
  onBackgroundClick?: () => void
  onKeyframeMove?: (ref: KeyframeRef, newFrame: number, newValue: number) => void
  onDuplicateKeyframes?: (
    entries: Array<{ ref: KeyframeRef; frame: number; value: number }>,
  ) => void
  constrainFrameDelta?: (deltaFrames: number, draggedKeyframeIds: string[]) => number
  onBezierHandleMove?: (ref: KeyframeRef, bezier: BezierControlPoints) => void
  onDragStart?: () => void
  onDragEnd?: () => void
  snapEnabled?: boolean
  snapFrameTargets?: number[]
  snapValueTargets?: number[]
  blockedFrameRanges?: BlockedFrameRange[]
  disabled?: boolean
}

export interface UseGraphInteractionReturn {
  dragState: GraphDragState | null
  isDragging: boolean
  previewValues: Record<string, { frame: number; value: number }> | null
  draggingHandle: { keyframeId: string; type: 'in' | 'out' } | null
  previewBezierConfigs: Record<string, BezierControlPoints> | null
  constraintAxis: 'x' | 'y' | null
  handleKeyframePointerDown: (point: GraphKeyframePoint, event: React.PointerEvent) => void
  handleKeyframeClick: (point: GraphKeyframePoint, event: React.MouseEvent) => void
  handleBezierPointerDown: (handle: GraphBezierHandle, event: React.PointerEvent) => void
  handlePointerMove: (event: React.PointerEvent) => void
  handlePointerUp: (event: React.PointerEvent) => void
  handleWheel: (event: React.WheelEvent) => void
  handleBackgroundPointerDown: (event: React.PointerEvent<SVGElement>) => void
  handleBackgroundClick: (event: React.MouseEvent) => void
  lastInteractionTime: React.RefObject<number>
  marqueeRect: KeyframeMarqueeRect | null
  zoomIn: () => void
  zoomOut: () => void
  fitToContent: () => void
}

export function arePreviewValuesEqual(
  a: Record<string, { frame: number; value: number }> | null,
  b: Record<string, { frame: number; value: number }> | null,
): boolean {
  if (a === b) return true
  if (!a || !b) return a === b

  const aKeys = Object.keys(a)
  const bKeys = Object.keys(b)
  if (aKeys.length !== bKeys.length) return false

  for (const key of aKeys) {
    const aValue = a[key]
    const bValue = b[key]
    if (!aValue || !bValue) return false
    if (aValue.frame !== bValue.frame || aValue.value !== bValue.value) {
      return false
    }
  }

  return true
}
