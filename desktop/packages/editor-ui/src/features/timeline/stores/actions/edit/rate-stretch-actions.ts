import type {
  RateStretchRippleModeCommand,
  RateStretchTargetCommand,
} from '@editor/host-bridge'
import type { TimelineItem } from '@/types/timeline'
import type { RateStretchOptions } from '@/studio/speed'
import { useItemsStore } from '../../items-store'
import { useTransitionsStore } from '../../transitions-store'
import { useTimelineSettingsStore } from '../../timeline-settings-store'
import { getActiveSessionCompositionId, useSessionStore } from '../../session-store'
import { notifyRefusedChange } from '../../session-refusal'
import { reportSessionTransitionBreakages } from '../shared'
import { getSynchronizedLinkedItemsForEdit } from '../linked-edit'
import { timelineToSourceFrames, sourceToTimelineFrames } from '../../../utils/source-calculations'
import { isLinkedSelectionEnabled, requestPostEditWarmForItems } from './shared'

function lockedTrackIds(): string[] {
  return useItemsStore
    .getState()
    .tracks.filter((track) => track.locked)
    .map((track) => track.id)
}

export async function rateStretchItems(
  targets: readonly RateStretchTargetCommand[],
  rippleMode: RateStretchRippleModeCommand = 'always',
  meta: { type: string; payload?: Record<string, unknown> } = { type: 'RATE_STRETCH_ITEM' },
  options?: { throwOnRefusal?: boolean },
): Promise<void> {
  if (targets.length === 0) return
  const items = useItemsStore.getState().items
  const linkedEnabled = isLinkedSelectionEnabled()
  const resolvedTargets: RateStretchTargetCommand[] = targets.map((target) => {
    if (target.linked_item_ids !== undefined) return target
    const synced = getSynchronizedLinkedItemsForEdit(items, target.item_id, linkedEnabled)
    return {
      ...target,
      linked_item_ids: synced.filter((item) => item.id !== target.item_id).map((item) => item.id),
    }
  })
  const transitionsBefore = useTransitionsStore.getState().transitions
  try {
    const delta = await useSessionStore.getState().dispatchCommand(
      {
        op: 'rateStretch',
        composition_id: getActiveSessionCompositionId(),
        targets: resolvedTargets,
        ripple_mode: rippleMode,
        locked_track_ids: lockedTrackIds(),
      },
      meta,
    )
    if (!delta) return
    useTimelineSettingsStore.getState().markDirty()
    requestPostEditWarmForItems(delta.affectedItemIds)
    reportSessionTransitionBreakages(delta, transitionsBefore)
  } catch (error) {
    if (options?.throwOnRefusal) throw error
    notifyRefusedChange(error)
  }
}

export async function rateStretchItem(
  id: string,
  newFrom: number,
  newDuration: number,
  newSpeed: number,
  options?: RateStretchOptions & { throwOnRefusal?: boolean },
): Promise<void> {
  const items = useItemsStore.getState().items
  const synchronizedItems = getSynchronizedLinkedItemsForEdit(
    items,
    id,
    isLinkedSelectionEnabled(),
  )
  const anchor = synchronizedItems.find((item) => item.id === id)
  if (!anchor) return

  const linkedIds = synchronizedItems.filter((item) => item.id !== id).map((item) => item.id)
  const target: RateStretchTargetCommand = {
    item_id: id,
    new_from: Math.max(0, Math.round(newFrom)),
    new_duration: Math.max(1, Math.round(newDuration)),
    new_speed: newSpeed,
    linked_item_ids: linkedIds,
    keep_speed_curve: options?.keepSpeedCurve === true,
  }
  const rippleMode: RateStretchRippleModeCommand = options?.rippleOverlapOnly
    ? 'overlapOnly'
    : 'always'
  await rateStretchItems(
    [target],
    rippleMode,
    {
      type: 'RATE_STRETCH_ITEM',
      payload: { id, newFrom, newDuration, newSpeed },
    },
    { throwOnRefusal: options?.throwOnRefusal },
  )
}

function buildResetSpeedTarget(
  items: TimelineItem[],
  id: string,
  fps: number,
  processedIds: Set<string>,
): RateStretchTargetCommand | null {
  const TOLERANCE = 0.01
  if (processedIds.has(id)) return null
  const item = items.find((i) => i.id === id)
  if (!item || (item.type !== 'video' && item.type !== 'audio')) return null

  const currentSpeed = item.speed || 1
  if (Math.abs(currentSpeed - 1) <= TOLERANCE && item.speedCurve === undefined) return null

  const synchronizedItems = getSynchronizedLinkedItemsForEdit(
    items,
    id,
    isLinkedSelectionEnabled(),
  )
  for (const si of synchronizedItems) processedIds.add(si.id)

  const sourceFps = item.sourceFps ?? fps
  const effectiveSourceFrames =
    item.sourceEnd !== undefined && item.sourceStart !== undefined
      ? item.sourceEnd - item.sourceStart
      : timelineToSourceFrames(item.durationInFrames, currentSpeed, fps, sourceFps)

  const newDuration = Math.max(
    1,
    Math.round(sourceToTimelineFrames(effectiveSourceFrames, 1, sourceFps, fps)),
  )
  return {
    item_id: id,
    new_from: Math.max(0, Math.round(item.from)),
    new_duration: newDuration,
    new_speed: 1,
    linked_item_ids: synchronizedItems.filter((si) => si.id !== id).map((si) => si.id),
    keep_speed_curve: false,
  }
}

export async function resetSpeedWithRipple(
  itemIds: string[],
  options?: { throwOnRefusal?: boolean },
): Promise<void> {
  const { items } = useItemsStore.getState()
  const fps = useTimelineSettingsStore.getState().fps
  const processedIds = new Set<string>()
  const targets: RateStretchTargetCommand[] = []
  for (const id of itemIds) {
    const target = buildResetSpeedTarget(items, id, fps, processedIds)
    if (target) targets.push(target)
  }
  if (targets.length === 0) return
  await rateStretchItems(
    targets,
    'growthOnly',
    {
      type: 'RESET_SPEED_WITH_RIPPLE',
      payload: { itemIds },
    },
    options,
  )
}
