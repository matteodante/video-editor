import { describe, expect, it, vi } from 'vitest'
import type { MediaViewerBridge } from '@editor/host-bridge'
import type { SourceClockController } from '../components/source-clock'
import {
  createClockTransportEngine,
  createSourceTransportRunner,
  createSourceViewerEngine,
  SOURCE_SEEK_TIMEOUT_MS,
  sourceMonitorEngineKind,
  type SourceEngineEvent,
} from './source-transport-engines'
import { SOURCE_TRANSPORT_PAUSED, type SourceTransportBounds } from './source-transport'

type ViewerLogEntry = [string, ...unknown[]]

/** A media viewer bridge that logs every transport call, interleaved with the presenter's playing switches. */
function fakeViewers(log: ViewerLogEntry[]): MediaViewerBridge {
  const unused = () => {
    throw new Error('not used by the transport')
  }
  return {
    open: unused,
    close: unused,
    info: unused,
    play: (_key, from, options) => log.push(['play', from, options]),
    playReverse: (_key, from, speed) => log.push(['playReverse', from, speed]),
    stop: () => log.push(['stop']),
    seek: (_key, frame) => log.push(['seek', frame]),
    warm: unused,
    startAudio: unused,
    setMonitor: unused,
    telemetry: unused,
    subscribe: unused,
  }
}

function attachedViewer(frames = 100) {
  const log: ViewerLogEntry[] = []
  const engine = createSourceViewerEngine(fakeViewers(log), 'source')
  const events: SourceEngineEvent[] = []
  engine.subscribe((event) => events.push(event))
  engine.attach({ frames, setPlaying: (playing) => log.push(['playing', playing]) })
  return { engine, log, events }
}

describe('the native viewer engine', () => {
  it('switches the presenter before each call and maps rates to the viewer API', () => {
    const { engine, log } = attachedViewer()
    engine.apply([
      { type: 'play', from: 10, end: 40, rate: 1 },
      { type: 'play', from: 12, end: 40, rate: 4 },
      { type: 'playReverse', from: 30, speed: 2 },
      { type: 'stop' },
      { type: 'seek', frame: 30 },
    ])
    expect(log).toEqual([
      ['playing', true],
      ['play', 10, { end: 40 }],
      ['playing', true],
      ['play', 12, { end: 40, rate: { num: 4, den: 1 } }],
      ['playing', false],
      ['playReverse', 30, 2],
      ['playing', false],
      ['stop'],
      ['playing', false],
      ['seek', 30],
    ])
  })

  it('clamps frames to the viewer frame count the engine enforces', () => {
    const { engine, log } = attachedViewer(50)
    engine.apply([
      { type: 'seek', frame: 80 },
      { type: 'play', from: 70, end: 90, rate: 1 },
      { type: 'playReverse', from: 99, speed: 1 },
    ])
    expect(log.filter(([name]) => name !== 'playing')).toEqual([
      ['seek', 49],
      ['play', 49, { end: 50 }],
      ['playReverse', 49, 1],
    ])
    expect(engine.frameLimit()).toBe(50)
  })

  it('skips a seek to the frame the last call already asked for', () => {
    const { engine, log } = attachedViewer()
    engine.apply([{ type: 'seek', frame: 7 }])
    engine.apply([{ type: 'seek', frame: 7 }])
    engine.apply([{ type: 'stop' }, { type: 'seek', frame: 7 }])
    expect(log.filter(([name]) => name === 'seek')).toEqual([
      ['seek', 7],
      ['seek', 7],
    ])
  })

  it('drops calls until a viewport attaches, then announces the attach', () => {
    const log: ViewerLogEntry[] = []
    const engine = createSourceViewerEngine(fakeViewers(log), 'source')
    const events: SourceEngineEvent[] = []
    engine.subscribe((event) => events.push(event))
    engine.apply([{ type: 'seek', frame: 3 }])
    expect(log).toEqual([])
    engine.attach({ frames: 10, setPlaying: () => {} })
    engine.attach({ frames: 10, setPlaying: () => {} })
    expect(events).toEqual([{ type: 'attach' }, { type: 'attach' }])
    engine.detach('reopening')
    engine.apply([{ type: 'seek', frame: 4 }])
    expect(log).toEqual([])
    expect(engine.canPlay()).toBe(true)
  })

  it('refuses playback once unavailable and reports the loss once', () => {
    const { engine, events } = attachedViewer()
    engine.detach('unavailable')
    engine.detach('unavailable')
    expect(engine.canPlay()).toBe(false)
    expect(events.filter((event) => event.type === 'lost')).toHaveLength(1)
  })

  it('drops frames of a superseded request so a late frame cannot end the new span', () => {
    const { engine, events } = attachedViewer()
    engine.apply([{ type: 'play', from: 0, end: 100, rate: 1 }])
    engine.presented({ n: 11, request: 4 })
    engine.apply([{ type: 'play', from: 10, end: 13, rate: 1 }])
    engine.presented({ n: 12, request: 4 })
    engine.presented({ n: 10, request: 5 })
    expect(events.filter((event) => event.type === 'frame')).toEqual([
      { type: 'frame', frame: 11 },
      { type: 'frame', frame: 10 },
    ])
  })

  it('drops frames the latest call could not have shown, even before the superseded play showed any', () => {
    const { engine, events } = attachedViewer()
    engine.apply([{ type: 'play', from: 40, end: 100, rate: 1 }])
    engine.apply([{ type: 'play', from: 10, end: 13, rate: 1 }])
    engine.presented({ n: 50, request: 7 })
    engine.presented({ n: 10, request: 8 })
    engine.apply([{ type: 'playReverse', from: 30, speed: 1 }])
    engine.presented({ n: 31, request: 8 })
    engine.presented({ n: 29, request: 9 })
    expect(events.filter((event) => event.type === 'frame')).toEqual([
      { type: 'frame', frame: 10 },
      { type: 'frame', frame: 29 },
    ])
  })
  it('keeps one seek in flight and sends only the latest waiting seek once its frame lands', () => {
    const { engine, log, events } = attachedViewer()
    engine.apply([{ type: 'seek', frame: 60 }])
    engine.apply([{ type: 'seek', frame: 59 }])
    engine.apply([{ type: 'seek', frame: 58 }])
    engine.apply([{ type: 'seek', frame: 57 }])
    expect(log.filter(([name]) => name === 'seek')).toEqual([['seek', 60]])
    engine.presented({ n: 60, request: 1 })
    expect(log.filter(([name]) => name === 'seek')).toEqual([
      ['seek', 60],
      ['seek', 57],
    ])
    engine.presented({ n: 57, request: 2 })
    engine.apply([{ type: 'seek', frame: 50 }])
    expect(log.filter(([name]) => name === 'seek')).toEqual([
      ['seek', 60],
      ['seek', 57],
      ['seek', 50],
    ])
    expect(events.filter((event) => event.type === 'frame')).toEqual([
      { type: 'frame', frame: 60 },
      { type: 'frame', frame: 57 },
    ])
  })

  it('shows frames all through a backward scrub slower to decode than the scrub moves', () => {
    // Every seek takes three scrub steps to decode; a frame lands only for the request still current, as main forwards.
    const { engine, log, events } = attachedViewer(400)
    let request = 0
    let pending: { n: number; request: number; due: number } | null = null
    let seen = 0
    const takeSentSeek = (step: number) => {
      for (const [name, frame] of log.slice(seen)) {
        if (name !== 'seek') continue
        request += 1
        pending = { n: frame as number, request, due: step + 3 }
      }
      seen = log.length
    }
    for (let step = 0; step < 60; step += 1) {
      engine.apply([{ type: 'seek', frame: 300 - step }])
      takeSentSeek(step)
      const landing = pending as { n: number; request: number; due: number } | null
      if (landing && landing.due <= step && landing.request === request) {
        pending = null
        engine.presented({ n: landing.n, request: landing.request })
        takeSentSeek(step)
      }
    }
    const shown = events.filter((event) => event.type === 'frame').map((event) => (event as { frame: number }).frame)
    expect(shown.length).toBeGreaterThanOrEqual(15)
    expect(shown).toEqual([...shown].sort((a, b) => b - a))
  })

  it('sends the waiting seek after a timeout when the in-flight frame never lands, and a play drops it', () => {
    vi.useFakeTimers()
    try {
      const { engine, log } = attachedViewer()
      engine.apply([{ type: 'seek', frame: 20 }])
      engine.apply([{ type: 'seek', frame: 19 }])
      vi.advanceTimersByTime(SOURCE_SEEK_TIMEOUT_MS)
      expect(log.filter(([name]) => name === 'seek')).toEqual([
        ['seek', 20],
        ['seek', 19],
      ])
      engine.apply([{ type: 'seek', frame: 18 }])
      engine.apply([{ type: 'play', from: 18, end: 100, rate: 1 }])
      vi.advanceTimersByTime(SOURCE_SEEK_TIMEOUT_MS * 2)
      engine.presented({ n: 18, request: 3 })
      expect(log.filter(([name]) => name === 'seek')).toEqual([
        ['seek', 20],
        ['seek', 19],
      ])
    } finally {
      vi.useRealTimers()
    }
  })
})

describe('the transport over the native viewer', () => {
  it('ignores a late frame of the previous play when Play In to Out restarts the span', () => {
    const log: ViewerLogEntry[] = []
    const engine = createSourceViewerEngine(fakeViewers(log), 'source')
    const runner = createSourceTransportRunner(engine, () => ({
      window: { start: 0, end: 100 },
      inPoint: 10,
      outPoint: 13,
    }))
    runner.connect()
    runner.dispatch({ type: 'seek', frame: 40 })
    engine.attach({ frames: 100, setPlaying: () => {} })
    runner.dispatch({ type: 'toggle' })
    runner.dispatch({ type: 'playInToOut' })
    engine.presented({ n: 41, request: 3 })
    expect(runner.state().mode).toEqual({ kind: 'forward', rate: 1, from: 10, end: 13, shuttle: false })
    engine.presented({ n: 10, request: 4 })
    engine.presented({ n: 11, request: 4 })
    engine.presented({ n: 12, request: 4 })
    expect(runner.state()).toEqual({ mode: SOURCE_TRANSPORT_PAUSED, frame: 12 })
    expect(log.filter(([name]) => name !== 'playing')).toEqual([
      ['seek', 40],
      ['play', 40, { end: 100 }],
      ['play', 10, { end: 13 }],
      ['stop'],
      ['seek', 12],
    ])
  })
})

/** A synchronous stand-in for the rAF clock: `tick` advances one frame at the playback rate, stopping at either end like the real clock. */
function fakeClock(durationInFrames: number) {
  const maxFrame = Math.max(0, durationInFrames - 1)
  const listeners = new Set<(frame: number) => void>()
  let frame = 0
  let playing = false
  let rate = 1
  const emit = (next: number) => {
    frame = next
    for (const listener of listeners) listener(next)
  }
  const clock: SourceClockController = {
    get currentFrame() {
      return frame
    },
    get isPlaying() {
      return playing
    },
    seekToFrame: (next) => emit(Math.max(0, Math.min(maxFrame, Math.round(next)))),
    onFrameChange: (listener) => {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    play: () => {
      if (rate >= 0 && frame >= maxFrame) emit(0)
      else if (rate < 0 && frame <= 0) emit(maxFrame)
      playing = true
    },
    pause: () => {
      playing = false
    },
    setPlaybackRate: (next) => {
      rate = next
    },
    getPlaybackRate: () => rate,
    setVolume: () => {},
    setMuted: () => {},
  }
  const tick = () => {
    if (!playing) return
    const next = Math.max(0, Math.min(maxFrame, frame + rate))
    if (next === maxFrame || next === 0) playing = false
    if (next !== frame) emit(next)
  }
  return { clock, tick, isPlaying: () => playing }
}

/** The monitor's transport over the clock engine: actions in, the clock's frames back as `presented`. */
function clockTransport(durationInFrames: number, bounds: SourceTransportBounds) {
  const { clock, tick, isPlaying } = fakeClock(durationInFrames)
  const runner = createSourceTransportRunner(createClockTransportEngine(clock), () => bounds)
  runner.connect()
  return {
    dispatch: runner.dispatch,
    tick,
    state: runner.state,
    clockFrame: () => clock.currentFrame,
    clockPlaying: isPlaying,
  }
}

describe('the rAF clock engine', () => {
  it('only shows the frame of a one-frame image', () => {
    const t = clockTransport(1, { window: { start: 0, end: 1 }, inPoint: null, outPoint: null })
    t.dispatch({ type: 'toggle' })
    expect(t.state()).toEqual({ mode: SOURCE_TRANSPORT_PAUSED, frame: 0 })
    expect(t.clockPlaying()).toBe(false)
  })

  it('plays forward and stops by itself on the last frame', () => {
    const t = clockTransport(5, { window: { start: 0, end: 5 }, inPoint: null, outPoint: null })
    t.dispatch({ type: 'toggle' })
    for (let i = 0; i < 10; i++) t.tick()
    expect(t.state()).toEqual({ mode: SOURCE_TRANSPORT_PAUSED, frame: 4 })
    expect(t.clockFrame()).toBe(4)
    expect(t.clockPlaying()).toBe(false)
  })

  it('stops at the Out mark even though the clock could play on', () => {
    const t = clockTransport(100, { window: { start: 0, end: 100 }, inPoint: 10, outPoint: 13 })
    t.dispatch({ type: 'playInToOut' })
    for (let i = 0; i < 10; i++) t.tick()
    expect(t.state()).toEqual({ mode: SOURCE_TRANSPORT_PAUSED, frame: 12 })
    expect(t.clockFrame()).toBe(12)
    expect(t.clockPlaying()).toBe(false)
  })

  it('reverses down to frame 0 and stops there', () => {
    const t = clockTransport(10, { window: { start: 0, end: 10 }, inPoint: null, outPoint: null })
    t.dispatch({ type: 'seek', frame: 6 })
    t.dispatch({ type: 'shuttleReverse' })
    t.dispatch({ type: 'shuttleReverse' })
    for (let i = 0; i < 10; i++) t.tick()
    expect(t.state()).toEqual({ mode: SOURCE_TRANSPORT_PAUSED, frame: 0 })
    expect(t.clockFrame()).toBe(0)
    expect(t.clockPlaying()).toBe(false)
  })
})

describe('the transport runner', () => {
  it('refuses to play while the engine cannot, but still moves the paused frame', () => {
    const runner = createSourceTransportRunner(createSourceViewerEngine(undefined, 'source'), () => ({
      window: { start: 0, end: 50 },
      inPoint: null,
      outPoint: null,
    }))
    runner.dispatch({ type: 'toggle' })
    runner.dispatch({ type: 'shuttleReverse' })
    expect(runner.state().mode).toEqual(SOURCE_TRANSPORT_PAUSED)
    runner.dispatch({ type: 'seek', frame: 12 })
    expect(runner.state()).toEqual({ mode: SOURCE_TRANSPORT_PAUSED, frame: 12 })
  })

  it('stops playback when the engine is lost', () => {
    const { engine } = attachedViewer()
    const runner = createSourceTransportRunner(engine, () => ({
      window: { start: 0, end: 100 },
      inPoint: null,
      outPoint: null,
    }))
    runner.connect()
    runner.dispatch({ type: 'toggle' })
    expect(runner.state().mode.kind).toBe('forward')
    engine.detach('unavailable')
    expect(runner.state().mode).toEqual(SOURCE_TRANSPORT_PAUSED)
  })

  it('plays to the end of the frames the viewer has when the monitor counts more', () => {
    const { engine, log } = attachedViewer(80)
    const runner = createSourceTransportRunner(engine, () => ({
      window: { start: 0, end: 82 },
      inPoint: null,
      outPoint: null,
    }))
    runner.connect()
    runner.dispatch({ type: 'seek', frame: 70 })
    runner.dispatch({ type: 'toggle' })
    engine.presented({ n: 79, request: 1 })
    expect(runner.state()).toEqual({ mode: SOURCE_TRANSPORT_PAUSED, frame: 79 })
    expect(log.filter(([name]) => name !== 'playing')).toEqual([
      ['seek', 70],
      ['play', 70, { end: 80 }],
      ['stop'],
      ['seek', 79],
    ])
  })

  it('tells subscribers about mode and frame changes only', () => {
    const { engine } = attachedViewer()
    const runner = createSourceTransportRunner(engine, () => ({
      window: { start: 0, end: 100 },
      inPoint: null,
      outPoint: null,
    }))
    const seen: string[] = []
    runner.subscribe((state) => seen.push(`${state.mode.kind}@${state.frame}`))
    runner.dispatch({ type: 'stop' })
    runner.dispatch({ type: 'seek', frame: 5 })
    runner.dispatch({ type: 'seek', frame: 5 })
    runner.dispatch({ type: 'toggle' })
    expect(seen).toEqual(['paused@5', 'forward@5'])
  })
})

describe('sourceMonitorEngineKind', () => {
  const native = { viewers: true, fileOnDisk: true }

  it('plays audio on the native viewer when the host has viewers and the file is on disk', () => {
    expect(sourceMonitorEngineKind('audio', native)).toBe('viewer')
    expect(sourceMonitorEngineKind('video', native)).toBe('viewer')
  })

  it('keeps audio on the clock without viewers or a file on disk, and never sends stills to the viewer', () => {
    expect(sourceMonitorEngineKind('audio', { viewers: false, fileOnDisk: true })).toBe('clock')
    expect(sourceMonitorEngineKind('audio', { viewers: true, fileOnDisk: false })).toBe('clock')
    expect(sourceMonitorEngineKind('video', { viewers: false, fileOnDisk: false })).toBe('viewer')
    expect(sourceMonitorEngineKind('image', native)).toBe('clock')
    expect(sourceMonitorEngineKind('lottie', native)).toBe('clock')
  })
})
