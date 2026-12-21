export interface TransformProperties {
  x?: number
  y?: number
  width?: number
  height?: number
  anchorX?: number
  anchorY?: number
  rotation?: number
  flipHorizontal?: boolean
  flipVertical?: boolean
  opacity?: number
  cornerRadius?: number
  aspectRatioLocked?: boolean
}

export interface CropSettings {
  left?: number
  right?: number
  top?: number
  bottom?: number
  softness?: number
  refit?: boolean
}

export interface ResolvedTransform {
  x: number
  y: number
  width: number
  height: number
  anchorX: number
  anchorY: number
  rotation: number
  flipHorizontal?: boolean
  flipVertical?: boolean
  opacity: number
  cornerRadius: number
}

export type TransformReference = Pick<
  ResolvedTransform,
  'x' | 'y' | 'width' | 'height' | 'rotation'
> & Partial<Pick<ResolvedTransform, 'anchorX' | 'anchorY' | 'flipHorizontal' | 'flipVertical'>>

export interface TransformParentBinding {
  parentItemId?: string
  parentReference?: TransformReference
  childLocalReference: TransformReference
  childWorldReference: TransformReference
}

export type TransformParentingBehavior =
  | 'preserve-world'
  | 'snap-to-parent'
  | 'restore-local'

export interface SourceDimensions {
  width: number
  height: number
}

export interface CanvasSettings {
  width: number
  height: number
  fps: number
}
