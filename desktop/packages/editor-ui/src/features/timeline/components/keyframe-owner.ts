import { useMemo } from 'react'
import {
  getAnimatablePropertyBaseValue,
  getCameraAnimatableProperties,
  getCameraPropertyBaseValues,
  getKeyframeEditorProperties,
  type StoredCamera,
} from '@/features/timeline/deps/keyframes-contract'
import { useSelectionStore } from '@/shared/state/selection'
import type { AnimatableProperty, ItemKeyframes } from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import type { CanvasSettings } from '@/types/transform'
import { useCompositionNavigationStore } from '../stores/composition-navigation-store'
import { useCompositionsStore } from '../stores/compositions-store'
import { useItemsStore } from '../stores/items-store'
import { useKeyframesStore } from '../stores/keyframes-store'
import { useOpenSceneCamera } from '../stores/scene-cameras'

/** A 3D camera in the keyframe panel: it has a span and lanes like a clip, and nothing else of one. */
export interface CameraKeyframeOwner {
  readonly type: 'camera'
  readonly id: string
  readonly label: string
  readonly from: number
  readonly durationInFrames: number
  readonly properties: AnimatableProperty[]
  /** What a lane without keyframes is worth. */
  readonly baseValues: Partial<Record<AnimatableProperty, number>>
}

/** What the keyframe panel edits. */
export type KeyframeOwner = TimelineItem | CameraKeyframeOwner

export function clipOf(owner: KeyframeOwner | null): TimelineItem | null {
  return owner === null || owner.type === 'camera' ? null : owner
}

export function createCameraOwner(
  camera: StoredCamera,
  keyframes: ItemKeyframes | undefined,
  canvasWidth: number,
): CameraKeyframeOwner {
  return {
    type: 'camera',
    id: camera.id,
    label: camera.name || camera.id,
    from: camera.from ?? 0,
    durationInFrames: camera.durationInFrames ?? 1,
    properties: getCameraAnimatableProperties(camera, keyframes),
    baseValues: getCameraPropertyBaseValues(camera, canvasWidth),
  }
}

export function getOwnerProperties(
  owner: KeyframeOwner,
  keyframes: ItemKeyframes | undefined,
): AnimatableProperty[] {
  return owner.type === 'camera' ? owner.properties : getKeyframeEditorProperties(owner, keyframes)
}

export function getOwnerBaseValue(
  owner: KeyframeOwner,
  property: AnimatableProperty,
  canvas: CanvasSettings,
): number {
  return owner.type === 'camera'
    ? (owner.baseValues[property] ?? 0)
    : getAnimatablePropertyBaseValue(owner, property, canvas)
}

/**
 * The selected camera, or the selected clips. The panel shows the first one, and what it pastes
 * goes to all of them.
 */
export function useKeyframeOwners(canvas: CanvasSettings): KeyframeOwner[] {
  const selectedItemIds = useSelectionStore((s) => s.selectedItemIds)
  const cameraId = useSelectionStore((s) =>
    s.selectedSceneObject?.kind === 'camera' ? s.selectedSceneObject.id : null,
  )
  const camera = useOpenSceneCamera(cameraId)
  const cameraKeyframes = useKeyframesStore((s) =>
    cameraId === null ? undefined : s.keyframesByItemId[cameraId],
  )
  const compositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const compositionWidth = useCompositionsStore((s) =>
    compositionId ? s.compositionById[compositionId]?.width : undefined,
  )
  const canvasWidth = compositionWidth ?? canvas.width
  const itemById = useItemsStore((s) => s.itemById)

  return useMemo(() => {
    if (camera) return [createCameraOwner(camera, cameraKeyframes, canvasWidth)]
    return selectedItemIds.flatMap((id) => itemById[id] ?? [])
  }, [camera, cameraKeyframes, canvasWidth, itemById, selectedItemIds])
}
