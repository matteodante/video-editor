import type {
  RateStretchRippleModeCommand,
  RateStretchTargetCommand,
} from '@editor/host-bridge'
import { toast } from 'sonner'
import { i18n } from '@/i18n'
import type { TimelineItem } from '@/types/timeline'
import type { RateStretchOptions } from '@/studio/speed'
import { usePlaybackStore } from '@/shared/state/playback'
import { useItemsStore } from '../../items-store'
import { useTransitionsStore } from '../../transitions-store'
import { useTimelineSettingsStore } from '../../timeline-settings-store'
import { useCompositionsStore } from '../../compositions-store'
import { useKeyframesStore } from '../../keyframes-store'
import { getActiveSessionCompositionId, useSessionStore } from '../../session-store'
import { notifyRefusedChange } from '../../session-refusal'
import { reportSessionTransitionBreakages } from '../shared'
import { getSynchronizedLinkedItemsForEdit } from '../linked-edit'
import { isLinkedSelectionEnabled, lockedTrackIds, requestPostEditWarmForItems } from './shared'
import {
  buildMotionSyncedRateStretchCommand,
  clampPlaybackSpeed,
  computeSpeedTargetDuration,
  resolveSingleVideoMotionDelegate,
} from './motion-speed-sync'

function sortAnchorIdsFirst(items: readonly TimelineItem[], itemIds: readonly string[]): string[] {
  const typeRank = (id: string): number => {
    const item = items.find((candidate) => candidate.id === id)
    if (!item) return 2
    return item.type === 'video' || item.type === 'composition' ? 0 : 1
  }
  return [...itemIds].sort((a, b) => typeRank(a) - typeRank(b))
}

export async function rateStretchItems(
  targets: readonly RateStretchTargetCommand[],
  rippleMode: RateStretchRippleModeCommand = 'always',
  meta: { type: string; payload?: Record<string, unknown> } = { type: 'RATE_STRETCH_ITEM' },
  options?: { throwOnRefusal?: boolean },
): Promise<void> {
  if (targets.length === 0) return
  const { items, tracks } = useItemsStore.getState()
  const activeCompId = getActiveSessionCompositionId() ?? null
  const transitionsBefore = useTransitionsStore.getState().transitions
  const plan = buildMotionSyncedRateStretchCommand({
    activeCompId,
    items,
    tracks,
    targets,
    rippleMode,
    linkedEnabled: isLinkedSelectionEnabled(),
    lockedTrackIds: lockedTrackIds(),
    timelineFps: useTimelineSettingsStore.getState().fps,
    transitions: transitionsBefore,
  })
  try {
    const delta = await useSessionStore.getState().dispatchCommand(plan.command, meta)
    if (!delta) return
    if (plan.nextActiveCompositionDuration !== undefined) {
      const lastFrame = Math.max(0, plan.nextActiveCompositionDuration - 1)
      const playback = usePlaybackStore.getState()
      if (playback.currentFrame > lastFrame) {
        playback.setCurrentFrame(lastFrame)
      }
    }
    useTimelineSettingsStore.getState().markDirty()
    requestPostEditWarmForItems(delta.affectedItemIds)
    reportSessionTransitionBreakages(delta, transitionsBefore)
  } catch (error) {
    if (options?.throwOnRefusal) throw error
    notifyRefusedChange(error)
  }
}

/** The clip whose speed this one plays: the video inside, for a clip that holds just one video. */
function speedClipOf(item: TimelineItem): TimelineItem {
  if (item.type !== 'composition') return item
  const delegate = resolveSingleVideoMotionDelegate(
    item,
    useCompositionsStore.getState().compositionById,
    useKeyframesStore.getState().keyframesByItemId,
    {
      activeCompositionId: getActiveSessionCompositionId() ?? null,
      timelineFps: useTimelineSettingsStore.getState().fps,
      items: useItemsStore.getState().items,
    },
  )
  return delegate?.videoItem ?? item
}

/** The constant speed a clip plays at, or null with a speed curve. */
export function getClipSpeed(item: TimelineItem): number | null {
  const { speed, speedCurve } = speedClipOf(item)
  return speedCurve ? null : (speed ?? 1)
}

function hasSpeedCurve(id: string): boolean {
  const item = useItemsStore.getState().itemById[id]
  return item !== undefined && speedClipOf(item).speedCurve != null
}

/** Runs a change to a constant speed and says when it replaced a speed curve. */
async function replacingSpeedCurves(ids: Iterable<string>, change: () => Promise<void>) {
  const curved = [...ids].filter(hasSpeedCurve)
  await change()
  if (curved.some((id) => !hasSpeedCurve(id))) {
    toast.info(i18n.t('timeline.speedCurveReplaced'))
  }
}

export async function setItemsSpeed(
  itemIds: readonly string[],
  newSpeed: number,
  options?: { throwOnRefusal?: boolean },
): Promise<void> {
  const clampedSpeed = clampPlaybackSpeed(newSpeed)
  const { items } = useItemsStore.getState()
  const { fps } = useTimelineSettingsStore.getState()
  const linkedEnabled = isLinkedSelectionEnabled()
  const processedIds = new Set<string>()
  const targets: RateStretchTargetCommand[] = []

  for (const id of sortAnchorIdsFirst(items, itemIds)) {
    if (processedIds.has(id)) continue
    const item = items.find((candidate) => candidate.id === id)
    if (!item || (item.type !== 'video' && item.type !== 'audio' && item.type !== 'composition')) {
      continue
    }
    const synchronized = getSynchronizedLinkedItemsForEdit(items, id, linkedEnabled)
    for (const si of synchronized) processedIds.add(si.id)
    targets.push({
      item_id: item.id,
      new_from: Math.max(0, Math.round(item.from)),
      new_duration: computeSpeedTargetDuration(item, clampedSpeed, fps),
      new_speed: clampedSpeed,
      linked_item_ids: synchronized.filter((si) => si.id !== item.id).map((si) => si.id),
      keep_speed_curve: false,
    })
  }

  if (targets.length === 0) return
  await replacingSpeedCurves(processedIds, () =>
    rateStretchItems(
      targets,
      'always',
      {
        type: 'RATE_STRETCH_ITEM',
        payload: { ids: [...itemIds], newSpeed: clampedSpeed },
      },
      options,
    ),
  )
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
  if (!item || (item.type !== 'video' && item.type !== 'audio' && item.type !== 'composition')) {
    return null
  }

  const speedClip = speedClipOf(item)
  const hasCurve = speedClip.speedCurve !== undefined
  if (Math.abs((speedClip.speed || 1) - 1) <= TOLERANCE && !hasCurve) return null

  const synchronizedItems = getSynchronizedLinkedItemsForEdit(
    items,
    id,
    isLinkedSelectionEnabled(),
  )
  for (const si of synchronizedItems) processedIds.add(si.id)

  return {
    item_id: id,
    new_from: Math.max(0, Math.round(item.from)),
    new_duration: computeSpeedTargetDuration(item, 1, fps),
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
  for (const id of sortAnchorIdsFirst(items, itemIds)) {
    const target = buildResetSpeedTarget(items, id, fps, processedIds)
    if (target) targets.push(target)
  }
  if (targets.length === 0) return
  await replacingSpeedCurves(processedIds, () =>
    rateStretchItems(
      targets,
      'growthOnly',
      {
        type: 'RESET_SPEED_WITH_RIPPLE',
        payload: { itemIds },
      },
      options,
    ),
  )
}
