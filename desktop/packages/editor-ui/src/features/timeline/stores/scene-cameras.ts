import { useMemo } from 'react'
import type { StoredCamera } from '@/features/timeline/deps/keyframes-contract'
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

export function useOpenSceneCamera(id: string | null): StoredCamera | undefined {
  const compositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const rootCameras = useTimelineSettingsStore((s) => s.rootCameras)
  const composedCameras = useCompositionsStore((s) =>
    compositionId ? s.compositionById[compositionId]?.cameras : undefined,
  )
  const cameras = compositionId ? composedCameras : rootCameras
  return useMemo(() => (id === null ? undefined : findCamera(cameras, id)), [cameras, id])
}
