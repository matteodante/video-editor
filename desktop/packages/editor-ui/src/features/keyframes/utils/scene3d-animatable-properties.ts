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

/** The scalar lanes of a 3D light's three-axis values. */
export const LIGHT_AXES = {
  position: ['x', 'y', 'z'],
  target: ['lightTargetX', 'lightTargetY', 'lightTargetZ'],
  direction: ['lightDirectionX', 'lightDirectionY', 'lightDirectionZ'],
} as const satisfies Record<string, readonly AnimatableProperty[]>

export const LIGHT_ANIMATABLE_PROPERTIES = [
  'lightIntensity',
  ...LIGHT_AXES.position,
  ...LIGHT_AXES.target,
  ...LIGHT_AXES.direction,
  'lightConeAngle',
  'lightConeFeather',
] as const satisfies readonly AnimatableProperty[]

export type LightAnimatableProperty = (typeof LIGHT_ANIMATABLE_PROPERTIES)[number]

/** Properties queried from Rust `evaluateItem` for a 3D light (includes color). */
export const LIGHT_EVALUATED_PROPERTIES = [
  ...LIGHT_ANIMATABLE_PROPERTIES,
  'lightColor',
] as const

/** A 3D light as the engine writes it in the project; its values are the ones without keyframes. */
export interface StoredLight {
  readonly id: string
  readonly name?: string
  readonly from?: number
  readonly durationInFrames?: number
  readonly kind?: string
  readonly intensity?: number
  readonly coneAngleDeg?: number
  readonly coneFeather?: number
  readonly position?: readonly number[]
  readonly target?: readonly number[]
  readonly direction?: readonly number[]
}

/** Lists the scalar keyframe lanes of a light, keeping any unused kind lane that still holds keys. */
export function getLightAnimatableProperties(
  light: StoredLight,
  keyframes: ItemKeyframes | undefined,
): AnimatableProperty[] {
  const kind = light.kind ?? 'point'
  const active = new Set<AnimatableProperty>(['lightIntensity'])
  if (kind !== 'ambient') {
    for (const axis of LIGHT_AXES.position) active.add(axis)
  }
  if (kind === 'spot') {
    for (const axis of LIGHT_AXES.target) active.add(axis)
    active.add('lightConeAngle')
    active.add('lightConeFeather')
  }
  if (kind === 'directional') {
    for (const axis of LIGHT_AXES.direction) active.add(axis)
  }
  return LIGHT_ANIMATABLE_PROPERTIES.filter(
    (property) =>
      active.has(property) ||
      keyframes?.properties.some((lane) => lane.property === property && lane.keyframes.length > 0),
  )
}

export function getLightPropertyBaseValues(
  light: StoredLight,
): Record<LightAnimatableProperty, number> {
  const [x = 0, y = 0, z = 0] = light.position ?? []
  const [targetX = 0, targetY = 0, targetZ = 0] = light.target ?? []
  const [dirX = 0, dirY = 0.6, dirZ = 0.8] = light.direction ?? []
  return {
    lightIntensity: light.intensity ?? (light.kind === 'ambient' ? 0.25 : 1),
    x,
    y,
    z,
    lightTargetX: targetX,
    lightTargetY: targetY,
    lightTargetZ: targetZ,
    lightDirectionX: dirX,
    lightDirectionY: dirY,
    lightDirectionZ: dirZ,
    lightConeAngle: light.coneAngleDeg ?? 55,
    lightConeFeather: light.coneFeather ?? 0.25,
  }
}

export const PARTICLE_ANIMATABLE_PROPERTIES = [
  'particleBirthRate',
  'particleLongevity',
  'particleVelocity',
  'particleGravity',
  'particleSize',
  'particleSeed',
] as const satisfies readonly AnimatableProperty[]

export type ParticleAnimatableProperty = (typeof PARTICLE_ANIMATABLE_PROPERTIES)[number]

/** Properties queried from Rust `evaluateItem` for a 3D particle emitter (includes color). */
export const PARTICLE_EVALUATED_PROPERTIES = [
  ...PARTICLE_ANIMATABLE_PROPERTIES,
  'particleColor',
] as const

interface StoredParticleSystem {
  birthRate?: number
  lifetimeSec?: number
  initialSpeed?: number
  seed?: number
  physics?: { gravity?: readonly number[] }
  visual?: { sizeOverLife?: ReadonlyArray<readonly [number, number]> }
}

function particleSystemOf(item: TimelineItem): StoredParticleSystem | undefined {
  const rec = item as unknown as {
    metadata?: { particleSystem?: StoredParticleSystem }
    particleSystem?: StoredParticleSystem
  }
  const spec = rec.metadata?.particleSystem ?? rec.particleSystem
  return spec && typeof spec === 'object' ? spec : undefined
}

export function getParticleAnimatablePropertiesForItem(item: TimelineItem): AnimatableProperty[] {
  return particleSystemOf(item) ? [...PARTICLE_ANIMATABLE_PROPERTIES] : []
}

export function getParticlePropertyBaseValue(
  item: TimelineItem,
  property: AnimatableProperty,
): number | undefined {
  const spec = particleSystemOf(item)
  if (!spec) return undefined
  switch (property) {
    case 'particleBirthRate':
      return typeof spec.birthRate === 'number' ? spec.birthRate : 1500
    case 'particleLongevity':
      return typeof spec.lifetimeSec === 'number' ? spec.lifetimeSec : 1.8
    case 'particleVelocity':
      return typeof spec.initialSpeed === 'number' ? spec.initialSpeed : 220
    case 'particleGravity':
      return typeof spec.physics?.gravity?.[1] === 'number' ? spec.physics.gravity[1] : 260
    case 'particleSize': {
      const stops = spec.visual?.sizeOverLife ?? []
      const peak = stops.reduce(
        (acc, stop) => (Array.isArray(stop) && typeof stop[1] === 'number' ? Math.max(acc, stop[1]) : acc),
        0,
      )
      return peak > 0 ? peak : 8
    }
    case 'particleSeed':
      return typeof spec.seed === 'number' ? spec.seed : 42
    default:
      return undefined
  }
}
