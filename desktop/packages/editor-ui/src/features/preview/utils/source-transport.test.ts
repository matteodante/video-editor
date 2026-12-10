import { describe, expect, it } from 'vitest'
import {
  SOURCE_TRANSPORT_PAUSED,
  boundSourceTransport,
  lastSpanFrame,
  stepSourceTransport,
  type SourceTransportAction,
  type SourceTransportBounds,
  type SourceTransportState,
  type SourceViewerCall,
} from './source-transport'

const WHOLE: SourceTransportBounds = { window: { start: 0, end: 100 }, inPoint: null, outPoint: null }
const SUBCLIP: SourceTransportBounds = { window: { start: 20, end: 60 }, inPoint: null, outPoint: null }

const paused = (frame: number): SourceTransportState => ({ mode: SOURCE_TRANSPORT_PAUSED, frame })

/** Runs `actions` in order from `state`, collecting every viewer call. */
function run(
  state: SourceTransportState,
  actions: SourceTransportAction[],
  bounds: SourceTransportBounds = WHOLE,
): { state: SourceTransportState; calls: SourceViewerCall[] } {
  const calls: SourceViewerCall[] = []
  let current = state
  for (const action of actions) {
    const step = stepSourceTransport(current, action, bounds)
    current = step.state
    calls.push(...step.calls)
  }
  return { state: current, calls }
}

describe('J/K/L shuttle', () => {
  it('climbs the forward ladder 1x, 2x, 4x and re-plays from the last presented frame at each step', () => {
    const { state, calls } = run(paused(10), [
      { type: 'shuttleForward' },
      { type: 'presented', frame: 14 },
      { type: 'shuttleForward' },
      { type: 'presented', frame: 30 },
      { type: 'shuttleForward' },
      { type: 'shuttleForward' },
    ])
    expect(calls).toEqual([
      { type: 'play', from: 10, end: 100, rate: 1 },
      { type: 'play', from: 14, end: 100, rate: 2 },
      { type: 'play', from: 30, end: 100, rate: 4 },
    ])
    expect(state.mode).toEqual({ kind: 'forward', rate: 4, from: 30, end: 100, shuttle: true })
  })

  it('climbs the reverse ladder 1x, 2x, 4x from the last presented frame', () => {
    const { state, calls } = run(paused(80), [
      { type: 'shuttleReverse' },
      { type: 'presented', frame: 75 },
      { type: 'shuttleReverse' },
      { type: 'presented', frame: 60 },
      { type: 'shuttleReverse' },
      { type: 'shuttleReverse' },
    ])
    expect(calls).toEqual([
      { type: 'playReverse', from: 80, speed: 1 },
      { type: 'playReverse', from: 75, speed: 2 },
      { type: 'playReverse', from: 60, speed: 4 },
    ])
    expect(state.mode).toEqual({ kind: 'reverse', speed: 4 })
  })

  it('K stops forward or reverse play on the frame on screen and keeps the picture there', () => {
    const forward = run(paused(10), [
      { type: 'shuttleForward' },
      { type: 'presented', frame: 22 },
      { type: 'stop' },
    ])
    expect(forward.state).toEqual(paused(22))
    expect(forward.calls.slice(1)).toEqual([{ type: 'stop' }, { type: 'seek', frame: 22 }])

    const reverse = run(paused(50), [
      { type: 'shuttleReverse' },
      { type: 'presented', frame: 41 },
      { type: 'stop' },
    ])
    expect(reverse.state).toEqual(paused(41))
    expect(reverse.calls.slice(1)).toEqual([{ type: 'stop' }, { type: 'seek', frame: 41 }])
  })

  it('K while paused does nothing', () => {
    expect(stepSourceTransport(paused(5), { type: 'stop' }, WHOLE)).toEqual({ state: paused(5), calls: [] })
  })

  it('switches direction at 1x from the last presented frame', () => {
    const toReverse = run(paused(10), [
      { type: 'shuttleForward' },
      { type: 'shuttleForward' },
      { type: 'presented', frame: 40 },
      { type: 'shuttleReverse' },
    ])
    expect(toReverse.calls.at(-1)).toEqual({ type: 'playReverse', from: 40, speed: 1 })
    expect(toReverse.state.mode).toEqual({ kind: 'reverse', speed: 1 })

    const toForward = run(paused(60), [
      { type: 'shuttleReverse' },
      { type: 'shuttleReverse' },
      { type: 'presented', frame: 52 },
      { type: 'shuttleForward' },
    ])
    expect(toForward.calls.at(-1)).toEqual({ type: 'play', from: 52, end: 100, rate: 1 })
    expect(toForward.state.mode).toEqual({ kind: 'forward', rate: 1, from: 52, end: 100, shuttle: true })
  })

  it('L after normal play keeps climbing from 1x', () => {
    const { calls, state } = run(paused(0), [
      { type: 'toggle' },
      { type: 'presented', frame: 8 },
      { type: 'shuttleForward' },
    ])
    expect(calls).toEqual([
      { type: 'play', from: 0, end: 100, rate: 1 },
      { type: 'play', from: 8, end: 100, rate: 2 },
    ])
    expect(state.mode).toEqual({ kind: 'forward', rate: 2, from: 8, end: 100, shuttle: true })
  })

  it('J on the window start has nowhere to go', () => {
    expect(stepSourceTransport(paused(20), { type: 'shuttleReverse' }, SUBCLIP)).toEqual({
      state: paused(20),
      calls: [],
    })
  })
})

describe('reaching the ends', () => {
  it('reverse stops at the window start even when the reverse clock jumps past it', () => {
    const { state, calls } = run(
      paused(30),
      [{ type: 'shuttleReverse' }, { type: 'presented', frame: 24 }, { type: 'presented', frame: 17 }],
      SUBCLIP,
    )
    expect(state).toEqual(paused(20))
    expect(calls).toEqual([
      { type: 'playReverse', from: 30, speed: 1 },
      { type: 'stop' },
      { type: 'seek', frame: 20 },
    ])
  })

  it('reverse stops at frame 0 on the whole file', () => {
    const { state, calls } = run(paused(3), [{ type: 'shuttleReverse' }, { type: 'presented', frame: 0 }])
    expect(state).toEqual(paused(0))
    expect(calls.slice(1)).toEqual([{ type: 'stop' }, { type: 'seek', frame: 0 }])
  })

  it('forward stops on the last frame of the span', () => {
    const { state, calls } = run(
      paused(50),
      [{ type: 'toggle' }, { type: 'presented', frame: 58 }, { type: 'presented', frame: 59 }],
      SUBCLIP,
    )
    expect(state).toEqual(paused(59))
    expect(calls).toEqual([
      { type: 'play', from: 50, end: 60, rate: 1 },
      { type: 'stop' },
      { type: 'seek', frame: 59 },
    ])
  })

  it('a frame past the span end (a skipping clock) stops on the last frame', () => {
    const { state } = run(paused(90), [{ type: 'toggle' }, { type: 'presented', frame: 104 }])
    expect(state).toEqual(paused(99))
  })

  it('play from the last frame starts over at the window start', () => {
    expect(stepSourceTransport(paused(59), { type: 'toggle' }, SUBCLIP).calls).toEqual([
      { type: 'play', from: 20, end: 60, rate: 1 },
    ])
    expect(stepSourceTransport(paused(99), { type: 'shuttleForward' }, WHOLE).calls).toEqual([
      { type: 'play', from: 0, end: 100, rate: 1 },
    ])
  })

  it('a one-frame window only shows its frame', () => {
    const still: SourceTransportBounds = { window: { start: 0, end: 1 }, inPoint: null, outPoint: null }
    expect(stepSourceTransport(paused(0), { type: 'toggle' }, still)).toEqual({
      state: paused(0),
      calls: [{ type: 'seek', frame: 0 }],
    })
  })
})

describe('play In to Out', () => {
  it('plays a 3-frame span with Out exclusive and stops on its last frame', () => {
    const marked: SourceTransportBounds = { ...WHOLE, inPoint: 10, outPoint: 13 }
    const { state, calls } = run(
      paused(70),
      [
        { type: 'playInToOut' },
        { type: 'presented', frame: 10 },
        { type: 'presented', frame: 11 },
        { type: 'presented', frame: 12 },
      ],
      marked,
    )
    expect(calls).toEqual([
      { type: 'play', from: 10, end: 13, rate: 1 },
      { type: 'stop' },
      { type: 'seek', frame: 12 },
    ])
    expect(state).toEqual(paused(12))
  })

  it('uses the window start or end for a missing mark', () => {
    expect(
      stepSourceTransport(paused(0), { type: 'playInToOut' }, { ...SUBCLIP, outPoint: 40 }).calls,
    ).toEqual([{ type: 'play', from: 20, end: 40, rate: 1 }])
    expect(
      stepSourceTransport(paused(0), { type: 'playInToOut' }, { ...SUBCLIP, inPoint: 30 }).calls,
    ).toEqual([{ type: 'play', from: 30, end: 60, rate: 1 }])
  })

  it('restarts the span while already playing', () => {
    const marked: SourceTransportBounds = { ...WHOLE, inPoint: 10, outPoint: 30 }
    const { calls } = run(paused(5), [{ type: 'toggle' }, { type: 'presented', frame: 50 }, { type: 'playInToOut' }], marked)
    expect(calls.at(-1)).toEqual({ type: 'play', from: 10, end: 30, rate: 1 })
  })

  it('does nothing without marks and only shows a one-frame span', () => {
    expect(stepSourceTransport(paused(4), { type: 'playInToOut' }, WHOLE)).toEqual({ state: paused(4), calls: [] })
    expect(
      stepSourceTransport(paused(4), { type: 'playInToOut' }, { ...WHOLE, inPoint: 8, outPoint: 9 }),
    ).toEqual({ state: paused(8), calls: [{ type: 'seek', frame: 8 }] })
  })
})

describe('seek, step and preview', () => {
  it('seek clamps to the subclip window and stops playback first', () => {
    expect(stepSourceTransport(paused(30), { type: 'seek', frame: 5 }, SUBCLIP)).toEqual({
      state: paused(20),
      calls: [{ type: 'seek', frame: 20 }],
    })
    const { state, calls } = run(paused(30), [{ type: 'toggle' }, { type: 'seek', frame: 99 }], SUBCLIP)
    expect(state).toEqual(paused(59))
    expect(calls.slice(1)).toEqual([{ type: 'stop' }, { type: 'seek', frame: 59 }])
  })

  it('frame step moves from the frame on screen and stays in the window', () => {
    expect(run(paused(30), [{ type: 'step', frames: -1 }, { type: 'step', frames: -1 }]).state).toEqual(paused(28))
    expect(stepSourceTransport(paused(59), { type: 'step', frames: 1 }, SUBCLIP).state).toEqual(paused(59))
  })

  it('a preview shows its frame without committing it, then returns to the committed frame', () => {
    const { state, calls } = run(paused(30), [
      { type: 'preview', frame: 44 },
      { type: 'presented', frame: 44 },
      { type: 'preview', frame: null },
    ])
    expect(state).toEqual(paused(30))
    expect(calls).toEqual([
      { type: 'seek', frame: 44 },
      { type: 'seek', frame: 30 },
    ])
  })

  it('a preview during playback changes nothing', () => {
    const playing = stepSourceTransport(paused(0), { type: 'toggle' }, WHOLE).state
    expect(stepSourceTransport(playing, { type: 'preview', frame: 50 }, WHOLE)).toEqual({ state: playing, calls: [] })
  })

  it('a frame presented while paused does not move the committed frame', () => {
    expect(stepSourceTransport(paused(30), { type: 'presented', frame: 31 }, WHOLE)).toEqual({
      state: paused(30),
      calls: [],
    })
  })
})

describe('attaching a new picture', () => {
  it('re-establishes each mode at the current frame', () => {
    expect(stepSourceTransport(paused(12), { type: 'attached' }, WHOLE).calls).toEqual([{ type: 'seek', frame: 12 }])

    const forward = run(paused(10), [{ type: 'shuttleForward' }, { type: 'shuttleForward' }, { type: 'presented', frame: 33 }])
    expect(stepSourceTransport(forward.state, { type: 'attached' }, WHOLE).calls).toEqual([
      { type: 'play', from: 33, end: 100, rate: 2 },
    ])

    const reverse = run(paused(70), [{ type: 'shuttleReverse' }, { type: 'presented', frame: 64 }])
    expect(stepSourceTransport(reverse.state, { type: 'attached' }, WHOLE).calls).toEqual([
      { type: 'playReverse', from: 64, speed: 1 },
    ])
  })

  it('stops a forward play that has no frames left', () => {
    const forward: SourceTransportState = {
      mode: { kind: 'forward', rate: 1, from: 90, end: 100, shuttle: false },
      frame: 99,
    }
    expect(stepSourceTransport(forward, { type: 'attached' }, WHOLE)).toEqual({
      state: paused(99),
      calls: [{ type: 'stop' }, { type: 'seek', frame: 99 }],
    })
  })

  it('keeps a re-established play inside the window the engine accepts', () => {
    const forward: SourceTransportState = {
      mode: { kind: 'forward', rate: 2, from: 0, end: 120, shuttle: true },
      frame: 40,
    }
    expect(stepSourceTransport(forward, { type: 'attached' }, WHOLE).calls).toEqual([
      { type: 'play', from: 40, end: 100, rate: 2 },
    ])
  })
})

describe('span ends at shuttle speeds', () => {
  it('stops when a 2x play shows its last frame short of the span end, and lands on the last frame', () => {
    const marked: SourceTransportBounds = { ...WHOLE, inPoint: 10, outPoint: 16 }
    const { state, calls } = run(
      paused(0),
      [
        { type: 'playInToOut' },
        { type: 'shuttleForward' },
        { type: 'presented', frame: 12 },
        { type: 'presented', frame: 14 },
      ],
      marked,
    )
    expect(calls).toEqual([
      { type: 'play', from: 10, end: 16, rate: 1 },
      { type: 'play', from: 10, end: 16, rate: 2 },
      { type: 'stop' },
      { type: 'seek', frame: 15 },
    ])
    expect(state).toEqual(paused(15))
  })

  it('settles on the last frame instead of playing a 2x or 4x span that would show only its first frame', () => {
    // 2x from 98 of 100 and 4x from 97 of 100 would show one frame, which never fills the preroll.
    const twice = run(paused(90), [{ type: 'shuttleForward' }, { type: 'presented', frame: 98 }, { type: 'shuttleForward' }])
    expect(twice.calls).toEqual([
      { type: 'play', from: 90, end: 100, rate: 1 },
      { type: 'stop' },
      { type: 'seek', frame: 99 },
    ])
    expect(twice.state).toEqual(paused(99))

    const fourTimes = run(paused(90), [
      { type: 'shuttleForward' },
      { type: 'presented', frame: 95 },
      { type: 'shuttleForward' },
      { type: 'presented', frame: 97 },
      { type: 'shuttleForward' },
    ])
    expect(fourTimes.calls).toEqual([
      { type: 'play', from: 90, end: 100, rate: 1 },
      { type: 'play', from: 95, end: 100, rate: 2 },
      { type: 'stop' },
      { type: 'seek', frame: 99 },
    ])
    expect(fourTimes.state).toEqual(paused(99))

    // Three frames left at 2x still play: the span shows 10 and 12, enough to start.
    const marked: SourceTransportBounds = { ...WHOLE, inPoint: 10, outPoint: 13 }
    const short = run(paused(0), [{ type: 'playInToOut' }, { type: 'shuttleForward' }], marked)
    expect(short.calls).toEqual([
      { type: 'play', from: 10, end: 13, rate: 1 },
      { type: 'play', from: 10, end: 13, rate: 2 },
    ])
  })

  it('finds the last frame each rate shows', () => {
    const span = (rate: 1 | 2 | 4, from: number, end: number) =>
      lastSpanFrame({ kind: 'forward', rate, from, end, shuttle: true })
    expect(span(1, 10, 16)).toBe(15)
    expect(span(2, 10, 16)).toBe(14)
    expect(span(2, 10, 17)).toBe(16)
    expect(span(4, 0, 100)).toBe(96)
    expect(span(4, 97, 100)).toBe(97)
  })
})

describe('bounding the window by the engine', () => {
  it('cuts the window to the frames the engine accepts and leaves it alone otherwise', () => {
    expect(boundSourceTransport(WHOLE, null)).toBe(WHOLE)
    expect(boundSourceTransport(WHOLE, 120)).toBe(WHOLE)
    expect(boundSourceTransport(WHOLE, 98).window).toEqual({ start: 0, end: 98 })
    expect(boundSourceTransport(SUBCLIP, 40).window).toEqual({ start: 20, end: 40 })
    expect(boundSourceTransport(SUBCLIP, 10).window).toEqual({ start: 9, end: 10 })
  })
})
