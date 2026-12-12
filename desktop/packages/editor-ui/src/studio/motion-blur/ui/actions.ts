import type { EditorCommand } from '@editor/host-bridge'
import { useItemsStore } from '@/features/timeline/stores/items-store'
import { getActiveSessionCompositionId } from '@/features/timeline/stores/session-store'
import { submitTyped } from '@/features/timeline/stores/actions/shared'
import { canHoldMotionBlur } from '../settings'
import type { MotionBlurSettings } from '../types'

export function setMotionBlur(ids: readonly string[], settings: MotionBlurSettings | null): void {
  const targets = ids.filter((id) => {
    const item = useItemsStore.getState().itemById[id]
    return item !== undefined && canHoldMotionBlur(item)
  })
  if (targets.length === 0) return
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
