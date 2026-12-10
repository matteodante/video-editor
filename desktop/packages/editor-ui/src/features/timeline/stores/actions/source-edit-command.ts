import type { EditorCommand } from '@editor/host-bridge'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import { ratesEqual, toRate } from '@/studio/time'
import { clampInMark, clampOutMark, getMarkedRange, isWholeWindow } from '@/studio/subclips/monitor'
import type { TimelineCommand } from '../commands/types'
import type { DisplayMetaSeed } from '../session-store'
import { seedSplitRightHalves } from '../display-meta-seed'
import { resolveSourceEditTrackTargets } from '../../utils/source-edit-targeting'
import { resolveEffectiveTrackStates } from '../../utils/group-utils'
import { isTrackSyncLockEnabled } from '../../utils/track-sync-lock'
import { DEFAULT_TRACK_HEIGHT } from '../../constants'

type InsertEditCommand = Extract<EditorCommand, { op: 'insertEdit' }>
type OverwriteEditCommand = Extract<EditorCommand, { op: 'overwriteEdit' }>
type EditSource = InsertEditCommand['source']

export type SourceEditMode = 'insert' | 'overwrite'

/** How a four-point edit resolves a source range and a record range of different lengths. */
export type SourceEditFit = NonNullable<InsertEditCommand['fit']>

/** An In/Out pair; `out` is exclusive. */
export interface EditMarks {
  in: number | null
  out: number | null
}

export interface SourceEditMedia {
  id: string
  type: 'video' | 'audio' | 'image' | 'lottie'
  fileName: string
  /** Rate the source monitor counts frames in; stills count in timeline frames instead. */
  fps: number
  /** Length in source frames; a still lasts 3 s of timeline frames. */
  durationFrames: number
  width?: number
  height?: number
  hasAudio: boolean
  src: string
  thumbnailUrl?: string
}

/** Everything a source edit reads, captured from the stores when the user edits. */
export interface SourceEditRequest {
  mode: SourceEditMode
  fit: SourceEditFit
  media: SourceEditMedia
  /** Name of the open subclip; the new clips take it when the edit uses its whole window. */
  subclipName: string | null
  /** Source monitor marks, in source frames. */
  sourceMarks: EditMarks
  /** Source frames the monitor plays: the open subclip's window or the whole media. */
  sourceWindow: { start: number; end: number }
  /** In/Out of the open timeline, in timeline frames. */
  recordMarks: EditMarks
  /** The Out `setInPoint` fills in when only In is marked (`getActiveInOutMaxFrame`). */
  recordAutoOut: number
  playhead: number
  timelineFps: number
  tracks: TimelineTrack[]
  items: TimelineItem[]
  activeTrackId: string | null
  patch: { video: boolean; audio: boolean; videoTrackId: string | null; audioTrackId: string | null }
  compositionId?: string
  newId: () => string
}

/** One session command with its undo label and the display metadata of the ids it creates. */
export interface SourceEditStep {
  command: EditorCommand
  meta: TimelineCommand
  seed: DisplayMetaSeed
}

export interface SourceEditPlan {
  /** Tracks the edit targets that do not exist yet; each is an undo step of its own. */
  addTracks: SourceEditStep[]
  edit: SourceEditStep
  /** Ids of the clips the edit creates. */
  newItemIds: string[]
}

export type SourceEditRefusal =
  | { reason: 'lottie' }
  | { reason: 'emptyRange' }
  | { reason: 'fitToFillNeedsRecordRange' }
  | { reason: 'patchDisabled' }
  | { reason: 'audioPatchDisabled' }
  | { reason: 'videoPatchDisabled' }
  | { reason: 'noTargets' }
  | { reason: 'lockedTarget'; trackName: string }

export type SourceEditResult =
  | { ok: true; plan: SourceEditPlan }
  | { ok: false; refusal: SourceEditRefusal }

/** Three or four of the edit points the session resolves into one clip placement. */
export interface EditPoints {
  sourceIn?: number
  sourceOut?: number
  recordIn?: number
  recordOut?: number
}

/**
 * The timeline marks the user set. `setInPoint` fills a missing Out with the end of the timeline,
 * so next to an In an Out on that frame is taken as unmarked, except for fit to fill, which needs
 * both.
 */
export function userRecordMarks(marks: EditMarks, autoOut: number, fit: SourceEditFit): EditMarks {
  if (fit === 'trim' && marks.in !== null && marks.out === autoOut) {
    return { in: marks.in, out: null }
  }
  return marks
}

/**
 * The points an edit sends: the marks the user set, the playhead as record In when no record mark
 * is set, then source In and source Out from the window while fewer than three points exist. Fit
 * to fill sends all four.
 */
export function resolveEditPoints(params: {
  source: EditMarks
  window: { start: number; end: number }
  record: EditMarks
  playhead: number
  fit: SourceEditFit
}): EditPoints {
  const { source, window, record, playhead, fit } = params
  const points: EditPoints = {}
  if (source.in !== null) points.sourceIn = source.in
  if (source.out !== null) points.sourceOut = source.out
  if (record.in !== null) points.recordIn = record.in
  if (record.out !== null) points.recordOut = record.out
  if (record.in === null && record.out === null) points.recordIn = playhead
  const needsMore = () => fit === 'fitToFill' || Object.keys(points).length < 3
  if (needsMore()) points.sourceIn ??= window.start
  if (needsMore()) points.sourceOut ??= window.end
  return points
}

/**
 * Timeline frames a range of source frames lasts at speed 1, rounded as the session rounds:
 * unchanged at equal rates and for stills, otherwise `max(1, round(n * timeline fps / source fps))`
 * with halves rounded up.
 */
export function timelineFramesForSourceRange(
  sourceFrames: number,
  media: Pick<SourceEditMedia, 'type' | 'fps'>,
  timelineFps: number,
): number {
  if (media.type === 'image') return sourceFrames
  const source = toRate(media.fps)
  const timeline = toRate(timelineFps)
  if (ratesEqual(source, timeline)) return sourceFrames
  const num = BigInt(sourceFrames) * BigInt(source.den) * BigInt(timeline.num)
  const den = BigInt(source.num) * BigInt(timeline.den)
  return Math.max(1, Number((2n * num + den) / (2n * den)))
}

/** The record range the session places the clip on, or null for points it rejects. */
export function resolveRecordRange(
  points: EditPoints,
  media: Pick<SourceEditMedia, 'type' | 'fps'>,
  timelineFps: number,
): { start: number; end: number } | null {
  const { sourceIn, sourceOut, recordIn, recordOut } = points
  if (recordIn !== undefined && recordOut !== undefined) {
    return recordOut > recordIn ? { start: recordIn, end: recordOut } : null
  }
  if (sourceIn === undefined || sourceOut === undefined || sourceOut <= sourceIn) return null
  const frames = timelineFramesForSourceRange(sourceOut - sourceIn, media, timelineFps)
  if (recordIn !== undefined) return { start: recordIn, end: recordIn + frames }
  if (recordOut !== undefined && recordOut - frames >= 0) {
    return { start: recordOut - frames, end: recordOut }
  }
  return null
}

/**
 * Items the session cuts in two, which get right halves: an insert cuts what spans the record In
 * on its targets and sync-locked tracks; an overwrite cuts what spans the whole record range on
 * its targets and only trims or removes the rest.
 */
export function predictCutItemIds(
  mode: SourceEditMode,
  items: readonly TimelineItem[],
  trackIds: ReadonlySet<string>,
  range: { start: number; end: number },
): string[] {
  return items
    .filter((item) => {
      if (!trackIds.has(item.trackId)) return false
      const end = item.from + item.durationInFrames
      return mode === 'insert'
        ? item.from < range.start && range.start < end
        : item.from < range.start && end > range.end
    })
    .map((item) => item.id)
}

function trackDisplayMeta(track: TimelineTrack): Partial<TimelineTrack> {
  return {
    name: track.name,
    kind: track.kind,
    height: track.height,
    locked: track.locked,
    syncLock: track.syncLock,
  }
}

function refuseUnresolvedTargets(request: SourceEditRequest): SourceEditRefusal {
  const { patch, media } = request
  if (!patch.video && !patch.audio) return { reason: 'patchDisabled' }
  if (media.type === 'audio' && !patch.audio) return { reason: 'audioPatchDisabled' }
  if (media.type !== 'audio' && !patch.video && !media.hasAudio) {
    return { reason: 'videoPatchDisabled' }
  }
  return { reason: 'noTargets' }
}

/**
 * Builds the session commands of an insert or overwrite edit from the source monitor, with the
 * display metadata of every id they create, or the reason the edit cannot run.
 */
export function buildSourceEdit(request: SourceEditRequest): SourceEditResult {
  const { media, mode, fit, tracks, items, newId } = request
  if (media.type === 'lottie') return { ok: false, refusal: { reason: 'lottie' } }

  const window = request.sourceWindow
  const markedRange = getMarkedRange(request.sourceMarks, window)
  if (!markedRange) return { ok: false, refusal: { reason: 'emptyRange' } }
  const record = userRecordMarks(request.recordMarks, request.recordAutoOut, fit)
  if (fit === 'fitToFill' && (record.in === null || record.out === null)) {
    return { ok: false, refusal: { reason: 'fitToFillNeedsRecordRange' } }
  }

  const findTrack = (id: string | null) =>
    id ? (tracks.find((track) => track.id === id) ?? null) : null
  const referenceTrack =
    findTrack(request.activeTrackId) ??
    findTrack(request.patch.videoTrackId) ??
    findTrack(request.patch.audioTrackId)
  const targets = resolveSourceEditTrackTargets({
    tracks,
    activeTrackId: request.activeTrackId,
    preferredVideoTrackId: request.patch.videoTrackId,
    preferredAudioTrackId: request.patch.audioTrackId,
    mediaType: media.type,
    hasAudio: media.hasAudio,
    patchVideo: request.patch.video,
    patchAudio: request.patch.audio,
    preferredTrackHeight: referenceTrack?.height ?? DEFAULT_TRACK_HEIGHT,
  })
  if (!targets || (!targets.videoTrackId && !targets.audioTrackId)) {
    return { ok: false, refusal: refuseUnresolvedTargets(request) }
  }

  const effectiveTracks = resolveEffectiveTrackStates(targets.tracks)
  const targetIds = new Set(
    [targets.videoTrackId, targets.audioTrackId].filter((id): id is string => !!id),
  )
  const lockedTarget = effectiveTracks.find((track) => targetIds.has(track.id) && track.locked)
  if (lockedTarget) {
    return { ok: false, refusal: { reason: 'lockedTarget', trackName: lockedTarget.name } }
  }
  const lockedTrackIds = effectiveTracks.filter((track) => track.locked).map((track) => track.id)
  const syncLockedTrackIds =
    mode === 'insert'
      ? effectiveTracks
          .filter((track) => !targetIds.has(track.id) && isTrackSyncLockEnabled(track))
          .map((track) => track.id)
      : []

  const compositionField = request.compositionId ? { composition_id: request.compositionId } : {}
  const existingById = new Map(tracks.map((track) => [track.id, track]))
  const addTracks: SourceEditStep[] = []
  const retaggedTracks: Record<string, Partial<TimelineTrack>> = {}
  for (const track of targets.tracks) {
    const existing = existingById.get(track.id)
    if (!existing) {
      addTracks.push({
        command: {
          op: 'addTrack',
          ...compositionField,
          id: track.id,
          order: track.order,
          visible: track.visible,
          solo: track.solo,
          muted: track.muted,
          volume: track.volume ?? 0,
        },
        meta: { type: 'ADD_TRACK', payload: { id: track.id } },
        seed: { tracksById: { [track.id]: trackDisplayMeta(track) } },
      })
    } else if (existing.name !== track.name || existing.kind !== track.kind) {
      retaggedTracks[track.id] = trackDisplayMeta(track)
    }
  }

  const sourceMarks: EditMarks = {
    in: request.sourceMarks.in === null ? null : clampInMark(request.sourceMarks.in, window),
    out: request.sourceMarks.out === null ? null : clampOutMark(request.sourceMarks.out, window),
  }
  const points = resolveEditPoints({
    source: sourceMarks,
    window,
    record,
    playhead: request.playhead,
    fit,
  })
  const range = resolveRecordRange(points, media, request.timelineFps)
  const cutTrackIds = new Set([...targetIds, ...syncLockedTrackIds])
  const cutIds = range ? predictCutItemIds(mode, items, cutTrackIds, range) : []
  const splitIds = Object.fromEntries(cutIds.map((id) => [id, newId()]))

  const timed = media.type !== 'image'
  const videoItemId = targets.videoTrackId && media.type !== 'audio' ? newId() : undefined
  const audioItemId = targets.audioTrackId ? newId() : undefined
  const originId = newId()
  const linkedGroupId = videoItemId && audioItemId ? newId() : undefined
  const label =
    request.subclipName && isWholeWindow(markedRange, window) ? request.subclipName : media.fileName
  const shared = { label, src: media.src, originId, ...(linkedGroupId ? { linkedGroupId } : {}) }
  const itemsById: Record<string, Partial<TimelineItem>> = {
    ...seedSplitRightHalves(items, splitIds, newId),
  }
  if (videoItemId) {
    itemsById[videoItemId] = {
      ...shared,
      ...(media.thumbnailUrl ? { thumbnailUrl: media.thumbnailUrl } : {}),
    } as Partial<TimelineItem>
  }
  if (audioItemId) {
    itemsById[audioItemId] = {
      ...shared,
      ...(timed ? { sourceDuration: media.durationFrames } : {}),
    } as Partial<TimelineItem>
  }

  const source: EditSource = {
    mediaId: media.id,
    kind: media.type,
    ...(points.sourceIn !== undefined ? { sourceIn: points.sourceIn } : {}),
    ...(points.sourceOut !== undefined ? { sourceOut: points.sourceOut } : {}),
    ...(timed ? { sourceFps: media.fps } : {}),
    ...(timed && media.durationFrames >= 1 ? { sourceDuration: media.durationFrames } : {}),
    ...(media.width && media.height && media.width > 0 && media.height > 0
      ? { sourceSize: [media.width, media.height] as const }
      : {}),
    ...(media.type === 'video' ? { hasAudio: media.hasAudio } : {}),
  }
  const fourPoints = Object.keys(points).length === 4
  const fields = {
    ...compositionField,
    source,
    ...(points.recordIn !== undefined ? { record_in: points.recordIn } : {}),
    ...(points.recordOut !== undefined ? { record_out: points.recordOut } : {}),
    ...(fourPoints ? { fit } : {}),
    ...(videoItemId ? { video_track_id: targets.videoTrackId, video_item_id: videoItemId } : {}),
    ...(audioItemId ? { audio_track_id: targets.audioTrackId, audio_item_id: audioItemId } : {}),
    ...(lockedTrackIds.length > 0 ? { locked_track_ids: lockedTrackIds } : {}),
    ...(cutIds.length > 0 ? { split_ids: splitIds } : {}),
  }
  const command: InsertEditCommand | OverwriteEditCommand =
    mode === 'insert'
      ? {
          op: 'insertEdit',
          ...fields,
          ...(syncLockedTrackIds.length > 0 ? { sync_locked_track_ids: syncLockedTrackIds } : {}),
        }
      : { op: 'overwriteEdit', ...fields }

  return {
    ok: true,
    plan: {
      addTracks,
      edit: {
        command,
        meta: { type: mode === 'insert' ? 'INSERT_EDIT' : 'OVERWRITE_EDIT' },
        seed: {
          itemsById,
          ...(Object.keys(retaggedTracks).length > 0 ? { tracksById: retaggedTracks } : {}),
        },
      },
      newItemIds: [videoItemId, audioItemId].filter((id): id is string => !!id),
    },
  }
}
