import type { CameraMove, EditorCommand, LightLayout3d } from '@editor/host-bridge'
import {
  CAMERA_ANIMATABLE_PROPERTIES,
  LIGHT_ANIMATABLE_PROPERTIES,
  isAutoKeyframeEnabled,
} from '@/features/preview/deps/keyframes'
import {
  dollyFactor,
  orbitDragDegrees,
  rollDragDegrees,
  vec3Add,
  vec3Scale,
  type Vec3,
  type ViewTool,
} from './math3d'
import { commandEdit, type SceneEdit } from './scene-edit'

/** A camera at the playhead. */
export interface CameraAt {
  readonly cameraId: string
  readonly frame: number
  readonly compositionId: string | null
}

export function steerEdit({ cameraId, frame, compositionId }: CameraAt, move: CameraMove): SceneEdit {
  return commandEdit('STEER_CAMERA', {
    op: 'steerCamera',
    ...(compositionId ? { composition_id: compositionId } : {}),
    camera_id: cameraId,
    frame,
    move,
    keyed: CAMERA_ANIMATABLE_PROPERTIES.filter((lane) => isAutoKeyframeEnabled(cameraId, lane)),
  })
}

/** What a drag of `dx`, `dy` player pixels does to the camera one looks through. */
export function steerMove(
  tool: ViewTool,
  dx: number,
  dy: number,
  /** Player pixels for one canvas pixel. */
  scale: number,
  pivot: Vec3 | null,
): CameraMove {
  const around = pivot ? { pivot } : {}
  switch (tool) {
    case 'look':
      return { type: 'look', ...orbitDragDegrees(dx, dy), rollDeg: 0 }
    case 'orbit':
      return { type: 'orbit', ...orbitDragDegrees(dx, dy), ...around }
    case 'pan':
      return { type: 'pan', x: dx / scale, y: dy / scale, ...around }
    case 'dolly':
      return { type: 'dolly', factor: dollyFactor(dy), ...around }
    case 'roll':
      return { type: 'look', yawDeg: 0, pitchDeg: 0, rollDeg: rollDragDegrees(dx) }
  }
}

const thousandths = (n: number) => Math.round(n * 1000) / 1000

/** The axes that moved; `null` leaves the others as they are. */
export function changedAxes(
  next: Vec3,
  from: Vec3,
): readonly [number | null, number | null, number | null] {
  const axis = (i: 0 | 1 | 2) => (next[i] === from[i] ? null : thousandths(next[i]))
  return [axis(0), axis(1), axis(2)]
}

function lightEdit(
  lightId: string,
  compositionId: string | null,
  patch: Extract<EditorCommand, { op: 'updateLight3d' }>['patch'],
  frame?: number,
): SceneEdit {
  return commandEdit('UPDATE_LIGHT_3D', {
    op: 'updateLight3d',
    ...(compositionId ? { composition_id: compositionId } : {}),
    light_id: lightId,
    ...(frame !== undefined
      ? {
          frame,
          keyed: LIGHT_ANIMATABLE_PROPERTIES.filter((lane) => isAutoKeyframeEnabled(lightId, lane)),
        }
      : {}),
    patch,
  })
}

/** The way from one point to another, one unit long; `null` when they are the same. */
function directionBetween(from: Vec3, to: Vec3): Vec3 | null {
  const way = vec3Add(to, vec3Scale(from, -1))
  const length = Math.hypot(...way)
  if (length < 1e-6) return null
  return [
    thousandths(way[0] / length),
    thousandths(way[1] / length),
    thousandths(way[2] / length),
  ]
}

/**
 * Moves a light, or what it shines on. A directional light has no place, only the direction
 * between the two.
 */
export function moveLightEdit(
  light: LightLayout3d,
  compositionId: string | null,
  moved: { readonly position?: Vec3; readonly target?: Vec3 },
  frame?: number,
): SceneEdit {
  if (light.kind !== 'directional') {
    const to = ([x, y, z]: Vec3): Vec3 => [thousandths(x), thousandths(y), thousandths(z)]
    return lightEdit(
      light.id,
      compositionId,
      {
        ...(moved.position ? { position: to(moved.position) } : {}),
        ...(moved.target ? { target: to(moved.target) } : {}),
      },
      frame,
    )
  }
  const direction = directionBetween(
    moved.position ?? light.position,
    moved.target ?? light.target ?? light.position,
  )
  return lightEdit(light.id, compositionId, direction ? { direction } : {}, frame)
}
