import { toast } from 'sonner'
import { i18n } from '@/i18n'
import { createLogger } from '@/shared/logging/logger'
import { secondsToFrame, toRate } from '@/studio/time'
import { useItemsStore } from '../../items-store'
import { useTransitionsStore } from '../../transitions-store'
import { useKeyframesStore } from '../../keyframes-store'
import { useTimelineSettingsStore } from '../../timeline-settings-store'
import { getActiveSessionCompositionId, useSessionStore } from '../../session-store'
import { notifyRefusedChange, refuseSessionEdit } from '../../session-refusal'
import { useMediaLibraryStore } from '../../../deps/media-library-store'
import { execute, applyTransitionRepairs, reportSessionTransitionBreakages } from '../shared'
import { getSynchronizedLinkedItemsForEdit } from '../linked-edit'
import { getAttachedCaptionItemIds } from '../../../utils/linked-items'
import { clampToAdjacentItems, clampTrimAmount } from '../../../utils/trim-utils'
import { getTransitionLinkedIds } from '../../items-store-indexes'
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
import type { TimelineItem } from '@/types/timeline'

const log = createLogger('TrimActions')

function keepTightestDelta(requested: number, candidate: number): number {
  return requested < 0 ? Math.max(requested, candidate) : Math.min(requested, candidate)
}

interface SynchronizedTrimOptions {
  forceLinked?: boolean
  itemIds?: readonly string[]
}

function getSynchronizedTrimItems(
  items: TimelineItem[],
  anchorId: string,
  options: SynchronizedTrimOptions,
): TimelineItem[] {
  const linkedSelectionEnabled = options.forceLinked === true || isLinkedSelectionEnabled()
  const requestedIds = [
    anchorId,
    ...(options.itemIds ?? []).filter((itemId) => itemId !== anchorId),
  ]
  const synchronizedById = new Map<string, TimelineItem>()

  if (options.itemIds !== undefined) {
    const itemById = new Map(items.map((item) => [item.id, item]))
    for (const requestedId of requestedIds) {
      const requestedItem = itemById.get(requestedId)
      if (requestedItem) synchronizedById.set(requestedItem.id, requestedItem)
    }
    return Array.from(synchronizedById.values())
  }

  for (const requestedId of requestedIds) {
    for (const synchronizedItem of getSynchronizedLinkedItemsForEdit(
      items,
      requestedId,
      linkedSelectionEnabled,
    )) {
      synchronizedById.set(synchronizedItem.id, synchronizedItem)
    }
  }

  return Array.from(synchronizedById.values())
}

function trimAttachedCaptionsToClipBounds(clipIds: Iterable<string>): string[] {
  const store = useItemsStore.getState()
  const items = store.items
  const captionUpdates: Array<{ id: string; from: number; durationInFrames: number }> = []
  const captionIdsToRemove = new Set<string>()

  for (const clipId of clipIds) {
    const clip = store.itemById[clipId]
    if (!clip || clip.type === 'text') continue

    const clipStart = clip.from
    const clipEnd = clip.from + clip.durationInFrames
    for (const captionId of getAttachedCaptionItemIds(items, clipId)) {
      const caption = store.itemById[captionId]
      if (!caption || caption.type !== 'text') continue

      const captionStart = caption.from
      const captionEnd = caption.from + caption.durationInFrames
      const nextStart = Math.max(captionStart, clipStart)
      const nextEnd = Math.min(captionEnd, clipEnd)

      if (nextEnd <= nextStart) {
        captionIdsToRemove.add(caption.id)
        continue
      }

      const nextDuration = nextEnd - nextStart
      if (nextStart !== caption.from || nextDuration !== caption.durationInFrames) {
        captionUpdates.push({
          id: caption.id,
          from: nextStart,
          durationInFrames: nextDuration,
        })
      }
    }
  }

  if (captionIdsToRemove.size > 0) {
    const removedIds = Array.from(captionIdsToRemove)
    store._removeItems(removedIds)
    useKeyframesStore.getState()._removeKeyframesForItems(removedIds)
  }

  for (const update of captionUpdates) {
    if (captionIdsToRemove.has(update.id)) continue
    store._updateItem(update.id, {
      from: update.from,
      durationInFrames: update.durationInFrames,
    })
  }

  return [...captionUpdates.map((update) => update.id), ...captionIdsToRemove]
}

function applySynchronizedTrim(
  id: string,
  handle: 'start' | 'end',
  trimAmount: number,
  options: SynchronizedTrimOptions,
): void {
  const itemsStore = useItemsStore.getState()
  const itemsBefore = itemsStore.items
  const synchronizedItems = getSynchronizedTrimItems(itemsBefore, id, options)
  const anchorBefore = synchronizedItems.find((item) => item.id === id)
  if (!anchorBefore) return

  const timelineFps = useTimelineSettingsStore.getState().fps
  let synchronizedTrimAmount = trimAmount
  for (const synchronizedItem of synchronizedItems) {
    const sourceClampedAmount = clampTrimAmount(
      synchronizedItem,
      handle,
      synchronizedTrimAmount,
      timelineFps,
    ).clampedAmount
    synchronizedTrimAmount = keepTightestDelta(
      synchronizedTrimAmount,
      clampToAdjacentItems(
        synchronizedItem,
        handle,
        sourceClampedAmount,
        itemsBefore,
        getTransitionLinkedIds(synchronizedItem.id),
      ),
    )
  }

  if (handle === 'start') {
    itemsStore._trimItemStart(id, synchronizedTrimAmount, { skipAdjacentClamp: true })
  } else {
    itemsStore._trimItemEnd(id, synchronizedTrimAmount, { skipAdjacentClamp: true })
  }

  const anchorAfter = useItemsStore.getState().itemById[id]
  const actualTrimAmount =
    handle === 'start'
      ? anchorAfter
        ? anchorAfter.from - anchorBefore.from
        : 0
      : anchorAfter
        ? anchorAfter.durationInFrames - anchorBefore.durationInFrames
        : 0

  if (actualTrimAmount !== 0) {
    for (const synchronizedItem of synchronizedItems) {
      if (synchronizedItem.id === id) continue

      if (handle === 'start') {
        itemsStore._trimItemStart(synchronizedItem.id, actualTrimAmount, {
          skipAdjacentClamp: true,
        })
      } else {
        itemsStore._trimItemEnd(synchronizedItem.id, actualTrimAmount, { skipAdjacentClamp: true })
      }
    }
  }

  const didShrink = handle === 'start' ? actualTrimAmount > 0 : actualTrimAmount < 0
  const affectedCaptionIds = didShrink
    ? trimAttachedCaptionsToClipBounds(synchronizedItems.map((item) => item.id))
    : []
  const affectedIds = synchronizedItems.map((item) => item.id)
  applyTransitionRepairs(affectedIds)
  requestPostEditWarmForItems([...affectedIds, ...affectedCaptionIds])
  useTimelineSettingsStore.getState().markDirty()
}

function canDispatchSessionCommand(): boolean {
  const state = useSessionStore.getState()
  return (
    state.sessionOpen &&
    state.transactionDepth === 0 &&
    typeof window !== 'undefined' &&
    Boolean(window.editorHost?.session)
  )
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
    notifyRefusedChange(error)
  }
}

/**
 * Synchronous store-level start trim reserved strictly for synchronous Studio SDK transactions.
 * Interactive UI callers must use `trimItemStart` (authoritative Rust `edgeTrim`).
 */
export function trimItemStartSync(
  id: string,
  trimAmount: number,
  options: SynchronizedTrimOptions = {},
): void {
  execute(
    'TRIM_ITEM_START',
    () => {
      applySynchronizedTrim(id, 'start', trimAmount, options)
    },
    { id, trimAmount, itemIds: options.itemIds },
  )
}

/**
 * Synchronous store-level end trim reserved strictly for synchronous Studio SDK transactions.
 * Interactive UI callers must use `trimItemEnd` (authoritative Rust `edgeTrim`).
 */
export function trimItemEndSync(
  id: string,
  trimAmount: number,
  options: SynchronizedTrimOptions = {},
): void {
  execute(
    'TRIM_ITEM_END',
    () => {
      applySynchronizedTrim(id, 'end', trimAmount, options)
    },
    { id, trimAmount, itemIds: options.itemIds },
  )
}

export async function trimItemStart(
  id: string,
  trimAmount: number,
  options: SynchronizedTrimOptions = {},
): Promise<void> {
  if (canDispatchSessionCommand()) {
    await dispatchEdgeTrim(id, 'start', trimAmount, options)
    return
  }
  trimItemStartSync(id, trimAmount, options)
}

export async function trimItemEnd(
  id: string,
  trimAmount: number,
  options: SynchronizedTrimOptions = {},
): Promise<void> {
  if (canDispatchSessionCommand()) {
    await dispatchEdgeTrim(id, 'end', trimAmount, options)
    return
  }
  trimItemEndSync(id, trimAmount, options)
}

export async function trimItemBreakingTransition(
  id: string,
  handle: 'start' | 'end',
  trimAmount: number,
  transitionIdsToRemove: string[],
  options: Pick<SynchronizedTrimOptions, 'itemIds'> = {},
): Promise<void> {
  if (canDispatchSessionCommand()) {
    await dispatchEdgeTrim(id, handle, trimAmount, {
      ...options,
      breakTransitionIds: transitionIdsToRemove,
    })
    return
  }
  execute(
    handle === 'start' ? 'TRIM_ITEM_START' : 'TRIM_ITEM_END',
    () => {
      if (transitionIdsToRemove.length > 0) {
        useTransitionsStore.getState()._removeTransitions(transitionIdsToRemove)
      }

      applySynchronizedTrim(id, handle, trimAmount, options)
    },
    {
      id,
      handle,
      trimAmount,
      itemIds: options.itemIds,
      removedTransitionCount: transitionIdsToRemove.length,
    },
  )
}

function readTrimCommandContext(): TrimCommandContext {
  const { items, tracks } = useItemsStore.getState()
  const timelineFps = useTimelineSettingsStore.getState().fps
  const { mediaById } = useMediaLibraryStore.getState()
  return {
    items,
    tracks,
    linkedSelectionEnabled: isLinkedSelectionEnabled(),
    // In the item's source frames as the session counts them (an item without `sourceFps` counts
    // at the timeline rate), rounded the way a new item's `sourceDuration` is.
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

/**
 * Applies a trim through the session as one undo step. The returned promise settles once the
 * session's result is projected into the stores, and never rejects: a refused trim leaves the
 * timeline as it was and tells the user. The user also hears of each transition a trim removes.
 */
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

/** Slips `id` by `slipDelta` of its own source frames; positive shows later material. */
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
