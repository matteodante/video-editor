import type { AnimatableProperty, ItemKeyframes } from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'

export const SCENE3D_ANIMATABLE_PROPERTIES = [
  'z',
  'scaleX',
  'scaleY',
  'scaleZ',
  'anchorZ',
  'rotationX',
  'rotationY',
  'rotationZ',
] as const satisfies readonly AnimatableProperty[]

interface StoredTransform3d {
  is3d?: boolean
  position?: readonly number[]
  scale?: readonly number[]
  anchor?: readonly number[]
  rotation?: readonly number[]
}

/** The engine's record travels with the item; the item's own type does not name it. */
function transform3dOf(item: TimelineItem): StoredTransform3d | undefined {
  return (item as { transform3d?: StoredTransform3d }).transform3d
}

export function getScene3dAnimatablePropertiesForItem(item: TimelineItem): AnimatableProperty[] {
  const stored = transform3dOf(item)
  return stored && stored.is3d !== false ? [...SCENE3D_ANIMATABLE_PROPERTIES] : []
}

/** The value without keyframes, `undefined` for a property 3D layers do not have. */
export function getScene3dPropertyBaseValue(
  item: TimelineItem,
  property: AnimatableProperty,
): number | undefined {
  const stored = transform3dOf(item)
  switch (property) {
    case 'z':
      return stored?.position?.[2] ?? 0
    case 'scaleX':
      return stored?.scale?.[0] ?? 100
    case 'scaleY':
      return stored?.scale?.[1] ?? 100
    case 'scaleZ':
      return stored?.scale?.[2] ?? 100
    case 'anchorZ':
      return stored?.anchor?.[2] ?? 0
    case 'rotationX':
      return stored?.rotation?.[0] ?? 0
    case 'rotationY':
      return stored?.rotation?.[1] ?? 0
    case 'rotationZ':
      return stored?.rotation?.[2] ?? 0
    default:
      return undefined
  }
}

/** The lanes of a camera's three-axis values. */
export const CAMERA_AXES = {
  position: ['x', 'y', 'z'],
  pointOfInterest: ['pointOfInterestX', 'pointOfInterestY', 'pointOfInterestZ'],
  rotation: ['rotationX', 'rotationY', 'rotationZ'],
} as const satisfies Record<string, readonly AnimatableProperty[]>

export const CAMERA_ANIMATABLE_PROPERTIES = [
  ...CAMERA_AXES.position,
  ...CAMERA_AXES.pointOfInterest,
  ...CAMERA_AXES.rotation,
  'cameraZoom',
  'cameraFocusDistance',
  'cameraAperture',
  'cameraBlurLevel',
] as const satisfies readonly AnimatableProperty[]

export type CameraAnimatableProperty = (typeof CAMERA_ANIMATABLE_PROPERTIES)[number]

/** A camera as the engine writes it in the project; its values are the ones without keyframes. */
export interface StoredCamera {
  readonly id: string
  readonly name?: string
  readonly from?: number
  readonly durationInFrames?: number
  readonly mode?: string
  readonly position?: readonly number[]
  readonly pointOfInterest?: readonly number[]
  readonly rotation?: readonly number[]
  readonly focalLengthMm?: number
  readonly filmSizeMm?: number
  readonly zoomPx?: number
  readonly dof?: { focusDistance?: number; aperture?: number; blurLevel?: number }
}

/** A camera without a point of interest shows its lanes only when it still has keys on them. */
export function getCameraAnimatableProperties(
  camera: StoredCamera,
  keyframes: ItemKeyframes | undefined,
): AnimatableProperty[] {
  const target: readonly AnimatableProperty[] = CAMERA_AXES.pointOfInterest
  return CAMERA_ANIMATABLE_PROPERTIES.filter(
    (property) =>
      camera.mode !== 'oneNode' ||
      !target.includes(property) ||
      keyframes?.properties.some((lane) => lane.property === property && lane.keyframes.length > 0),
  )
}

/** The engine keeps the lens as pixels of the canvas; a camera may store only its millimetres. */
export function focalToZoom(focalMm: number, filmSizeMm: number, canvasWidth: number): number {
  return (canvasWidth * focalMm) / filmSizeMm
}

export function getCameraPropertyBaseValues(
  camera: StoredCamera,
  canvasWidth: number,
): Record<CameraAnimatableProperty, number> {
  const [x = 0, y = 0, z = 0] = camera.position ?? []
  const [targetX = 0, targetY = 0, targetZ = 0] = camera.pointOfInterest ?? []
  const [rotationX = 0, rotationY = 0, rotationZ = 0] = camera.rotation ?? []
  return {
    x,
    y,
    z,
    pointOfInterestX: targetX,
    pointOfInterestY: targetY,
    pointOfInterestZ: targetZ,
    rotationX,
    rotationY,
    rotationZ,
    cameraZoom:
      camera.zoomPx ?? focalToZoom(camera.focalLengthMm ?? 50, camera.filmSizeMm ?? 36, canvasWidth),
    cameraFocusDistance: camera.dof?.focusDistance ?? 0,
    cameraAperture: camera.dof?.aperture ?? 0,
    cameraBlurLevel: camera.dof?.blurLevel ?? 0,
  }
}
