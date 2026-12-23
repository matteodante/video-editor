import type { EditorCommand, EvaluatedItemAtFrame } from '@editor/host-bridge'
import { latestAxes, rememberSentAxes, type Camera3DState } from '@/features/editor/deps/preview'
import { getAutoKeyframeOperation, type AutoKeyframeOperation } from '@/features/editor/deps/keyframes'
import { applyAutoKeyframeOperations, useKeyframesStore } from '@/features/editor/deps/timeline-store'
import type { AnimatableProperty } from '@/types/keyframe'

const POSITION = ['x', 'y', 'z'] as const
const ROTATION = ['rotationX', 'rotationY', 'rotationZ'] as const

export const CAMERA_PROPERTIES = [
  ...POSITION,
  ...ROTATION,
  'cameraZoom',
  'cameraFocusDistance',
  'cameraAperture',
  'cameraBlurLevel',
] as const satisfies readonly AnimatableProperty[]

/** The engine keeps the lens as pixels; people read it in millimetres. */
export function zoomToFocal(zoomPx: number, filmSizeMm: number, canvasWidth: number): number {
  return Math.round(((zoomPx * filmSizeMm) / canvasWidth) * 100) / 100
}

export function focalToZoom(focalMm: number, filmSizeMm: number, canvasWidth: number): number {
  return (canvasWidth * focalMm) / filmSizeMm
}

/** The camera that films this frame. */
export function cameraAtFrame(
  cameras: readonly Camera3DState[],
  frame: number,
): Camera3DState | undefined {
  return cameras.find(
    (camera) =>
      camera.enabled && frame >= camera.from && frame < camera.from + camera.durationInFrames,
  )
}

/** A camera with the values its keyframes give it at the playhead. */
export function cameraAtPlayhead(
  camera: Camera3DState,
  evaluated: EvaluatedItemAtFrame | null,
  canvasWidth: number,
): Camera3DState {
  const at = (property: AnimatableProperty, stored: number) => {
    const value = evaluated?.properties[property]
    return typeof value === 'number' ? Math.round(value * 1000) / 1000 : stored
  }
  const zoom = evaluated?.properties.cameraZoom
  const zoomPx = typeof zoom === 'number' ? zoom : camera.zoomPx
  const axes = (keys: readonly AnimatableProperty[], stored: Camera3DState['position']) =>
    [at(keys[0]!, stored[0]), at(keys[1]!, stored[1]), at(keys[2]!, stored[2])] as const
  return {
    ...camera,
    position: axes(POSITION, camera.position),
    rotation: axes(ROTATION, camera.rotation),
    focalLengthMm:
      zoomPx === null
        ? camera.focalLengthMm
        : zoomToFocal(zoomPx, camera.filmSizeMm, canvasWidth),
    dof: {
      ...camera.dof,
      focusDistance: at('cameraFocusDistance', camera.dof.focusDistance),
      aperture: at('cameraAperture', camera.dof.aperture),
      blurLevel: at('cameraBlurLevel', camera.dof.blurLevel),
    },
  }
}

interface CommitCameraInput {
  stored: Camera3DState
  shown: Camera3DState
  next: Camera3DState
  frame: number
  canvasWidth: number
  compositionId: string | null
}

/**
 * Writes a camera edit as one undo step: a value with keyframes takes one at the playhead, the
 * others change the stored camera. The stored value under a keyframed one stays as it was.
 */
export function commitCamera(input: CommitCameraInput): void {
  const { operations, patch } = planCameraEdit(input)
  const { stored, compositionId } = input
  const commands: EditorCommand[] =
    Object.keys(patch).length > 0
      ? [
          {
            op: 'updateCamera',
            ...(compositionId ? { composition_id: compositionId } : {}),
            camera_id: stored.id,
            patch,
          },
        ]
      : []
  applyAutoKeyframeOperations(operations, commands)
  for (const group of ['position', 'rotation'] as const) {
    const values = patch[group]
    if (values) rememberSentAxes({ kind: 'camera', id: stored.id, compositionId }, group, values)
  }
}

export function planCameraEdit({
  stored,
  shown,
  next,
  frame,
  canvasWidth,
  compositionId,
}: CommitCameraInput): {
  operations: AutoKeyframeOperation[]
  patch: Extract<EditorCommand, { op: 'updateCamera' }>['patch']
} {
  const itemKeyframes = useKeyframesStore.getState().keyframesByItemId[stored.id]
  const operations: AutoKeyframeOperation[] = []
  const patch: Record<string, unknown> = {}
  const owner = { kind: 'camera', id: stored.id, compositionId } as const
  const key = (property: AnimatableProperty, value: number): boolean => {
    const operation = getAutoKeyframeOperation(stored, itemKeyframes, property, value, frame)
    if (operation) operations.push(operation)
    return operation !== null
  }

  for (const [group, properties] of [
    ['position', POSITION],
    ['rotation', ROTATION],
  ] as const) {
    let changed = false
    const values = latestAxes(owner, group, stored[group]).map((value, axis) => {
      const edited = next[group][axis]!
      if (edited === shown[group][axis] || key(properties[axis]!, edited)) return value
      changed = true
      return edited
    })
    if (changed) patch[group] = values
  }

  if (next.focalLengthMm !== shown.focalLengthMm || next.filmSizeMm !== shown.filmSizeMm) {
    const zoomPx = focalToZoom(next.focalLengthMm, next.filmSizeMm, canvasWidth)
    if (!key('cameraZoom', zoomPx)) {
      patch.focalLengthMm = next.focalLengthMm
      patch.filmSizeMm = next.filmSizeMm
      if (stored.zoomPx !== null) patch.zoomPx = zoomPx
    }
  }

  const dof: Record<string, unknown> = {}
  for (const [field, property] of [
    ['focusDistance', 'cameraFocusDistance'],
    ['aperture', 'cameraAperture'],
    ['blurLevel', 'cameraBlurLevel'],
  ] as const) {
    if (next.dof[field] !== shown.dof[field] && !key(property, next.dof[field])) {
      dof[field] = next.dof[field]
    }
  }
  for (const field of ['enabled', 'fStop'] as const) {
    if (next.dof[field] !== shown.dof[field]) dof[field] = next.dof[field]
  }
  if (Object.keys(dof).length > 0) patch.dof = dof

  for (const field of [
    'name',
    'mode',
    'pointOfInterest',
    'orientation',
    'nearPlane',
    'farPlane',
    'enabled',
  ] as const) {
    if (next[field] !== shown[field]) patch[field] = next[field]
  }
  return { operations, patch }
}
