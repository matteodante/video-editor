import { useItemsStore } from '@/features/timeline/stores/items-store'
import { execute } from '@/features/timeline/stores/actions/shared'
import { canHoldMotionBlur } from '../settings'
import type { MotionBlurSettings } from '../types'

export function setMotionBlur(ids: readonly string[], settings: MotionBlurSettings | null): void {
  const targets = ids.filter((id) => {
    const item = useItemsStore.getState().itemById[id]
    return item !== undefined && canHoldMotionBlur(item)
  })
  if (targets.length === 0) return
  execute(
    'SET_MOTION_BLUR',
    () => {
      for (const id of targets) {
        useItemsStore.getState()._updateItem(id, {
          motionBlur: settings === null ? undefined : { ...settings },
        })
      }
    },
    { ids: targets, shutterDegrees: settings?.shutterDegrees ?? null },
  )
}
