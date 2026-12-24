import type { CameraMove, EditorCommand, EvaluatedItemAtFrame } from '@editor/host-bridge'
import {
  CAMERA_ANIMATABLE_PROPERTIES,
  CAMERA_AXES,
  focalToZoom,
  getPropertyKeyframes,
  isAutoKeyframeEnabled,
  resolveKeyframedScalarValue,
} from '@/features/editor/deps/keyframes'
import type { AnimatableProperty, ItemKeyframes } from '@/types/keyframe'
import type { SceneCamera } from './hydrate-scene'

/** The engine keeps the lens as pixels; people read it in millimetres. */
function zoomToFocal(zoomPx: number, filmSizeMm: number, canvasWidth: number): number {
  return Math.round(((zoomPx * filmSizeMm) / canvasWidth) * 100) / 100
}

/** The camera that films this frame. */
export function cameraAtFrame(
  cameras: readonly SceneCamera[],
  frame: number,
): SceneCamera | undefined {
  return cameras.find(
    (camera) =>
      camera.enabled && frame >= camera.from && frame < camera.from + camera.durationInFrames,
  )
}

/** The camera has values only inside its span: before and after it, those of the nearest frame. */
export function frameInCamera(
  camera: Pick<SceneCamera, 'from' | 'durationInFrames'>,
  frame: number,
): number {
  return Math.max(camera.from, Math.min(camera.from + camera.durationInFrames - 1, frame))
}

interface CameraValuesInput {
  camera: SceneCamera
  /** A frame of the camera. */
  frame: number
  /** What the engine says of that frame, once it has answered. */
  evaluated: EvaluatedItemAtFrame | null
  keyframes: ItemKeyframes | undefined
  canvasWidth: number
}

/** A camera with the values its keyframes give it at the playhead. */
export function cameraAtPlayhead({
  camera,
  frame,
  evaluated,
  keyframes,
  canvasWidth,
}: CameraValuesInput): SceneCamera {
  const animated = (property: AnimatableProperty) => {
    const value = evaluated?.properties[property]
    if (typeof value === 'number') return value
    const lane = getPropertyKeyframes(keyframes, property)
    return lane.length > 0 ? resolveKeyframedScalarValue(lane, frame - camera.from, 0) : null
  }
  const at = (property: AnimatableProperty, stored: number) => {
    const value = animated(property)
    return value === null ? stored : Math.round(value * 1000) / 1000
  }
  const zoomPx = animated('cameraZoom') ?? camera.zoomPx
  const axes = (group: keyof typeof CAMERA_AXES) => {
    const [x, y, z] = CAMERA_AXES[group]
    const stored = camera[group]
    return [at(x, stored[0]), at(y, stored[1]), at(z, stored[2])] as const
  }
  return {
    ...camera,
    position: axes('position'),
    pointOfInterest: axes('pointOfInterest'),
    rotation: axes('rotation'),
    focalLengthMm:
      zoomPx === null ? camera.focalLengthMm : zoomToFocal(zoomPx, camera.filmSizeMm, canvasWidth),
    dof: {
      ...camera.dof,
      focusDistance: at('cameraFocusDistance', camera.dof.focusDistance),
      aperture: at('cameraAperture', camera.dof.aperture),
      blurLevel: at('cameraBlurLevel', camera.dof.blurLevel),
    },
  }
}

interface CameraEditInput {
  shown: SceneCamera
  next: SceneCamera
  /** The playhead. */
  frame: number
  canvasWidth: number
  compositionId: string | null
}

/** What no keyframe can hold. */
const FIXED_FIELDS = [
  'name',
  'mode',
  'orientation',
  'filmSizeMm',
  'nearPlane',
  'farPlane',
  'enabled',
  'parentId',
  'from',
  'durationInFrames',
] as const satisfies readonly (keyof SceneCamera)[]

type Mutable<T> = { -readonly [K in keyof T]: T[K] }

/**
 * The commands of an edit in the inspector: they go out together, as one undo step. Values that can
 * be animated go through `steerCamera`, where the engine makes a key or changes the stored value.
 */
export function cameraEditCommands({
  shown,
  next,
  frame,
  canvasWidth,
  compositionId,
}: CameraEditInput): EditorCommand[] {
  const scope = compositionId ? { composition_id: compositionId } : {}
  const commands: EditorCommand[] = []

  const move: Mutable<Extract<CameraMove, { type: 'place' }>> = { type: 'place' }
  for (const group of ['position', 'pointOfInterest', 'rotation'] as const) {
    const changed = (axis: 0 | 1 | 2) =>
      next[group][axis] === shown[group][axis] ? null : next[group][axis]
    const axes = [changed(0), changed(1), changed(2)] as const
    if (axes.some((value) => value !== null)) move[group] = axes
  }
  if (next.focalLengthMm !== shown.focalLengthMm) {
    move.zoomPx = focalToZoom(next.focalLengthMm, next.filmSizeMm, canvasWidth)
  }
  for (const field of ['focusDistance', 'aperture', 'blurLevel'] as const) {
    if (next.dof[field] !== shown.dof[field]) move[field] = next.dof[field]
  }
  if (Object.keys(move).length > 1) {
    commands.push({
      op: 'steerCamera',
      ...scope,
      camera_id: shown.id,
      frame: frameInCamera(shown, frame),
      move,
      keyed: CAMERA_ANIMATABLE_PROPERTIES.filter((lane) => isAutoKeyframeEnabled(shown.id, lane)),
    })
  }

  const patch: Record<string, unknown> = {}
  for (const field of FIXED_FIELDS) {
    if (next[field] !== shown[field]) patch[field] = next[field]
  }
  const dof: Record<string, unknown> = {}
  for (const field of ['enabled', 'fStop'] as const) {
    if (next.dof[field] !== shown.dof[field]) dof[field] = next.dof[field]
  }
  if (Object.keys(dof).length > 0) patch.dof = dof
  if (Object.keys(patch).length > 0) {
    commands.push({ op: 'updateCamera', ...scope, camera_id: shown.id, patch })
  }
  return commands
}
