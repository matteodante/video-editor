import type { AutoKeyframeOperation } from '@/features/timeline/deps/keyframes'
import { useSessionStore } from '../session-store'
import { applyAutoKeyframeOperations } from './keyframe-actions'

/**
 * One value set by hand where some of what it reaches is animated: `keys` go to the animated part
 * and `storeRest` stores the rest, as one undo step.
 */
export function applyKeyedAndStored(
  keys: AutoKeyframeOperation[],
  storeRest: (() => void) | null,
): void {
  if (keys.length === 0 || storeRest === null) {
    if (keys.length > 0) applyAutoKeyframeOperations(keys)
    storeRest?.()
    return
  }
  const command = { type: 'APPLY_AUTO_KEYFRAME_OPERATIONS', payload: { count: keys.length } }
  useSessionStore.getState().runInTransaction('keyed-and-stored', command, () => {
    applyAutoKeyframeOperations(keys)
    storeRest()
  })
}
