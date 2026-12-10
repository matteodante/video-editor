import type { TimelineItem, VideoItem } from '@/types/timeline'
import type { Transition } from '@/types/transition'
import { clipSourcePosition } from '@/studio/speed'
import { findHandleNeighborWithTransitions, type TrimHandle } from '../deps/timeline-edit-preview'

/**
 * The trim gesture in progress, read from the timeline's edit preview stores. Deltas are the stores' own:
 * `trimDelta`, `delta` and `slideDelta` are timeline frames by which the dragged edge moves (positive is to
 * the right); `slipDelta` is source frames added to the clip's source window.
 */
export type TrimEdit =
  | { readonly kind: 'ripple'; readonly itemId: string; readonly handle: TrimHandle; readonly trimDelta: number }
  | {
      readonly kind: 'roll'
      /** The dragged clip: the left one of the cut for `handle: 'end'`, the right one for `'start'`. */
      readonly itemId: string
      readonly neighborId: string
      readonly handle: TrimHandle
      readonly delta: number
    }
  | { readonly kind: 'slip'; readonly itemId: string; readonly slipDelta: number }
  | {
      readonly kind: 'slide'
      readonly itemId: string
      readonly leftNeighborId: string | null
      readonly rightNeighborId: string | null
      readonly slideDelta: number
    }

export type TrimEditKind = TrimEdit['kind']

/** The fields of the four edit preview stores this module reads. */
export interface TrimEditStores {
  readonly ripple: { trimmedItemId: string | null; handle: TrimHandle | null; trimDelta: number }
  readonly rolling: {
    trimmedItemId: string | null
    neighborItemId: string | null
    handle: TrimHandle | null
    neighborDelta: number
  }
  readonly slip: { itemId: string | null; slipDelta: number }
  readonly slide: {
    itemId: string | null
    leftNeighborId: string | null
    rightNeighborId: string | null
    slideDelta: number
  }
}

export type TrimPreviewEmptyReason = 'no-clip-before' | 'no-clip-after' | 'no-video'

export type TrimPreviewSide =
  | {
      readonly kind: 'frame'
      readonly itemId: string
      readonly mediaId: string
      readonly label: string
      /** Frame of the media file at `sourceFps`, inside the file. */
      readonly sourceFrame: number
      readonly sourceFps: number
    }
  | { readonly kind: 'empty'; readonly reason: TrimPreviewEmptyReason }

/**
 * The two frames either side of the edit. For ripple, roll and slide, `outgoing` is the last frame before
 * the cut and `incoming` the first frame after it; for slip they are the slipped clip's first and last frames.
 */
export interface TrimPreviewFrames {
  readonly kind: TrimEditKind
  readonly outgoing: TrimPreviewSide
  readonly incoming: TrimPreviewSide
}

/** The active trim gesture, or null when no ripple, roll, slip or slide drag is in progress. */
export function readTrimEdit(stores: TrimEditStores): TrimEdit | null {
  const { ripple, rolling, slip, slide } = stores
  if (rolling.trimmedItemId && rolling.neighborItemId && rolling.handle) {
    return {
      kind: 'roll',
      itemId: rolling.trimmedItemId,
      neighborId: rolling.neighborItemId,
      handle: rolling.handle,
      delta: rolling.neighborDelta,
    }
  }
  if (ripple.trimmedItemId && ripple.handle) {
    return { kind: 'ripple', itemId: ripple.trimmedItemId, handle: ripple.handle, trimDelta: ripple.trimDelta }
  }
  if (slip.itemId) return { kind: 'slip', itemId: slip.itemId, slipDelta: slip.slipDelta }
  if (slide.itemId) {
    return {
      kind: 'slide',
      itemId: slide.itemId,
      leftNeighborId: slide.leftNeighborId,
      rightNeighborId: slide.rightNeighborId,
      slideDelta: slide.slideDelta,
    }
  }
  return null
}

/**
 * A clip as the edit leaves it, in terms of the unedited clip: the clip frames whose content it then shows
 * first and last, and the source frames a slip adds to every frame.
 */
interface EditedClip {
  readonly firstFrame: number
  readonly lastFrame: number
  readonly sourceShift: number
}

type EditOf = (item: VideoItem) => EditedClip

const NO_CLIP_BEFORE: TrimPreviewSide = { kind: 'empty', reason: 'no-clip-before' }
const NO_CLIP_AFTER: TrimPreviewSide = { kind: 'empty', reason: 'no-clip-after' }
const NO_VIDEO: TrimPreviewSide = { kind: 'empty', reason: 'no-video' }

/**
 * The frames the 2-up trim preview shows for `edit`, or null when the edited clip is not on the timeline.
 * A trim keeps what every remaining clip frame shows (the session re-times a clip without moving its
 * content), so an edge frame is the unedited clip's source frame at a clip frame: `delta` for a moved
 * start, `duration + delta - 1` for a moved end. A slip shifts the source window instead. Clip frames map
 * to source frames as the program maps them (`clipSourcePosition`, the port of Rust `clip_source_position`).
 */
export function resolveTrimPreviewFrames(
  edit: TrimEdit,
  items: TimelineItem[],
  transitions: Transition[],
  timelineFps: number,
): TrimPreviewFrames | null {
  const find = (id: string | null) => (id ? (items.find((item) => item.id === id) ?? null) : null)
  const item = find(edit.itemId)
  if (!item) return null

  const lastClipFrame = (video: VideoItem) => Math.max(0, wholeFrames(video.durationInFrames) - 1)
  const untrimmed: EditOf = (video) => ({ firstFrame: 0, lastFrame: lastClipFrame(video), sourceShift: 0 })
  const endMovedBy =
    (delta: number): EditOf =>
    (video) => ({
      firstFrame: 0,
      lastFrame: Math.max(0, lastClipFrame(video) + wholeFrames(delta)),
      sourceShift: 0,
    })
  const startMovedBy =
    (delta: number): EditOf =>
    (video) => ({ firstFrame: wholeFrames(delta), lastFrame: lastClipFrame(video), sourceShift: 0 })
  const last = (clip: TimelineItem | null, missing: TrimPreviewSide, editOf: EditOf) =>
    edgeSide(clip, 'last', missing, editOf, timelineFps)
  const first = (clip: TimelineItem | null, missing: TrimPreviewSide, editOf: EditOf) =>
    edgeSide(clip, 'first', missing, editOf, timelineFps)

  switch (edit.kind) {
    case 'ripple': {
      if (edit.handle === 'end') {
        const next = findHandleNeighborWithTransitions(item, 'end', items, transitions)
        return {
          kind: 'ripple',
          outgoing: last(item, NO_CLIP_BEFORE, endMovedBy(edit.trimDelta)),
          incoming: first(next, NO_CLIP_AFTER, untrimmed),
        }
      }
      const previous = findHandleNeighborWithTransitions(item, 'start', items, transitions)
      return {
        kind: 'ripple',
        outgoing: last(previous, NO_CLIP_BEFORE, untrimmed),
        incoming: first(item, NO_CLIP_AFTER, startMovedBy(edit.trimDelta)),
      }
    }
    case 'roll': {
      const neighbor = find(edit.neighborId)
      const [left, right] = edit.handle === 'end' ? [item, neighbor] : [neighbor, item]
      return {
        kind: 'roll',
        outgoing: last(left, NO_CLIP_BEFORE, endMovedBy(edit.delta)),
        incoming: first(right, NO_CLIP_AFTER, startMovedBy(edit.delta)),
      }
    }
    case 'slip': {
      const slipped: EditOf = (video) => ({ ...untrimmed(video), sourceShift: wholeFrames(edit.slipDelta) })
      return {
        kind: 'slip',
        outgoing: first(item, NO_CLIP_BEFORE, slipped),
        incoming: last(item, NO_CLIP_AFTER, slipped),
      }
    }
    case 'slide':
      return {
        kind: 'slide',
        outgoing: last(find(edit.leftNeighborId), NO_CLIP_BEFORE, endMovedBy(edit.slideDelta)),
        incoming: first(find(edit.rightNeighborId), NO_CLIP_AFTER, startMovedBy(edit.slideDelta)),
      }
  }
}

/**
 * The first or last frame the program shows of `clip` once `editOf` applies, a reversed clip included.
 * Clamped to the media file.
 */
function edgeSide(
  clip: TimelineItem | null,
  edge: 'first' | 'last',
  missing: TrimPreviewSide,
  editOf: EditOf,
  timelineFps: number,
): TrimPreviewSide {
  if (!clip) return missing
  if (clip.type !== 'video' || !clip.mediaId) return NO_VIDEO
  const edited = editOf(clip)
  const clipFrame = edge === 'first' ? edited.firstFrame : edited.lastFrame
  const sourceFps =
    clip.sourceFps !== undefined && Number.isFinite(clip.sourceFps) && clip.sourceFps > 0
      ? clip.sourceFps
      : timelineFps
  const speed = clip.speed !== undefined && Number.isFinite(clip.speed) && clip.speed > 0 ? clip.speed : 1
  const frame = clipSourcePosition({ ...clip, sourceFps, speed }, clipFrame, timelineFps).frame + edited.sourceShift
  return {
    kind: 'frame',
    itemId: clip.id,
    mediaId: clip.mediaId,
    label: clip.label,
    sourceFrame: clampToSource(frame, clip.sourceDuration),
    sourceFps,
  }
}

/** `frames` as a whole number of frames; anything not finite counts as none. */
function wholeFrames(frames: number): number {
  return Number.isFinite(frames) ? Math.round(frames) : 0
}

function clampToSource(frame: number, sourceDuration: number | undefined): number {
  const atLeastZero = Math.max(0, frame)
  if (sourceDuration === undefined || !Number.isFinite(sourceDuration) || sourceDuration <= 0) {
    return atLeastZero
  }
  return Math.min(atLeastZero, Math.max(0, Math.floor(sourceDuration) - 1))
}

/** Whether the 2-up has anything to draw: at least one side is a video frame. */
export function hasTrimPreviewVideo(frames: TrimPreviewFrames | null): frames is TrimPreviewFrames {
  return frames !== null && (frames.outgoing.kind === 'frame' || frames.incoming.kind === 'frame')
}
