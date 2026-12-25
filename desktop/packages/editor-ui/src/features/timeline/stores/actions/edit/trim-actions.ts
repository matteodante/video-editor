import { toast } from 'sonner'
import { i18n } from '@/i18n'
import { createLogger } from '@/shared/logging/logger'
import { secondsToFrame, toRate } from '@/studio/time'
import { useItemsStore } from '../../items-store'
import { useTransitionsStore } from '../../transitions-store'
import { useTimelineSettingsStore } from '../../timeline-settings-store'
import { getActiveSessionCompositionId, useSessionStore } from '../../session-store'
import { notifyRefusedChange, refuseSessionEdit } from '../../session-refusal'
import { useMediaLibraryStore } from '../../../deps/media-library-store'
import { reportSessionTransitionBreakages } from '../shared'
import { useSelectionStore } from '@/shared/state/selection'
import { getEditLockedTrackIds } from '../../../utils/linked-items'
import type { TimelineItem } from '@/types/timeline'
import { isLinkedSelectionEnabled, requestPostEditWarmForItems } from './shared'
import {
  buildEdgeTrimCommand,
  buildRippleTrimCommand,
  buildRollTrimCommand,
  buildSlideTrimCommand,
  buildSlipTrimCommand,
  type TrimCommand,
  type TrimCommandContext,
} from './trim-commands'

const log = createLogger('TrimActions')

interface SynchronizedTrimOptions {
  forceLinked?: boolean
  itemIds?: readonly string[]
  throwOnRefusal?: boolean
}

async function dispatchEdgeTrim(
  id: string,
  handle: 'start' | 'end',
  trimAmount: number,
  options: SynchronizedTrimOptions & { breakTransitionIds?: readonly string[] },
): Promise<void> {
  const built = buildEdgeTrimCommand(readTrimCommandContext(), id, handle, trimAmount, {
    forceLinked: options.forceLinked,
    itemIds: options.itemIds,
    breakTransitionIds: options.breakTransitionIds,
  })
  if (!built) return
  const transitionsBefore = useTransitionsStore.getState().transitions
  const commandType = handle === 'start' ? 'TRIM_ITEM_START' : 'TRIM_ITEM_END'
  try {
    const delta = await useSessionStore.getState().dispatchCommand(
      built.command,
      {
        type: commandType,
        payload: {
          id,
          handle,
          trimAmount,
          itemIds: options.itemIds,
          ...(options.breakTransitionIds?.length
            ? { removedTransitionCount: options.breakTransitionIds.length }
            : {}),
        },
      },
      undefined,
      undefined,
      built.seed,
    )
    if (!delta) return
    useTimelineSettingsStore.getState().markDirty()
    requestPostEditWarmForItems(delta.affectedItemIds)
    reportSessionTransitionBreakages(delta, transitionsBefore)
  } catch (error) {
    log.warn('edgeTrim refused', error)
    if (options.throwOnRefusal) throw error
    notifyRefusedChange(error)
  }
}

export async function trimItemStart(
  id: string,
  trimAmount: number,
  options: SynchronizedTrimOptions = {},
): Promise<void> {
  await dispatchEdgeTrim(id, 'start', trimAmount, options)
}

export async function trimItemEnd(
  id: string,
  trimAmount: number,
  options: SynchronizedTrimOptions = {},
): Promise<void> {
  await dispatchEdgeTrim(id, 'end', trimAmount, options)
}

export async function trimItemBreakingTransition(
  id: string,
  handle: 'start' | 'end',
  trimAmount: number,
  transitionIdsToRemove: string[],
  options: Pick<SynchronizedTrimOptions, 'itemIds'> = {},
): Promise<void> {
  await dispatchEdgeTrim(id, handle, trimAmount, {
    ...options,
    breakTransitionIds: transitionIdsToRemove,
  })
}

function readTrimCommandContext(): TrimCommandContext {
  const { items, tracks } = useItemsStore.getState()
  const timelineFps = useTimelineSettingsStore.getState().fps
  const { mediaById } = useMediaLibraryStore.getState()
  return {
    items,
    tracks,
    linkedSelectionEnabled: isLinkedSelectionEnabled(),
    mediaFrames: (item) => {
      const media = item.mediaId ? mediaById[item.mediaId] : undefined
      if (!media || !(media.duration > 0)) return undefined
      const sourceRate = toRate(item.sourceFps ?? timelineFps)
      return Math.max(1, secondsToFrame(sourceRate, media.duration))
    },
    compositionId: getActiveSessionCompositionId(),
    newId: () => crypto.randomUUID(),
  }
}

type TrimKind = 'ripple' | 'roll' | 'slip' | 'slide'

const TRIM_COMMAND_TYPE: Record<TrimKind, string> = {
  ripple: 'RIPPLE_EDIT',
  roll: 'ROLLING_EDIT',
  slip: 'SLIP_EDIT',
  slide: 'SLIDE_EDIT',
}

async function dispatchTrim(
  kind: TrimKind,
  built: TrimCommand | null,
  payload: Record<string, unknown>,
): Promise<void> {
  if (!built) return
  if (refuseSessionEdit(kind, useSessionStore.getState().sessionRefusal)) return
  const transitionsBefore = useTransitionsStore.getState().transitions
  try {
    const delta = await useSessionStore
      .getState()
      .dispatchCommand(
        built.command,
        { type: TRIM_COMMAND_TYPE[kind], payload },
        undefined,
        undefined,
        built.seed,
      )
    if (!delta) return
    useTimelineSettingsStore.getState().markDirty()
    requestPostEditWarmForItems(delta.affectedItemIds)
    reportSessionTransitionBreakages(delta, transitionsBefore)
  } catch (error) {
    log.warn(`${built.command.op} refused`, error)
    toast.warning(i18n.t(`trimCommands.${kind}Refused`))
  }
}

export function rippleTrimItem(
  id: string,
  handle: 'start' | 'end',
  trimDelta: number,
): Promise<void> {
  return dispatchTrim(
    'ripple',
    buildRippleTrimCommand(readTrimCommandContext(), id, handle, trimDelta),
    { id, handle, trimDelta },
  )
}

export function rollingTrimItems(
  leftId: string,
  rightId: string,
  editPointDelta: number,
): Promise<void> {
  return dispatchTrim(
    'roll',
    buildRollTrimCommand(readTrimCommandContext(), leftId, rightId, editPointDelta),
    { leftId, rightId, editPointDelta },
  )
}

export function slipItem(id: string, slipDelta: number): Promise<void> {
  return dispatchTrim('slip', buildSlipTrimCommand(readTrimCommandContext(), id, slipDelta), {
    id,
    slipDelta,
  })
}

export function slideItem(id: string, slideDelta: number): Promise<void> {
  return dispatchTrim('slide', buildSlideTrimCommand(readTrimCommandContext(), id, slideDelta), {
    id,
    slideDelta,
  })
}

export function resolveTrimToPlayheadTarget(
  itemId: string | null,
  playheadFrame: number,
): TimelineItem | null {
  const frame = Math.round(playheadFrame)
  const { items, tracks, itemById } = useItemsStore.getState()
  const locked = new Set(getEditLockedTrackIds(tracks))
  const isEligible = (item: TimelineItem | undefined): item is TimelineItem =>
    item !== undefined &&
    !locked.has(item.trackId) &&
    frame > item.from &&
    frame < item.from + item.durationInFrames

  if (itemId !== null) {
    return isEligible(itemById[itemId]) ? itemById[itemId]! : null
  }

  const { selectedItemIds, activeTrackId } = useSelectionStore.getState()
  if (selectedItemIds.length > 0) {
    const eligibleSelected = selectedItemIds
      .map((id) => itemById[id])
      .filter(isEligible)
    if (eligibleSelected.length === 0) return null
    return eligibleSelected.find((item) => item.type !== 'audio') ?? eligibleSelected[0]!
  }

  const eligibleAll = items.filter(isEligible)
  if (eligibleAll.length === 0) return null
  if (activeTrackId) {
    const onActive = eligibleAll.find((item) => item.trackId === activeTrackId)
    if (onActive) return onActive
  }
  const trackOrder = new Map(tracks.map((track, idx) => [track.id, track.order ?? idx]))
  const sorted = [...eligibleAll].sort(
    (a, b) => (trackOrder.get(a.trackId) ?? 0) - (trackOrder.get(b.trackId) ?? 0),
  )
  return sorted.find((item) => item.type !== 'audio') ?? sorted[0]!
}

export async function trimItemToPlayhead(
  itemId: string | null,
  edge: 'start' | 'end',
  mode: 'ripple' | 'plain',
  playheadFrame: number,
): Promise<boolean> {
  const target = resolveTrimToPlayheadTarget(itemId, playheadFrame)
  if (!target) return false

  const frame = Math.round(playheadFrame)
  const delta =
    edge === 'start' ? frame - target.from : frame - (target.from + target.durationInFrames)
  if (delta === 0) return false

  if (mode === 'ripple') {
    await rippleTrimItem(target.id, edge, delta)
  } else if (edge === 'start') {
    await trimItemStart(target.id, delta)
  } else {
    await trimItemEnd(target.id, delta)
  }
  return true
}
