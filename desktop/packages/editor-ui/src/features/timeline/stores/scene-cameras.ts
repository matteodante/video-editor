import { useMemo } from 'react'
import type { StoredCamera } from '@/features/timeline/deps/keyframes-contract'
import type { SelectedSceneObject } from '@/shared/state/selection'
import { useCompositionNavigationStore } from './composition-navigation-store'
import { useCompositionsStore } from './compositions-store'
import { useTimelineSettingsStore } from './timeline-settings-store'

/** The stores hold cameras exactly as the engine wrote them. */
function findCamera(cameras: readonly unknown[] | undefined, id: string): StoredCamera | undefined {
  return (cameras as readonly StoredCamera[] | undefined)?.find((camera) => camera.id === id)
}

/** A 3D camera of the timeline that is open: it has keyframes like a clip, and no clip. */
export function getOpenSceneCamera(id: string): StoredCamera | undefined {
  const compositionId = useCompositionNavigationStore.getState().activeCompositionId
  return findCamera(
    compositionId
      ? useCompositionsStore.getState().compositionById[compositionId]?.cameras
      : useTimelineSettingsStore.getState().rootCameras,
    id,
  )
}

/** Whether the timeline that is open still has this camera or light. */
export function isInOpenScene({ kind, id }: SelectedSceneObject): boolean {
  if (kind === 'camera') return getOpenSceneCamera(id) !== undefined
  const compositionId = useCompositionNavigationStore.getState().activeCompositionId
  const lights = compositionId
    ? useCompositionsStore.getState().compositionById[compositionId]?.lights
    : useTimelineSettingsStore.getState().rootLights
  return (lights as readonly { id?: unknown }[] | undefined)?.some((light) => light.id === id) ?? false
}

export function useOpenSceneCamera(id: string | null): StoredCamera | undefined {
  const compositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const rootCameras = useTimelineSettingsStore((s) => s.rootCameras)
  const composedCameras = useCompositionsStore((s) =>
    compositionId ? s.compositionById[compositionId]?.cameras : undefined,
  )
  const cameras = compositionId ? composedCameras : rootCameras
  return useMemo(() => (id === null ? undefined : findCamera(cameras, id)), [cameras, id])
}
