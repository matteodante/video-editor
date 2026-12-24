import { useMemo } from 'react'
import {
  getAnimatablePropertyBaseValue,
  getCameraAnimatableProperties,
  getCameraPropertyBaseValues,
  getKeyframeEditorProperties,
  getLightAnimatableProperties,
  getLightPropertyBaseValues,
  type StoredCamera,
  type StoredLight,
} from '@/features/timeline/deps/keyframes-contract'
import { useSelectionStore } from '@/shared/state/selection'
import type { AnimatableProperty, ItemKeyframes } from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import type { CanvasSettings } from '@/types/transform'
import { useCompositionNavigationStore } from '../stores/composition-navigation-store'
import { useCompositionsStore } from '../stores/compositions-store'
import { useItemsStore } from '../stores/items-store'
import { useKeyframesStore } from '../stores/keyframes-store'
import { useOpenSceneCamera, useOpenSceneLight } from '../stores/scene-cameras'

/** A 3D camera or light in the keyframe panel: it has a span and lanes like a clip, and nothing else of one. */
export interface SceneObjectKeyframeOwner {
  readonly type: 'camera' | 'light'
  readonly id: string
  readonly label: string
  readonly from: number
  readonly durationInFrames: number
  readonly properties: AnimatableProperty[]
  /** What a lane without keyframes is worth. */
  readonly baseValues: Partial<Record<AnimatableProperty, number>>
}

export type CameraKeyframeOwner = SceneObjectKeyframeOwner

/** What the keyframe panel edits. */
export type KeyframeOwner = TimelineItem | SceneObjectKeyframeOwner

export function isSceneObjectOwner(owner: KeyframeOwner): owner is SceneObjectKeyframeOwner {
  return owner.type === 'camera' || owner.type === 'light'
}

export function clipOf(owner: KeyframeOwner | null): TimelineItem | null {
  return owner === null || isSceneObjectOwner(owner) ? null : owner
}

export function createCameraOwner(
  camera: StoredCamera,
  keyframes: ItemKeyframes | undefined,
  canvasWidth: number,
): SceneObjectKeyframeOwner {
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

export function createLightOwner(
  light: StoredLight,
  keyframes: ItemKeyframes | undefined,
): SceneObjectKeyframeOwner {
  return {
    type: 'light',
    id: light.id,
    label: light.name || light.id,
    from: light.from ?? 0,
    durationInFrames: light.durationInFrames ?? 1,
    properties: getLightAnimatableProperties(light, keyframes),
    baseValues: getLightPropertyBaseValues(light),
  }
}

export function getOwnerProperties(
  owner: KeyframeOwner,
  keyframes: ItemKeyframes | undefined,
): AnimatableProperty[] {
  return isSceneObjectOwner(owner)
    ? owner.properties
    : getKeyframeEditorProperties(owner, keyframes)
}

export function getOwnerBaseValue(
  owner: KeyframeOwner,
  property: AnimatableProperty,
  canvas: CanvasSettings,
): number {
  return isSceneObjectOwner(owner)
    ? (owner.baseValues[property] ?? 0)
    : getAnimatablePropertyBaseValue(owner, property, canvas)
}

/**
 * The selected camera or light, or the selected clips. The panel shows the first one, and what it
 * pastes goes to all of them.
 */
export function useKeyframeOwners(canvas: CanvasSettings): KeyframeOwner[] {
  const selectedItemIds = useSelectionStore((s) => s.selectedItemIds)
  const cameraId = useSelectionStore((s) =>
    s.selectedSceneObject?.kind === 'camera' ? s.selectedSceneObject.id : null,
  )
  const lightId = useSelectionStore((s) =>
    s.selectedSceneObject?.kind === 'light' ? s.selectedSceneObject.id : null,
  )
  const camera = useOpenSceneCamera(cameraId)
  const light = useOpenSceneLight(lightId)
  const sceneObjectId = cameraId ?? lightId
  const sceneKeyframes = useKeyframesStore((s) =>
    sceneObjectId === null ? undefined : s.keyframesByItemId[sceneObjectId],
  )
  const compositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const compositionWidth = useCompositionsStore((s) =>
    compositionId ? s.compositionById[compositionId]?.width : undefined,
  )
  const canvasWidth = compositionWidth ?? canvas.width
  const itemById = useItemsStore((s) => s.itemById)

  return useMemo(() => {
    if (camera) return [createCameraOwner(camera, sceneKeyframes, canvasWidth)]
    if (light) return [createLightOwner(light, sceneKeyframes)]
    return selectedItemIds.flatMap((id) => itemById[id] ?? [])
  }, [camera, canvasWidth, itemById, light, sceneKeyframes, selectedItemIds])
}
