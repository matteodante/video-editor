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

// A: 30 timeline frames at speed 2 of a 60 fps file -> 120 source frames [100, 220). The program shows
// source frame 100 + 4k at clip frame k, so its last frame is 216, not 219.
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
    // 20 frames at speed 2, 60/30: the last clip frame 19 shows 100 + 4 * 19 = 176.
    expect(frames({ kind: 'ripple', itemId: 'a', handle: 'end', trimDelta: -10 })).toEqual({
      kind: 'ripple',
      outgoing: shown('a', 176, 60),
      incoming: shown('b', 50, 25),
    })
  })

  it('ripple at the start of B shows the previous clip’s last frame and B’s new first frame', () => {
    // 7 timeline frames of a 25 fps clip -> floor(5.83) = 5 source frames; A ends on 100 + 4 * 29 = 216.
    expect(frames({ kind: 'ripple', itemId: 'b', handle: 'start', trimDelta: 7 })).toEqual({
      kind: 'ripple',
      outgoing: shown('a', 216, 60),
      incoming: shown('b', 55, 25),
    })
  })

  it('a roll shows both sides of the moved cut, whichever handle was dragged', () => {
    // A grows to 36 frames, last clip frame 35 -> 100 + 4 * 35 = 240; B starts floor(6 * 25 / 30) = 5 later.
    const expected = { kind: 'roll', outgoing: shown('a', 240, 60), incoming: shown('b', 55, 25) }
    expect(frames({ kind: 'roll', itemId: 'a', neighborId: 'b', handle: 'end', delta: 6 })).toEqual(expected)
    expect(frames({ kind: 'roll', itemId: 'b', neighborId: 'a', handle: 'start', delta: 6 })).toEqual(expected)
  })

  it('a roll to the left shows frames from before the right clip’s old start', () => {
    // A ends on clip frame 23 -> 100 + 4 * 23 = 192; B starts 6 timeline frames earlier, floor(50 - 5) = 45.
    expect(frames({ kind: 'roll', itemId: 'a', neighborId: 'b', handle: 'end', delta: -6 })).toEqual({
      kind: 'roll',
      outgoing: shown('a', 192, 60),
      incoming: shown('b', 45, 25),
    })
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
    ).toEqual({ kind: 'slide', outgoing: shown('a', 240, 60), incoming: shown('c', 16, 30) })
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

  it('a reversed clip plays its window back to front, stepping as the program does', () => {
    const reversed = { ...A, isReversed: true }
    // Rust's reversed branch: end - 1 - floor(k * 2 * 60 / 30) with end 220. Untrimmed, clip frame 29 shows
    // 219 - 116 = 103; after a ripple of -10, clip frame 19 shows 219 - 76 = 143.
    expect(frames({ kind: 'roll', itemId: 'a', neighborId: 'b', handle: 'end', delta: 0 }, [reversed, B])).toMatchObject({
      outgoing: { itemId: 'a', sourceFrame: 103 },
    })
    expect(frames({ kind: 'ripple', itemId: 'a', handle: 'end', trimDelta: -10 }, [reversed, B])).toMatchObject({
      outgoing: { itemId: 'a', sourceFrame: 143 },
    })
    expect(frames({ kind: 'slip', itemId: 'a', slipDelta: -20 }, [reversed])).toMatchObject({
      outgoing: { sourceFrame: 199 },
      incoming: { sourceFrame: 83 },
    })
  })

  it('maps an untrimmed neighbour with a speed curve through the curve', () => {
    // A runs at 2x by its curve while its own speed says 1x: clip frame 29 shows 100 + 2 * 29 * 60 / 30 = 216.
    const curved = { ...A, speed: 1, speedCurve: { keys: [{ frame: 0, speed: 2 }, { frame: 30, speed: 2 }] } }
    expect(frames({ kind: 'ripple', itemId: 'b', handle: 'start', trimDelta: 7 }, [curved, B])).toMatchObject({
      outgoing: { itemId: 'a', sourceFrame: 216 },
      incoming: { itemId: 'b', sourceFrame: 55 },
    })
  })

  it('maps a clip that starts between source frames as the program does', () => {
    // Speed 1.5 at 30/30 with half a frame carried over: clip frame k shows floor(10.5 + 1.5k).
    const offset = video({ id: 'c', from: 90, durationInFrames: 30, sourceStart: 10, sourceFps: 30, speed: 1.5, sourceFrameOffset: { num: 1, den: 2 }, sourceDuration: 1000 })
    expect(frames({ kind: 'ripple', itemId: 'c', handle: 'start', trimDelta: 3 }, [B, offset])).toMatchObject({
      incoming: { sourceFrame: 15 },
    })
    expect(frames({ kind: 'ripple', itemId: 'c', handle: 'end', trimDelta: 0 }, [offset])).toMatchObject({
      outgoing: { sourceFrame: 54 },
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
