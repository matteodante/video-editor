import { useCompositionsStore } from '../compositions-store'
import { useSessionStore } from '../session-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'

/** The panorama a `scene3d` record draws, or `null` when its sky is a colour or off. */
function skyImageId(scene3d: unknown): string | null {
  const sky = (scene3d as { sky?: { kind?: unknown; mediaId?: unknown } | null } | null | undefined)
    ?.sky
  return sky?.kind === 'image' && typeof sky.mediaId === 'string' && sky.mediaId ? sky.mediaId : null
}

/** Scopes (`null` is the main timeline) whose 3D sky shows one of these library images. */
export function findSkyScopesUsingMedia(mediaIds: readonly string[]): Array<string | null> {
  const targets = new Set(mediaIds)
  const uses = (scene3d: unknown) => targets.has(skyImageId(scene3d) ?? '')
  const scopes: Array<string | null> = []
  if (uses(useTimelineSettingsStore.getState().rootScene3d)) scopes.push(null)
  for (const composition of useCompositionsStore.getState().compositions) {
    if (uses(composition.scene3d)) scopes.push(composition.id)
  }
  return scopes
}

/** Turns those skies back into a plain colour. Resolves to whether any sky changed. */
export async function resetSkiesUsingMedia(mediaIds: readonly string[]): Promise<boolean> {
  const scopes = findSkyScopesUsingMedia(mediaIds)
  for (const compositionId of scopes) {
    await useSessionStore.getState().dispatchCommand(
      {
        op: 'setScene3dSettings',
        ...(compositionId ? { composition_id: compositionId } : {}),
        patch: { sky: { kind: 'solid', mediaId: '' } },
      },
      { type: 'SET_SCENE3D_SETTINGS' },
    )
  }
  return scopes.length > 0
}
