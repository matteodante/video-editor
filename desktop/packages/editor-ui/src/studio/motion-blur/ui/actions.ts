import type { EditorCommand } from '@editor/host-bridge'
import { useProjectStore } from '@/features/projects/stores/project-store'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { getActiveSessionCompositionId } from '@/features/timeline/stores/session-store'
import { submitTyped } from '@/features/timeline/stores/actions/shared'
import { canHoldMotionBlur } from '../settings'
import type { MotionBlurSettings } from '../types'

/** What a clip had before a switch dropped it, so switching it on again brings it back. */
export interface RememberedMotionBlur {
  settings?: MotionBlurSettings
  shutterDegrees?: number
  flow?: Pick<MotionBlurSettings, 'flowDetail' | 'flowEdges'>
}

const remembered = new Map<string, RememberedMotionBlur>()

/** Copies of a project, and the timelines inside one, share clip ids. */
function memoryKey(id: string): string {
  const projectId = useProjectStore.getState().currentProject?.id
  return JSON.stringify([projectId, getActiveSessionCompositionId(), id])
}

export function rememberedMotionBlur(id: string | undefined): RememberedMotionBlur {
  return (id === undefined ? undefined : remembered.get(memoryKey(id))) ?? {}
}

function remember(id: string, removing: boolean): void {
  const item = useItemsStore.getState().itemById[id]
  const current = item?.type === 'video' ? item.motionBlur : undefined
  if (!current) return
  const { shutterDegrees, smoothSlowMotion, flowDetail, flowEdges } = current
  const key = memoryKey(id)
  remembered.set(key, {
    ...remembered.get(key),
    ...(removing ? { settings: current } : {}),
    ...(shutterDegrees > 0 ? { shutterDegrees } : {}),
    ...(smoothSlowMotion === 'optical-flow' ? { flow: { flowDetail, flowEdges } } : {}),
  })
}

export function setMotionBlur(ids: readonly string[], settings: MotionBlurSettings | null): void {
  const targets = ids.filter((id) => {
    const item = useItemsStore.getState().itemById[id]
    return item !== undefined && canHoldMotionBlur(item)
  })
  if (targets.length === 0) return
  for (const id of targets) remember(id, settings === null)
  const compId = getActiveSessionCompositionId()
  const commands: EditorCommand[] = targets.map((id) => ({
    op: 'setMotionBlur',
    composition_id: compId,
    item_id: id,
    motion_blur: settings === null ? null : { ...settings },
  }))
  submitTyped('SET_MOTION_BLUR', commands, {
    payload: { ids: targets, shutterDegrees: settings?.shutterDegrees ?? null },
    optimisticApply: () => {
      for (const id of targets) {
        useItemsStore.getState()._updateItem(id, {
          motionBlur: settings === null ? undefined : { ...settings },
        })
      }
    },
  })
}
