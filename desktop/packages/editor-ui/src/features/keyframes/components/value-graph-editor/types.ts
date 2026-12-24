import type { Keyframe, AnimatableProperty } from '@/types/keyframe'
import {
  clampPropertyValue,
  getPropertyValueLimits,
  PROPERTY_VALUE_RANGES,
} from '@/features/keyframes/property-value-ranges'

export interface GraphViewport {
  width: number
  height: number
  startFrame: number
  endFrame: number
  minValue: number
  maxValue: number
}

export interface GraphKeyframePoint {
  keyframe: Keyframe
  itemId: string
  property: AnimatableProperty
  x: number
  y: number
  isSelected: boolean
  isDragging: boolean
}

export interface GraphBezierHandle {
  keyframeId: string
  type: 'in' | 'out'
  x: number
  y: number
  anchorX: number
  anchorY: number
}

export interface GraphDragState {
  type: 'keyframe' | 'bezier-handle'
  keyframeId: string
  draggedKeyframeIds?: string[]
  itemId: string
  property: AnimatableProperty
  handleType?: 'in' | 'out'
  startMouseX: number
  startMouseY: number
  initialFrame: number
  initialValue: number
  initialControlPoint?: { x: number; y: number }
}

export interface GraphPadding {
  top: number
  right: number
  bottom: number
  left: number
}

export const DEFAULT_GRAPH_PADDING: GraphPadding = {
  top: 20,
  right: 9,
  bottom: 40,
  left: 9,
}

export { PROPERTY_VALUE_RANGES, clampPropertyValue, getPropertyValueLimits }
