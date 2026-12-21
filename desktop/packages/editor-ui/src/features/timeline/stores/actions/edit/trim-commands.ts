import type { AttachedCaptionCommand, EditorCommand } from '@editor/host-bridge'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import type { DisplayMetaSeed } from '../../session-store'
import { seedSplitRightHalves, splitLinkGroupIds } from '../../display-meta-seed'
import { isTrackSyncLockEnabled } from '../../../utils/track-sync-lock'
import { getAttachedCaptionItemIds, getEditLockedTrackIds } from '../../../utils/linked-items'
import {
  getSynchronizedLinkedCounterpartPairForEdit,
  getSynchronizedLinkedItemsForEdit,
} from '../linked-edit'

/** The timeline UI state a trim command is built from. */
export interface TrimCommandContext {
  items: TimelineItem[]
  tracks: readonly TimelineTrack[]
  linkedSelectionEnabled: boolean
  /** Length of an item's media in its own source frames, when the media library knows it. */
  mediaFrames: (item: TimelineItem) => number | undefined
  /** `composition_id` of the open timeline; `undefined` at the root. */
  compositionId: string | undefined
  /** Fresh ids for split right halves and their link groups. */
  newId: () => string
}

export interface TrimCommand {
  command: EditorCommand
  /** Display metadata for the right halves the command cuts on sync-locked tracks. */
  seed?: DisplayMetaSeed
}

function findItem(items: readonly TimelineItem[], id: string): TimelineItem | undefined {
  return items.find((item) => item.id === id)
}

/**
 * The anchor's synchronized linked partners the edit carries along, as the old store actions
 * resolved them (only when linked selection is on). Partners on locked tracks stay where they
 * are, as a plain trim leaves them; the session would refuse the whole edit otherwise.
 */
function linkedPartners(
  ctx: Pick<TrimCommandContext, 'items' | 'linkedSelectionEnabled'>,
  anchorId: string,
  locked: readonly string[],
): TimelineItem[] {
  return getSynchronizedLinkedItemsForEdit(ctx.items, anchorId, ctx.linkedSelectionEnabled).filter(
    (item) => item.id !== anchorId && !locked.includes(item.trackId),
  )
}

// Older trim commands (including recovery journals) use [] to infer partners from stored
// groups. Explicitly request a solo edit when no synchronized, unlocked partner was chosen.
function trimPartners(partners: readonly TimelineItem[]) {
  return partners.length
    ? { linked_item_ids: partners.map((item) => item.id) }
    : { linked_selection: false }
}

/**
 * Media lengths in source frames, by media id, for the timed items an edit can extend or slip.
 * The session reads a video clip's own `sourceDuration` but never an audio item's, so every
 * known length goes in.
 */
function mediaDurations(
  ctx: TrimCommandContext,
  items: readonly TimelineItem[],
): Record<string, number> {
  const durations: Record<string, number> = {}
  for (const item of items) {
    if ((item.type !== 'video' && item.type !== 'audio') || !item.mediaId) continue
    const frames = item.sourceDuration ?? ctx.mediaFrames(item)
    if (frames !== undefined && Number.isFinite(frames) && frames > 0) {
      durations[item.mediaId] = frames
    }
  }
  return durations
}

/** Items on the same track that end where `item` starts or start where it ends. */
function abuttingItems(items: readonly TimelineItem[], item: TimelineItem): TimelineItem[] {
  const end = item.from + item.durationInFrames
  return items.filter(
    (other) =>
      other.id !== item.id &&
      other.trackId === item.trackId &&
      (other.from + other.durationInFrames === item.from || other.from === end),
  )
}

/**
 * `rippleTrim` for moving `edge` of `itemId` by `delta` timeline frames (positive is later).
 *
 * The session cuts each sync-locked track at the edit point (the anchor's start for a start
 * edge, its end for an end edge), so every item there that straddles that frame gets a split
 * id and display metadata for its right half. An extend splits all of them; a shrink splits
 * those that span the whole removed range, a subset, and ignores the other ids.
 */
export function buildRippleTrimCommand(
  ctx: TrimCommandContext,
  itemId: string,
  edge: 'start' | 'end',
  delta: number,
): TrimCommand | null {
  const frames = Math.round(delta)
  const anchor = findItem(ctx.items, itemId)
  if (frames === 0 || !anchor) return null

  const locked = getEditLockedTrackIds(ctx.tracks)
  const partners = linkedPartners(ctx, itemId, locked)
  const memberTracks = new Set([anchor, ...partners].map((item) => item.trackId))
  const syncLocked = ctx.tracks
    .filter((track) =>
      !track.isGroup && !locked.includes(track.id) && isTrackSyncLockEnabled(track) && !memberTracks.has(track.id),
    )
    .map((track) => track.id)

  const editPoint = edge === 'start' ? anchor.from : anchor.from + anchor.durationInFrames
  const splitIds: Record<string, string> = {}
  for (const item of ctx.items) {
    if (
      syncLocked.includes(item.trackId) &&
      item.from < editPoint &&
      editPoint < item.from + item.durationInFrames
    ) {
      splitIds[item.id] = ctx.newId()
    }
  }
  const splitGroupIds = splitLinkGroupIds(ctx.items, splitIds, ctx.newId)

  return {
    command: {
      op: 'rippleTrim',
      composition_id: ctx.compositionId,
      item_id: itemId,
      edge,
      delta: frames,
      ...trimPartners(partners),
      sync_locked_track_ids: syncLocked,
      locked_track_ids: locked,
      split_ids: splitIds,
      split_group_ids: splitGroupIds,
      media_durations: mediaDurations(ctx, [anchor, ...partners]),
    },
    seed:
      Object.keys(splitIds).length > 0
        ? { itemsById: seedSplitRightHalves(ctx.items, splitIds, splitGroupIds) }
        : undefined,
  }
}

/** `rollTrim` for moving the edit point between `leftId` and `rightId` by `delta` timeline frames. */
export function buildRollTrimCommand(
  ctx: TrimCommandContext,
  leftId: string,
  rightId: string,
  delta: number,
): TrimCommand | null {
  const frames = Math.round(delta)
  const left = findItem(ctx.items, leftId)
  const right = findItem(ctx.items, rightId)
  if (frames === 0 || !left || !right) return null

  const locked = getEditLockedTrackIds(ctx.tracks)
  const counterparts = getSynchronizedLinkedCounterpartPairForEdit(
    ctx.items,
    leftId,
    rightId,
    ctx.linkedSelectionEnabled,
  )
  const pair =
    counterparts && !locked.includes(counterparts.leftCounterpart.trackId) ? counterparts : null

  return {
    command: {
      op: 'rollTrim',
      composition_id: ctx.compositionId,
      left_item_id: leftId,
      right_item_id: rightId,
      delta: frames,
      ...(pair
        ? { linked_edits: [{ leftItemId: pair.leftCounterpart.id, rightItemId: pair.rightCounterpart.id }] }
        : { linked_selection: false }),
      locked_track_ids: locked,
      media_durations: mediaDurations(
        ctx,
        pair ? [left, right, pair.leftCounterpart, pair.rightCounterpart] : [left, right],
      ),
    },
  }
}

/**
 * `slipTrim` for moving the source window of `itemId` by `sourceDelta` of its own source frames
 * (positive shows later material). The slip gesture already measures the drag in those frames,
 * speed and source rate included; the session converts it for linked partners.
 */
export function buildSlipTrimCommand(
  ctx: TrimCommandContext,
  itemId: string,
  sourceDelta: number,
): TrimCommand | null {
  const frames = Math.round(sourceDelta)
  const anchor = findItem(ctx.items, itemId)
  if (frames === 0 || !anchor) return null

  const locked = getEditLockedTrackIds(ctx.tracks)
  const partners = linkedPartners(ctx, itemId, locked)
  return {
    command: {
      op: 'slipTrim',
      composition_id: ctx.compositionId,
      item_id: itemId,
      delta: frames,
      ...trimPartners(partners),
      locked_track_ids: locked,
      media_durations: mediaDurations(ctx, [anchor, ...partners]),
    },
  }
}

/**
 * `slideTrim` for moving `itemId` by `delta` timeline frames. The session finds the neighbours
 * that abut each slid clip, trims them, and derives clip `originId` continuity directly from its
 * own stored item metadata.
 */
export function buildSlideTrimCommand(
  ctx: TrimCommandContext,
  itemId: string,
  delta: number,
): TrimCommand | null {
  const frames = Math.round(delta)
  const anchor = findItem(ctx.items, itemId)
  if (frames === 0 || !anchor) return null

  const locked = getEditLockedTrackIds(ctx.tracks)
  const members = [anchor, ...linkedPartners(ctx, itemId, locked)]
  const neighbours = members.flatMap((member) => abuttingItems(ctx.items, member))
  return {
    command: {
      op: 'slideTrim',
      composition_id: ctx.compositionId,
      item_id: itemId,
      delta: frames,
      ...trimPartners(members.slice(1)),
      locked_track_ids: locked,
      media_durations: mediaDurations(ctx, [...members, ...neighbours]),
    },
  }
}

export interface EdgeTrimCommandOptions {
  forceLinked?: boolean
  itemIds?: readonly string[]
  breakTransitionIds?: readonly string[]
}

/**
 * `edgeTrim` for moving `edge` of `itemId` and its synchronized partners in place (no ripple).
 * Passes explicit `linked_item_ids` (including `[]` for solo trims) and attached caption bindings
 * so Rust owns clamping, source timing, keyframe shifting, caption clipping, and transition repair.
 */
export function buildEdgeTrimCommand(
  ctx: TrimCommandContext,
  itemId: string,
  edge: 'start' | 'end',
  delta: number,
  options: EdgeTrimCommandOptions = {},
): TrimCommand | null {
  const frames = Math.round(delta)
  const anchor = findItem(ctx.items, itemId)
  const breakIds = options.breakTransitionIds ?? []
  if ((frames === 0 && breakIds.length === 0) || !anchor) return null

  const locked = getEditLockedTrackIds(ctx.tracks)
  const itemById = new Map(ctx.items.map((item) => [item.id, item]))
  let partners: TimelineItem[]
  if (options.itemIds !== undefined) {
    const seen = new Set<string>([itemId])
    partners = []
    for (const id of options.itemIds) {
      if (seen.has(id)) continue
      const found = itemById.get(id)
      if (!found || locked.includes(found.trackId)) continue
      seen.add(id)
      partners.push(found)
    }
  } else {
    const linked = options.forceLinked === true || ctx.linkedSelectionEnabled
    partners = getSynchronizedLinkedItemsForEdit(ctx.items, itemId, linked).filter(
      (item) => item.id !== itemId && !locked.includes(item.trackId),
    )
  }

  const members = [anchor, ...partners]
  const didShrink = edge === 'start' ? frames > 0 : frames < 0
  const attachedCaptions: AttachedCaptionCommand[] = []
  if (didShrink) {
    for (const member of members) {
      if (member.type === 'text') continue
      for (const captionId of getAttachedCaptionItemIds(ctx.items, member.id)) {
        attachedCaptions.push({ captionId, clipId: member.id })
      }
    }
  }

  return {
    command: {
      op: 'edgeTrim',
      composition_id: ctx.compositionId,
      item_id: itemId,
      edge,
      delta: frames,
      linked_item_ids: partners.map((item) => item.id),
      locked_track_ids: locked,
      ...(breakIds.length > 0 ? { break_transition_ids: [...breakIds] } : {}),
      ...(attachedCaptions.length > 0 ? { attached_captions: attachedCaptions } : {}),
      media_durations: mediaDurations(ctx, members),
    },
  }
}
