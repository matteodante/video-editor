import { describe, expect, it } from 'vitest'
import type { AudioItem, ImageItem, TimelineItem, VideoItem } from '@/types/timeline'
import {
  hasTrimPreviewVideo,
  readTrimEdit,
  resolveTrimPreviewFrames,
  type TrimEdit,
  type TrimEditStores,
} from './trim-preview-frames'

const FPS = 30

function video(fields: Partial<VideoItem> & Pick<VideoItem, 'id' | 'from' | 'durationInFrames'>): VideoItem {
  return { type: 'video', trackId: 't1', label: `${fields.id}.mp4`, mediaId: `m-${fields.id}`, src: '', ...fields }
}

// A: 30 timeline frames at speed 2 of a 60 fps file -> 120 source frames [100, 220).
const A = video({ id: 'a', from: 0, durationInFrames: 30, sourceStart: 100, sourceEnd: 220, speed: 2, sourceFps: 60, sourceDuration: 1000 })
// B: 60 timeline frames of a 25 fps file -> 50 source frames [50, 100).
const B = video({ id: 'b', from: 30, durationInFrames: 60, sourceStart: 50, sourceEnd: 100, sourceFps: 25, sourceDuration: 500 })
// C: 30 frames of a 30 fps file [10, 40) out of 45.
const C = video({ id: 'c', from: 90, durationInFrames: 30, sourceStart: 10, sourceEnd: 40, sourceFps: 30, sourceDuration: 45 })
// A clip on another track that touches A's end must never count as A's neighbour.
const OTHER_TRACK = video({ id: 'o', trackId: 't2', from: 30, durationInFrames: 30, sourceStart: 0, sourceEnd: 30 })

const ITEMS: TimelineItem[] = [A, B, C, OTHER_TRACK]

function frames(edit: TrimEdit, items: TimelineItem[] = ITEMS) {
  return resolveTrimPreviewFrames(edit, items, [], FPS)
}

function shown(id: 'a' | 'b' | 'c', sourceFrame: number, sourceFps: number) {
  return { kind: 'frame', itemId: id, mediaId: `m-${id}`, label: `${id}.mp4`, sourceFrame, sourceFps }
}

describe('resolveTrimPreviewFrames', () => {
  it('ripple at the end of A shows A’s new last frame and the next clip’s first frame', () => {
    // 20 frames at speed 2, 60/30 -> 80 source frames: [100, 180), last 179.
    expect(frames({ kind: 'ripple', itemId: 'a', handle: 'end', trimDelta: -10 })).toEqual({
      kind: 'ripple',
      outgoing: shown('a', 179, 60),
      incoming: shown('b', 50, 25),
    })
  })

  it('ripple at the start of B shows the previous clip’s last frame and B’s new first frame', () => {
    // 7 timeline frames of a 25 fps clip -> floor(5.83) = 5 source frames.
    expect(frames({ kind: 'ripple', itemId: 'b', handle: 'start', trimDelta: 7 })).toEqual({
      kind: 'ripple',
      outgoing: shown('a', 219, 60),
      incoming: shown('b', 55, 25),
    })
  })

  it('a roll shows both sides of the moved cut, whichever handle was dragged', () => {
    // A grows to 36 frames -> 144 source frames, last 243; B starts floor(6 * 25 / 30) = 5 later.
    const expected = { kind: 'roll', outgoing: shown('a', 243, 60), incoming: shown('b', 55, 25) }
    expect(frames({ kind: 'roll', itemId: 'a', neighborId: 'b', handle: 'end', delta: 6 })).toEqual(expected)
    expect(frames({ kind: 'roll', itemId: 'b', neighborId: 'a', handle: 'start', delta: 6 })).toEqual(expected)
  })

  it('a slip shows the clip’s first and last frames after the slip, in source frames', () => {
    expect(frames({ kind: 'slip', itemId: 'c', slipDelta: -4 })).toEqual({
      kind: 'slip',
      outgoing: shown('c', 6, 30),
      incoming: shown('c', 35, 30),
    })
  })

  it('a slide shows the left neighbour’s new last frame and the right neighbour’s new first frame', () => {
    expect(
      frames({ kind: 'slide', itemId: 'b', leftNeighborId: 'a', rightNeighborId: 'c', slideDelta: 6 }),
    ).toEqual({ kind: 'slide', outgoing: shown('a', 243, 60), incoming: shown('c', 16, 30) })
  })

  it('clamps frames to the media file', () => {
    expect(frames({ kind: 'slip', itemId: 'c', slipDelta: 8 })).toMatchObject({
      outgoing: { sourceFrame: 18 },
      incoming: { sourceFrame: 44 },
    })
    expect(frames({ kind: 'slip', itemId: 'c', slipDelta: -15 })).toMatchObject({
      outgoing: { sourceFrame: 0 },
      incoming: { sourceFrame: 24 },
    })
  })

  it('a reversed clip ends on the start of its source window', () => {
    const reversed = { ...A, isReversed: true }
    expect(frames({ kind: 'ripple', itemId: 'a', handle: 'end', trimDelta: -10 }, [reversed, B])).toMatchObject({
      outgoing: { itemId: 'a', sourceFrame: 100 },
    })
  })

  it('names the missing neighbour when the edit has no clip on one side', () => {
    expect(frames({ kind: 'ripple', itemId: 'c', handle: 'end', trimDelta: 2 })?.incoming).toEqual({
      kind: 'empty',
      reason: 'no-clip-after',
    })
    expect(frames({ kind: 'ripple', itemId: 'a', handle: 'start', trimDelta: 2 })?.outgoing).toEqual({
      kind: 'empty',
      reason: 'no-clip-before',
    })
    expect(
      frames({ kind: 'slide', itemId: 'b', leftNeighborId: null, rightNeighborId: 'c', slideDelta: 0 })?.outgoing,
    ).toEqual({ kind: 'empty', reason: 'no-clip-before' })
  })

  it('shows no video for a neighbour that is not a video clip', () => {
    const image: ImageItem = { id: 'i', type: 'image', trackId: 't1', from: 120, durationInFrames: 30, label: 'still.png', mediaId: 'm-i', src: '' }
    const audio: AudioItem = { id: 's', type: 'audio', trackId: 't3', from: 0, durationInFrames: 30, label: 'voice.wav', mediaId: 'm-s', src: '' }
    const items = [...ITEMS, image, audio]
    expect(frames({ kind: 'roll', itemId: 'c', neighborId: 'i', handle: 'end', delta: 0 }, items)).toEqual({
      kind: 'roll',
      outgoing: shown('c', 39, 30),
      incoming: { kind: 'empty', reason: 'no-video' },
    })
    expect(frames({ kind: 'ripple', itemId: 's', handle: 'end', trimDelta: -3 }, items)?.outgoing).toEqual({
      kind: 'empty',
      reason: 'no-video',
    })
  })

  it('is null when the edited clip is gone', () => {
    expect(frames({ kind: 'slip', itemId: 'gone', slipDelta: 0 })).toBeNull()
  })
})

describe('hasTrimPreviewVideo', () => {
  it('is false when neither side has a video frame', () => {
    const audio: AudioItem = { id: 's', type: 'audio', trackId: 't3', from: 0, durationInFrames: 30, label: 'voice.wav', mediaId: 'm-s', src: '' }
    expect(hasTrimPreviewVideo(frames({ kind: 'ripple', itemId: 's', handle: 'end', trimDelta: 0 }, [audio]))).toBe(false)
    expect(hasTrimPreviewVideo(frames({ kind: 'ripple', itemId: 'c', handle: 'end', trimDelta: 0 }))).toBe(true)
    expect(hasTrimPreviewVideo(null)).toBe(false)
  })
})

describe('readTrimEdit', () => {
  const idle: TrimEditStores = {
    ripple: { trimmedItemId: null, handle: null, trimDelta: 0 },
    rolling: { trimmedItemId: null, neighborItemId: null, handle: null, neighborDelta: 0 },
    slip: { itemId: null, slipDelta: 0 },
    slide: { itemId: null, leftNeighborId: null, rightNeighborId: null, slideDelta: 0 },
  }

  it('is null with no drag in progress', () => {
    expect(readTrimEdit(idle)).toBeNull()
  })

  it('reads each store’s gesture with its own delta', () => {
    expect(readTrimEdit({ ...idle, ripple: { trimmedItemId: 'a', handle: 'end', trimDelta: -3 } })).toEqual({
      kind: 'ripple',
      itemId: 'a',
      handle: 'end',
      trimDelta: -3,
    })
    expect(
      readTrimEdit({ ...idle, rolling: { trimmedItemId: 'b', neighborItemId: 'a', handle: 'start', neighborDelta: 4 } }),
    ).toEqual({ kind: 'roll', itemId: 'b', neighborId: 'a', handle: 'start', delta: 4 })
    expect(readTrimEdit({ ...idle, slip: { itemId: 'c', slipDelta: 9 } })).toEqual({ kind: 'slip', itemId: 'c', slipDelta: 9 })
    expect(
      readTrimEdit({ ...idle, slide: { itemId: 'b', leftNeighborId: 'a', rightNeighborId: null, slideDelta: -2 } }),
    ).toEqual({ kind: 'slide', itemId: 'b', leftNeighborId: 'a', rightNeighborId: null, slideDelta: -2 })
  })
})
