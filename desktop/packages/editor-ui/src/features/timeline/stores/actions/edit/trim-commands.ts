import type { EditorCommand } from '@editor/host-bridge'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import type { DisplayMetaSeed } from '../../session-store'
import { seedSplitRightHalves, splitLinkGroupIds } from '../../display-meta-seed'
import { isTrackSyncLockEnabled } from '../../../utils/track-sync-lock'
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

function lockedTrackIds(tracks: readonly TimelineTrack[]): string[] {
  return tracks.filter((track) => track.locked).map((track) => track.id)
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

/** A trim gesture before its delta is known, as a drag starts it. */
export type TrimGesture =
  | { kind: 'ripple'; itemId: string; edge: 'start' | 'end' }
  | { kind: 'roll'; leftId: string; rightId: string }
  | { kind: 'slip'; itemId: string }
  | { kind: 'slide'; itemId: string }

/**
 * The first item with a speed curve that `gesture` would re-time, or undefined. The session
 * refuses to re-time such a clip (`video_window` in `nle_trim.rs`), so the drag should not start.
 * The items are the ones the session re-times for any delta:
 * - ripple: the anchor, its linked partners, and on each sync-locked track the items at the edit
 *   point a gap splits or a removed range trims (larger shrinks can reach further items; the
 *   session still refuses those);
 * - roll: both clips and the linked counterpart pair;
 * - slip: the anchor and its linked partners;
 * - slide: the clips abutting each slid clip. The slid clips themselves only move.
 */
export function findSpeedCurveTrimBlocker(
  ctx: Pick<TrimCommandContext, 'items' | 'tracks' | 'linkedSelectionEnabled'>,
  gesture: TrimGesture,
): TimelineItem | undefined {
  const locked = lockedTrackIds(ctx.tracks)
  const retimed: TimelineItem[] = []
  if (gesture.kind === 'roll') {
    const left = findItem(ctx.items, gesture.leftId)
    const right = findItem(ctx.items, gesture.rightId)
    const pair = getSynchronizedLinkedCounterpartPairForEdit(
      ctx.items,
      gesture.leftId,
      gesture.rightId,
      ctx.linkedSelectionEnabled,
    )
    if (left) retimed.push(left)
    if (right) retimed.push(right)
    if (pair && !locked.includes(pair.leftCounterpart.trackId)) {
      retimed.push(pair.leftCounterpart, pair.rightCounterpart)
    }
  } else {
    const anchor = findItem(ctx.items, gesture.itemId)
    if (!anchor) return undefined
    const members = [anchor, ...linkedPartners(ctx, gesture.itemId, locked)]
    if (gesture.kind === 'slide') {
      retimed.push(...members.flatMap((member) => abuttingItems(ctx.items, member)))
    } else {
      retimed.push(...members)
    }
    if (gesture.kind === 'ripple') {
      const memberTracks = new Set(members.map((item) => item.trackId))
      const editPoint = gesture.edge === 'start' ? anchor.from : anchor.from + anchor.durationInFrames
      for (const item of ctx.items) {
        const track = ctx.tracks.find((candidate) => candidate.id === item.trackId)
        if (!track || !isTrackSyncLockEnabled(track) || track.locked || memberTracks.has(track.id)) continue
        const end = item.from + item.durationInFrames
        const atEditPoint =
          gesture.edge === 'start'
            ? item.from <= editPoint && editPoint < end
            : item.from < editPoint && editPoint <= end
        if (atEditPoint) retimed.push(item)
      }
    }
  }
  return retimed.find((item) => item.speedCurve !== undefined)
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

  const locked = lockedTrackIds(ctx.tracks)
  const partners = linkedPartners(ctx, itemId, locked)
  const memberTracks = new Set([anchor, ...partners].map((item) => item.trackId))
  const syncLocked = ctx.tracks
    .filter((track) => isTrackSyncLockEnabled(track) && !memberTracks.has(track.id))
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
      linked_item_ids: partners.map((item) => item.id),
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

  const locked = lockedTrackIds(ctx.tracks)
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
      linked_edits: pair
        ? [{ leftItemId: pair.leftCounterpart.id, rightItemId: pair.rightCounterpart.id }]
        : [],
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

  const locked = lockedTrackIds(ctx.tracks)
  const partners = linkedPartners(ctx, itemId, locked)
  return {
    command: {
      op: 'slipTrim',
      composition_id: ctx.compositionId,
      item_id: itemId,
      delta: frames,
      linked_item_ids: partners.map((item) => item.id),
      locked_track_ids: locked,
      media_durations: mediaDurations(ctx, [anchor, ...partners]),
    },
  }
}

/**
 * `slideTrim` for moving `itemId` by `delta` timeline frames. The session finds the neighbours
 * that abut each slid clip and trims them; their media lengths bound how far the left one grows.
 */
export function buildSlideTrimCommand(
  ctx: TrimCommandContext,
  itemId: string,
  delta: number,
): TrimCommand | null {
  const frames = Math.round(delta)
  const anchor = findItem(ctx.items, itemId)
  if (frames === 0 || !anchor) return null

  const locked = lockedTrackIds(ctx.tracks)
  const members = [anchor, ...linkedPartners(ctx, itemId, locked)]
  const neighbours = members.flatMap((member) => abuttingItems(ctx.items, member))
  return {
    command: {
      op: 'slideTrim',
      composition_id: ctx.compositionId,
      item_id: itemId,
      delta: frames,
      linked_item_ids: members.slice(1).map((item) => item.id),
      locked_track_ids: locked,
      media_durations: mediaDurations(ctx, [...members, ...neighbours]),
    },
  }
}
