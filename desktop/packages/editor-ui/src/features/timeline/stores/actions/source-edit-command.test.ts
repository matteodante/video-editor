import { describe, expect, it } from 'vitest'
import type { EditorCommand } from '@editor/host-bridge'
import type { TextItem, TimelineItem, TimelineTrack } from '@/types/timeline'
import { makeTimelineAudioItem, makeTimelineTrack, makeTimelineVideoItem } from '../../test-helpers'
import {
  buildSourceEdit,
  timelineFramesForSourceRange,
  type SourceEditMedia,
  type SourceEditPlan,
  type SourceEditRequest,
} from './source-edit-command'

type EditCommand = Extract<EditorCommand, { op: 'insertEdit' | 'overwriteEdit' }>

const text: TextItem = {
  id: 't1',
  type: 'text',
  trackId: 'v2',
  from: 0,
  durationInFrames: 120,
  label: 'Title',
  text: 'hi',
  color: '#ffffff',
}

/** V2 over V1 over A1; a linked clip pair on V1/A1 over 0..90 and a title on V2 over 0..120. */
function timeline(): { tracks: TimelineTrack[]; items: TimelineItem[] } {
  return {
    tracks: [
      makeTimelineTrack({ id: 'v2', name: 'V2', kind: 'video', order: 0 }),
      makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 1 }),
      makeTimelineTrack({ id: 'a1', name: 'A1', kind: 'audio', order: 2 }),
    ],
    items: [
      makeTimelineVideoItem({ id: 'c1', trackId: 'v1', durationInFrames: 90, label: 'Clip one', src: 'blob:one', linkedGroupId: 'g1', originId: 'o1' }),
      makeTimelineAudioItem({ id: 'c1a', trackId: 'a1', durationInFrames: 90, label: 'Clip one', src: 'blob:one', linkedGroupId: 'g1', originId: 'o1', sourceDuration: 300 }),
      text,
    ],
  }
}

const video: SourceEditMedia = {
  id: 'm2',
  type: 'video',
  fileName: 'two.mp4',
  fps: 30,
  durationFrames: 300,
  width: 256,
  height: 144,
  hasAudio: true,
  src: 'blob:two',
  thumbnailUrl: 'blob:thumb-two',
}

function request(overrides: Partial<SourceEditRequest> = {}): SourceEditRequest {
  let next = 0
  return {
    mode: 'insert',
    fit: 'trim',
    media: video,
    subclipName: null,
    sourceMarks: { in: null, out: null },
    sourceWindow: { start: 0, end: 300 },
    recordMarks: { in: null, out: null },
    playhead: 0,
    timelineFps: 30,
    ...timeline(),
    activeTrackId: null,
    patch: { video: true, audio: true, videoTrackId: 'v1', audioTrackId: 'a1' },
    newId: () => `id-${++next}`,
    ...overrides,
  }
}

function plan(overrides: Partial<SourceEditRequest> = {}): SourceEditPlan {
  const result = buildSourceEdit(request(overrides))
  if (!result.ok) throw new Error(`refused: ${result.refusal.reason}`)
  return result.plan
}

function editOf(overrides: Partial<SourceEditRequest> = {}): EditCommand {
  return plan(overrides).edit.command as EditCommand
}

function refusalOf(overrides: Partial<SourceEditRequest>) {
  const result = buildSourceEdit(request(overrides))
  return result.ok ? null : result.refusal
}

describe('buildSourceEdit edit points', () => {
  it('sends the source range and the playhead for a three-point edit', () => {
    const command = editOf({ sourceMarks: { in: 10, out: 40 }, playhead: 30 })

    expect(command).toMatchObject({
      op: 'insertEdit',
      source: { mediaId: 'm2', kind: 'video', sourceIn: 10, sourceOut: 40, sourceFps: 30, sourceDuration: 300, sourceSize: [256, 144], hasAudio: true },
      record_in: 30,
      video_track_id: 'v1',
      audio_track_id: 'a1',
    })
    expect(command).not.toHaveProperty('record_out')
    expect(command).not.toHaveProperty('fit')
    expect(command).not.toHaveProperty('composition_id')
  })

  it('fills the whole window at the playhead when nothing is marked', () => {
    const command = editOf({ playhead: 45 })

    expect(command.source).toMatchObject({ sourceIn: 0, sourceOut: 300 })
    expect(command.record_in).toBe(45)
  })

  it('clamps marks to the subclip window, fills the missing one, and names a whole-window edit after the subclip', () => {
    const whole = plan({ sourceWindow: { start: 100, end: 200 }, sourceMarks: { in: 50, out: null }, subclipName: 'Hero shot' })
    const command = whole.edit.command as EditCommand

    expect(command.source).toMatchObject({ sourceIn: 100, sourceOut: 200 })
    expect(whole.edit.seed.itemsById?.[command.video_item_id!]).toMatchObject({ label: 'Hero shot' })

    const part = plan({ sourceWindow: { start: 100, end: 200 }, sourceMarks: { in: 120, out: null }, subclipName: 'Hero shot' })
    const partCommand = part.edit.command as EditCommand
    expect(partCommand.source).toMatchObject({ sourceIn: 120, sourceOut: 200 })
    expect(part.edit.seed.itemsById?.[partCommand.video_item_id!]).toMatchObject({ label: 'two.mp4' })
  })

  it('takes a lone timeline In as a three-point edit at In', () => {
    const command = editOf({ sourceMarks: { in: 10, out: 40 }, recordMarks: { in: 20, out: null } })

    expect(command.record_in).toBe(20)
    expect(command).not.toHaveProperty('record_out')
    expect(command).not.toHaveProperty('fit')
  })

  it('keeps a timeline Out the user marked on the last frame of the timeline', () => {
    const command = editOf({ mode: 'overwrite', sourceMarks: { in: 10, out: 40 }, recordMarks: { in: 20, out: 300 } })

    expect(command).toMatchObject({ record_in: 20, record_out: 300, fit: 'trim' })
  })

  it('backtimes source In and Out against a timeline Out', () => {
    const command = editOf({ sourceMarks: { in: 10, out: 40 }, recordMarks: { in: null, out: 60 } })

    expect(command.source).toMatchObject({ sourceIn: 10, sourceOut: 40 })
    expect(command.record_out).toBe(60)
    expect(command).not.toHaveProperty('record_in')
    expect(Object.keys(command.split_ids ?? {}).sort()).toEqual(['c1', 'c1a', 't1'])
  })

  it('backtimes a source Out against a timeline range without inventing a source In', () => {
    const command = editOf({ mode: 'overwrite', sourceMarks: { in: null, out: 100 }, recordMarks: { in: 20, out: 50 } })

    expect(command.source.sourceIn).toBeUndefined()
    expect(command.source.sourceOut).toBe(100)
    expect(command).toMatchObject({ record_in: 20, record_out: 50 })
    expect(Object.keys(command.split_ids ?? {}).sort()).toEqual(['c1', 'c1a'])
  })

  it('sends a four-point edit with fit trim, and fills from a timeline range alone', () => {
    const fourPoint = editOf({ mode: 'overwrite', sourceMarks: { in: 10, out: 40 }, recordMarks: { in: 20, out: 80 } })
    expect(fourPoint).toMatchObject({ source: { sourceIn: 10, sourceOut: 40 }, record_in: 20, record_out: 80, fit: 'trim' })

    const rangeOnly = editOf({ recordMarks: { in: 20, out: 80 } })
    expect(rangeOnly.source).toMatchObject({ sourceIn: 0 })
    expect(rangeOnly.source.sourceOut).toBeUndefined()
    expect(rangeOnly).not.toHaveProperty('fit')
  })

  it('sends all four points with fit to fill, keeping an Out at the timeline end', () => {
    const command = editOf({ fit: 'fitToFill', recordMarks: { in: 20, out: 300 } })

    expect(command).toMatchObject({ source: { sourceIn: 0, sourceOut: 300 }, record_in: 20, record_out: 300, fit: 'fitToFill' })
  })

  it('refuses fit to fill without a timeline In and Out', () => {
    expect(refusalOf({ fit: 'fitToFill' })).toEqual({ reason: 'fitToFillNeedsRecordRange' })
    expect(refusalOf({ fit: 'fitToFill', recordMarks: { in: 20, out: null } })).toEqual({ reason: 'fitToFillNeedsRecordRange' })
  })

  it('refuses an empty marked range', () => {
    expect(refusalOf({ sourceMarks: { in: 150, out: 120 } })).toEqual({ reason: 'emptyRange' })
  })
})

describe('timelineFramesForSourceRange', () => {
  it('rounds as the session does', () => {
    expect(timelineFramesForSourceRange(30, video, 30)).toBe(30)
    expect(timelineFramesForSourceRange(25, { type: 'video', fps: 25 }, 30)).toBe(30)
    expect(timelineFramesForSourceRange(31, { type: 'video', fps: 29.97 }, 30)).toBe(31)
    expect(timelineFramesForSourceRange(2, { type: 'video', fps: 24 }, 30)).toBe(3)
    expect(timelineFramesForSourceRange(1, { type: 'video', fps: 60 }, 24)).toBe(1)
    expect(timelineFramesForSourceRange(90, { type: 'image', fps: 30 }, 25)).toBe(90)
  })
})

describe('buildSourceEdit cuts and targets', () => {
  it('cuts what spans the record In on the targets and the sync-locked tracks of an insert', () => {
    const command = editOf({ sourceMarks: { in: 10, out: 40 }, playhead: 30 })

    expect(command.op).toBe('insertEdit')
    expect((command as Extract<EditorCommand, { op: 'insertEdit' }>).sync_locked_track_ids).toEqual(['v2'])
    expect(Object.keys(command.split_ids ?? {}).sort()).toEqual(['c1', 'c1a', 't1'])
  })

  it('does not cut at a clip boundary', () => {
    const command = editOf({ sourceMarks: { in: 10, out: 40 }, playhead: 90 })

    // The clip pair ends at 90; only the title on the sync-locked track spans it.
    expect(Object.keys(command.split_ids ?? {})).toEqual(['t1'])
  })

  it('places a backtimed edit across a rate change before predicting the cut', () => {
    // 25 source frames at 25 fps last 30 timeline frames at 30 fps, so the clip starts at 60.
    const items = [
      makeTimelineVideoItem({ id: 'before', trackId: 'v1', from: 0, durationInFrames: 62 }),
      makeTimelineVideoItem({ id: 'after', trackId: 'v1', from: 62, durationInFrames: 88 }),
    ]
    const command = editOf({ media: { ...video, fps: 25 }, sourceMarks: { in: 0, out: 25 }, recordMarks: { in: null, out: 90 }, items })

    expect(command.record_out).toBe(90)
    expect(Object.keys(command.split_ids ?? {})).toEqual(['before'])
  })

  it('cuts only what spans the whole range of an overwrite and leaves other tracks alone', () => {
    const inside = editOf({ mode: 'overwrite', sourceMarks: { in: 10, out: 40 }, playhead: 30 })
    expect(Object.keys(inside.split_ids ?? {}).sort()).toEqual(['c1', 'c1a'])
    expect(inside).not.toHaveProperty('sync_locked_track_ids')

    const tail = editOf({ mode: 'overwrite', sourceMarks: { in: 10, out: 40 }, playhead: 60 })
    expect(tail).not.toHaveProperty('split_ids')
  })

  it('leaves out tracks with sync lock off and passes locked tracks', () => {
    const { tracks } = timeline()
    const noSync = editOf({
      sourceMarks: { in: 10, out: 40 },
      playhead: 30,
      tracks: tracks.map((track) => (track.id === 'v2' ? { ...track, syncLock: false } : track)),
    })
    expect(noSync).not.toHaveProperty('sync_locked_track_ids')
    expect(Object.keys(noSync.split_ids ?? {}).sort()).toEqual(['c1', 'c1a'])

    const locked = editOf({
      sourceMarks: { in: 10, out: 40 },
      playhead: 30,
      tracks: tracks.map((track) => (track.id === 'v2' ? { ...track, locked: true } : track)),
    })
    expect(locked.locked_track_ids).toEqual(['v2'])
    expect(locked).not.toHaveProperty('sync_locked_track_ids')
    expect(Object.keys(locked.split_ids ?? {}).sort()).toEqual(['c1', 'c1a'])
  })

  it('refuses a target whose group is locked', () => {
    const { tracks } = timeline()
    const grouped = [
      makeTimelineTrack({ id: 'grp', name: 'Group', order: -1, isGroup: true, locked: true }),
      ...tracks.map((track) => (track.id === 'v1' ? { ...track, parentTrackId: 'grp' } : track)),
    ]

    expect(refusalOf({ tracks: grouped })).toEqual({ reason: 'lockedTarget', trackName: 'V1' })
  })

  it('embeds a missing audio track inside the edit command with its kind and name seeded for single undo', () => {
    const tracks = timeline().tracks.filter((track) => track.id !== 'a1')
    const result = plan({ tracks, items: [], patch: { video: true, audio: true, videoTrackId: 'v1', audioTrackId: null } })

    expect(result.addTracks).toHaveLength(0)
    const command = result.edit.command as EditCommand
    expect(command.new_tracks).toHaveLength(1)
    const added = command.new_tracks![0]!
    expect(added).toMatchObject({ visible: true, solo: false, muted: false, volume: 0 })
    expect(added.order).toBeGreaterThan(1)
    expect(result.edit.seed.tracksById?.[added.id]).toMatchObject({ kind: 'audio', name: 'A1' })
    expect(command.audio_track_id).toBe(added.id)
  })

  it('carries the composition id on the edit command', () => {
    const tracks = timeline().tracks.filter((track) => track.id !== 'a1')
    const result = plan({ tracks, compositionId: 'comp-1', patch: { video: true, audio: true, videoTrackId: 'v1', audioTrackId: null } })

    expect(result.addTracks).toHaveLength(0)
    expect(result.edit.command).toMatchObject({ composition_id: 'comp-1' })
    expect((result.edit.command as EditCommand).new_tracks).toHaveLength(1)
  })

  it('refuses when the patch targets cannot take the source', () => {
    const patchOff = { video: false, audio: false, videoTrackId: 'v1', audioTrackId: 'a1' }
    expect(refusalOf({ patch: patchOff })).toEqual({ reason: 'patchDisabled' })
    expect(refusalOf({ media: { ...video, type: 'audio', hasAudio: false }, patch: { ...patchOff, video: true } })).toEqual({ reason: 'audioPatchDisabled' })
    expect(refusalOf({ media: { ...video, type: 'image', hasAudio: false }, patch: { ...patchOff, audio: true } })).toEqual({ reason: 'videoPatchDisabled' })
  })

  it('sends a Lottie source with its frame rate and length to the video target alone', () => {
    const lottie: SourceEditMedia = { ...video, type: 'lottie', fps: 24, durationFrames: 96, hasAudio: false }
    const command = editOf({ media: lottie, sourceMarks: { in: 0, out: 48 }, sourceWindow: { start: 0, end: 96 } })

    expect(command.source).toEqual({ mediaId: 'm2', kind: 'lottie', sourceIn: 0, sourceOut: 48, sourceFps: 24, sourceDuration: 96, sourceSize: [256, 144] })
    expect(command).toMatchObject({ video_track_id: 'v1' })
    expect(command).not.toHaveProperty('audio_track_id')
  })
})

describe('buildSourceEdit display metadata', () => {
  it('seeds the new linked pair and the right halves it cuts', () => {
    const result = plan({ sourceMarks: { in: 10, out: 40 }, playhead: 30 })
    const command = result.edit.command as EditCommand
    const seed = result.edit.seed.itemsById!
    const videoId = command.video_item_id!
    const audioId = command.audio_item_id!

    expect(result.newItemIds).toEqual([videoId, audioId])
    expect(videoId).not.toBe(audioId)
    expect(seed[videoId]).toMatchObject({ label: 'two.mp4', src: 'blob:two', thumbnailUrl: 'blob:thumb-two' })
    expect(seed[audioId]).toMatchObject({ label: 'two.mp4', src: 'blob:two', sourceDuration: 300 })
    expect(seed[audioId]).not.toHaveProperty('thumbnailUrl')
    expect(seed[videoId]!.linkedGroupId).toBeTruthy()
    expect(seed[videoId]!.linkedGroupId).toBe(seed[audioId]!.linkedGroupId)
    expect(seed[videoId]!.originId).toBeTruthy()
    expect(seed[videoId]!.originId).toBe(seed[audioId]!.originId)

    const split = command.split_ids!
    expect(seed[split.c1!]).toMatchObject({ label: 'Clip one', src: 'blob:one' })
    expect(seed[split.c1!]).not.toHaveProperty('originId')
    expect(seed[split.c1a!]).toMatchObject({ label: 'Clip one', sourceDuration: 300 })
    expect(seed[split.c1!]!.linkedGroupId).toBeTruthy()
    expect(seed[split.c1!]!.linkedGroupId).not.toBe('g1')
    expect(seed[split.c1!]!.linkedGroupId).toBe(seed[split.c1a!]!.linkedGroupId)
    expect(seed[split.t1!]).toMatchObject({ label: 'Title' })
    expect(new Set([videoId, audioId, ...Object.values(split)]).size).toBe(5)

    // The session sets the same links on the audio items it keeps them for.
    expect(command.linked_group_id).toBe(seed[audioId]!.linkedGroupId)
    expect(command.split_group_ids).toEqual({ g1: seed[split.c1a!]!.linkedGroupId })
  })

  it('creates one unlinked clip for a source without audio', () => {
    const result = plan({ media: { ...video, hasAudio: false }, sourceMarks: { in: 10, out: 40 }, playhead: 120 })
    const command = result.edit.command as EditCommand

    expect(command).not.toHaveProperty('audio_track_id')
    expect(command.source.hasAudio).toBe(false)
    expect(result.newItemIds).toEqual([command.video_item_id])
    expect(result.edit.seed.itemsById?.[command.video_item_id!]).not.toHaveProperty('linkedGroupId')
    expect(command).not.toHaveProperty('linked_group_id')
  })

  it('sends a still as timeline frames of its window and an audio file as an audio clip', () => {
    const still = plan({ media: { ...video, type: 'image', hasAudio: false, durationFrames: 90 }, sourceWindow: { start: 0, end: 90 }, playhead: 120 })
    const stillCommand = still.edit.command as EditCommand
    expect(stillCommand.source).toEqual({ mediaId: 'm2', kind: 'image', sourceIn: 0, sourceOut: 90, sourceSize: [256, 144] })
    expect(stillCommand).not.toHaveProperty('audio_track_id')

    const audio = plan({ media: { ...video, type: 'audio', hasAudio: false, width: 0, height: 0, thumbnailUrl: undefined }, playhead: 120 })
    const audioCommand = audio.edit.command as EditCommand
    expect(audioCommand.source).toEqual({ mediaId: 'm2', kind: 'audio', sourceIn: 0, sourceOut: 300, sourceFps: 30, sourceDuration: 300 })
    expect(audioCommand).not.toHaveProperty('video_track_id')
    expect(audio.edit.seed.itemsById?.[audioCommand.audio_item_id!]).toMatchObject({ label: 'two.mp4', sourceDuration: 300 })
  })

  it('seeds the full display entry of a track the targeting retags', () => {
    const tracks = timeline().tracks.map((track) =>
      track.id === 'v1' ? { ...track, name: 'Track 4', kind: undefined, height: 64, syncLock: false } : track,
    )
    const result = plan({ tracks, sourceMarks: { in: 10, out: 40 }, playhead: 120 })

    expect(result.edit.seed.tracksById?.v1).toEqual({ name: 'V1', kind: 'video', height: 64 })
  })
})
