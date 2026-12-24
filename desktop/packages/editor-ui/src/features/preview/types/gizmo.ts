export type GizmoHandle = 'nw' | 'n' | 'ne' | 'e' | 'se' | 's' | 'sw' | 'w' | 'rotate'

type GizmoMode = 'idle' | 'translate' | 'scale' | 'rotate' | 'anchor'

export interface Transform {
  x: number
  y: number
  width: number
  height: number
  anchorX?: number
  anchorY?: number
  // During an animated resize, Rust scales the unanimated pivot with the image.
  scaleAnchorX?: boolean
  scaleAnchorY?: boolean
  rotation: number
  flipHorizontal?: boolean
  flipVertical?: boolean
  opacity: number
  cornerRadius?: number
  aspectRatioLocked?: boolean
}

export interface Point {
  x: number
  y: number
}

export interface GizmoState {
  interactionId: number
  mode: GizmoMode
  activeHandle: GizmoHandle | null
  startPoint: Point
  startTransform: Transform
  currentPoint: Point
  shiftKey: boolean
  ctrlKey: boolean
  altKey: boolean
  itemId: string
  itemType?:
    | 'video'
    | 'audio'
    | 'image'
    | 'lottie'
    | 'gltf'
    | 'text'
    | 'shape'
    | 'adjustment'
    | 'composition'
    | 'controller'
    | 'subtitle'
  aspectRatioLocked?: boolean
  strokeWidth?: number
}

export interface CoordinateParams {
  containerRect: DOMRect
  playerSize: { width: number; height: number }
  projectSize: { width: number; height: number }
  zoom: number
}

export interface BoundingBox {
  left: number
  top: number
  right: number
  bottom: number
  width: number
  height: number
}

export interface GroupTransformState {
  itemIds: string[]
  groupBounds: BoundingBox
  groupCenter: Point
  itemTransforms: Map<string, Transform>
  itemOffsets: Map<string, Point>
}
