import { describe, expect, it } from 'vitest'
import type { MediaViewerBridge, MediaViewerInfo, MediaViewerSpec } from '@editor/host-bridge'
import {
  acquireTrimViewer,
  createTrimViewerController,
  SEEK_TIMEOUT_MS,
  WARM_IDLE_MS,
  type TrimViewerController,
  type TrimViewerScheduler,
  type TrimViewerState,
} from './trim-viewer-controller'

interface Deferred<T> {
  resolve: (value: T) => void
  reject: (error: unknown) => void
}

function spec(mediaId: string, renderWidth = 640): MediaViewerSpec {
  return {
    mediaId,
    path: `/Volumes/SSD/${mediaId}.mp4`,
    frames: 600,
    rate: { num: 30, den: 1 },
    width: 1920,
    height: 1080,
    hasAudio: false,
    renderWidth,
    renderHeight: 360,
  }
}

function info(mediaId: string, generation: number): MediaViewerInfo {
  return {
    viewportKey: 'trim-out',
    mediaId,
    generation,
    openMs: 1,
    frames: 600,
    width: 640,
    height: 360,
    rate: { num: 30, den: 1 },
    preroll: 0,
  }
}

/** A viewer bridge whose opens and closes settle when the test says so; every call is recorded. */
function fakeViewers() {
  const calls: string[] = []
  const opens: Deferred<MediaViewerInfo>[] = []
  const closes: Deferred<void>[] = []
  const viewers = {
    open: (key: string, s: MediaViewerSpec) => {
      calls.push(`open ${key} ${s.mediaId}`)
      return new Promise<MediaViewerInfo>((resolve, reject) => opens.push({ resolve, reject }))
    },
    close: (key: string) => {
      calls.push(`close ${key}`)
      return new Promise<void>((resolve, reject) => closes.push({ resolve, reject }))
    },
    seek: (key: string, frame: number) => calls.push(`seek ${key} ${frame}`),
    warm: (key: string, from: number, end: number) => calls.push(`warm ${key} ${from}-${end}`),
  } as unknown as MediaViewerBridge
  return { viewers, calls, opens, closes }
}

/** Animation frames and timers that run only when the test flushes them. */
function manualScheduler() {
  let frames: (() => void)[] = []
  let timers: { run: () => void; ms: number }[] = []
  const scheduler: TrimViewerScheduler = {
    frame(run) {
      frames.push(run)
      return () => {
        frames = frames.filter((queued) => queued !== run)
      }
    },
    later(run, ms) {
      const timer = { run, ms }
      timers.push(timer)
      return () => {
        timers = timers.filter((queued) => queued !== timer)
      }
    },
  }
  return {
    scheduler,
    flushFrame() {
      const due = frames
      frames = []
      for (const run of due) run()
    },
    flushTimers() {
      const due = timers
      timers = []
      for (const timer of due) timer.run()
      return due.map((timer) => timer.ms)
    },
  }
}

const settled = () => new Promise<void>((resolve) => setTimeout(resolve, 0))

function setup() {
  const bridge = fakeViewers()
  const clock = manualScheduler()
  const states: TrimViewerState[] = []
  const controller = createTrimViewerController({
    viewers: bridge.viewers,
    key: 'trim-out',
    scheduler: clock.scheduler,
    onState: (state) => states.push(state),
  })
  return { ...bridge, ...clock, states, controller }
}

async function openOn(t: ReturnType<typeof setup>, mediaId: string, generation: number) {
  t.controller.setTarget(spec(mediaId))
  t.opens.at(-1)!.resolve(info(mediaId, generation))
  await settled()
  t.controller.ready(generation)
}

describe('trim viewer lifecycle', () => {
  it('opens the wanted media and reports it open', async () => {
    const t = setup()
    t.controller.setTarget(spec('a'))
    expect(t.states.at(-1)).toEqual({ status: 'opening' })
    t.opens[0]!.resolve(info('a', 1))
    await settled()
    expect(t.states.at(-1)).toEqual({ status: 'open', info: info('a', 1) })
    expect(t.calls).toEqual(['open trim-out a'])
  })

  it('opens again only when the media changes, not for a new render size', async () => {
    const t = setup()
    await openOn(t, 'a', 1)
    t.controller.setTarget(spec('a', 1280))
    t.controller.setTarget(spec('b'))
    expect(t.calls.filter((call) => call.startsWith('open'))).toEqual(['open trim-out a', 'open trim-out b'])
  })

  it('never shows a stale open and never closes the key under the newer one', async () => {
    const t = setup()
    t.controller.setTarget(spec('a'))
    t.controller.setTarget(spec('b'))
    t.opens[0]!.resolve(info('a', 1))
    await settled()
    expect(t.states.some((state) => state.status === 'open')).toBe(false)
    expect(t.calls).toEqual(['open trim-out a', 'open trim-out b'])
    t.opens[1]!.resolve(info('b', 2))
    await settled()
    expect(t.states.at(-1)).toEqual({ status: 'open', info: info('b', 2) })
    expect(t.calls).not.toContain('close trim-out')
  })

  it('closes the viewer when nothing is wanted', async () => {
    const t = setup()
    await openOn(t, 'a', 1)
    t.controller.setTarget(null)
    expect(t.states.at(-1)).toEqual({ status: 'idle' })
    expect(t.calls.at(-1)).toBe('close trim-out')
  })

  it('closes after an open still in flight when disposed, and reports nothing more', async () => {
    const t = setup()
    t.controller.setTarget(spec('a'))
    const reported = t.states.length
    t.controller.dispose()
    expect(t.calls).toEqual(['open trim-out a'])
    t.opens[0]!.resolve(info('a', 1))
    await settled()
    expect(t.calls).toEqual(['open trim-out a', 'close trim-out'])
    expect(t.states).toHaveLength(reported)
  })

  it('reports a failed open and retries the same media only after a null target', async () => {
    const t = setup()
    t.controller.setTarget(spec('a'))
    t.opens[0]!.reject(new Error('no decoder'))
    await settled()
    expect(t.states.at(-1)).toEqual({ status: 'failed' })
    t.controller.setTarget(spec('a', 1280))
    expect(t.calls).toEqual(['open trim-out a'])
    t.controller.setTarget(null)
    expect(t.calls.at(-1)).toBe('close trim-out')
    t.controller.setTarget(spec('a'))
    t.closes[0]!.resolve()
    await settled()
    expect(t.calls).toEqual(['open trim-out a', 'close trim-out', 'open trim-out a'])
  })
})

describe('shared trim viewer per key', () => {
  function acquire(bridge: ReturnType<typeof fakeViewers>) {
    return acquireTrimViewer({ viewers: bridge.viewers, key: 'trim-out', scheduler: manualScheduler().scheduler })
  }

  it('hands every share of a key the same controller', () => {
    const bridge = fakeViewers()
    const first = acquire(bridge)
    const second = acquire(bridge)
    expect(second.controller).toBe(first.controller)
    expect(acquire(fakeViewers()).controller).not.toBe(first.controller)
  })

  it('keeps the next drag’s viewer when the previous drag ended with its open in flight', async () => {
    const bridge = fakeViewers()
    const first = acquire(bridge)
    first.controller.setTarget(spec('a'))
    first.release()
    const second = acquire(bridge)
    const states: TrimViewerState[] = []
    second.subscribe((state) => states.push(state))
    second.controller.setTarget(spec('b'))
    bridge.opens[0]!.resolve(info('a', 1))
    await settled()
    bridge.opens[1]!.resolve(info('b', 2))
    await settled()
    expect(bridge.calls).toEqual(['open trim-out a', 'open trim-out b'])
    expect(second.state()).toEqual({ status: 'open', info: info('b', 2) })
    expect(states.at(-1)).toEqual({ status: 'open', info: info('b', 2) })
  })

  it('closes the key when the last share is released, and opens it again for the next share', async () => {
    const bridge = fakeViewers()
    const first = acquire(bridge)
    const second = acquire(bridge)
    first.controller.setTarget(spec('a'))
    bridge.opens[0]!.resolve(info('a', 1))
    await settled()
    first.release()
    first.release()
    expect(bridge.calls).toEqual(['open trim-out a'])
    second.release()
    expect(bridge.calls).toEqual(['open trim-out a', 'close trim-out'])
    const third = acquire(bridge)
    third.controller.setTarget(spec('a'))
    expect(third.state()).toEqual({ status: 'opening' })
    bridge.closes[0]!.resolve()
    await settled()
    expect(bridge.calls).toEqual(['open trim-out a', 'close trim-out', 'open trim-out a'])
  })
})

describe('trim viewer seeks', () => {
  it('seeks only once the viewport is ready, then to the latest frame once the previous seek’s frame is shown', async () => {
    const t = setup()
    t.controller.setTarget(spec('a'))
    t.controller.setFrame(10, 30)
    t.opens[0]!.resolve(info('a', 1))
    await settled()
    expect(t.calls.filter((call) => call.startsWith('seek'))).toEqual([])
    t.controller.ready(1)
    expect(t.calls.at(-1)).toBe('seek trim-out 10')
    t.controller.setFrame(11, 30)
    t.controller.setFrame(12, 30)
    t.controller.setFrame(13, 30)
    t.flushFrame()
    expect(t.calls.filter((call) => call.startsWith('seek'))).toEqual(['seek trim-out 10'])
    t.controller.presented(10)
    expect(t.calls.filter((call) => call.startsWith('seek'))).toEqual(['seek trim-out 10', 'seek trim-out 13'])
    t.controller.setFrame(14, 30)
    t.controller.presented(13)
    t.flushFrame()
    expect(t.calls.filter((call) => call.startsWith('seek'))).toEqual(['seek trim-out 10', 'seek trim-out 13', 'seek trim-out 14'])
  })

  it('skips a frame it already sent, and sends it again to a viewport that became ready again', async () => {
    const t = setup()
    await openOn(t, 'a', 1)
    t.controller.setFrame(20, 30)
    t.flushFrame()
    t.controller.setFrame(20, 30)
    t.flushFrame()
    expect(t.calls.filter((call) => call.startsWith('seek'))).toEqual(['seek trim-out 20'])
    t.controller.ready(1)
    expect(t.calls.filter((call) => call.startsWith('seek'))).toEqual(['seek trim-out 20', 'seek trim-out 20'])
  })

  it('ignores the ready of an earlier viewer generation', async () => {
    const t = setup()
    t.controller.setFrame(5, 30)
    await openOn(t, 'a', 1)
    await openOn(t, 'b', 2)
    t.controller.ready(1)
    expect(t.calls.filter((call) => call.startsWith('seek'))).toEqual(['seek trim-out 5', 'seek trim-out 5'])
  })

  it('starts no seek or warm for a frame the viewer of an earlier media presents after the media changed', async () => {
    const t = setup()
    t.controller.setFrame(10, 30)
    await openOn(t, 'a', 1)
    t.controller.setTarget(spec('b'))
    t.controller.setFrame(11, 30)
    t.controller.presented(10)
    t.flushFrame()
    expect(t.flushTimers()).toEqual([])
    expect(t.calls.filter((call) => call.startsWith('seek') || call.startsWith('warm'))).toEqual(['seek trim-out 10'])
    t.opens.at(-1)!.resolve(info('b', 2))
    await settled()
    t.controller.ready(2)
    expect(t.calls.filter((call) => call.startsWith('seek'))).toEqual(['seek trim-out 10', 'seek trim-out 11'])
  })

  it('converts the clip’s source rate to the file’s rate and clamps to the file', async () => {
    const t = setup()
    await openOn(t, 'a', 1)
    t.controller.setFrame(30, 60)
    t.flushFrame()
    t.controller.presented(15)
    t.controller.setFrame(5000, 30)
    t.flushFrame()
    expect(t.calls.filter((call) => call.startsWith('seek'))).toEqual(['seek trim-out 15', 'seek trim-out 599'])
  })

  it('warms around the shown frame once the viewer has caught up and sat still', async () => {
    const t = setup()
    t.controller.setFrame(100, 30)
    await openOn(t, 'a', 1)
    t.controller.presented(99)
    expect(t.flushTimers()).toEqual([])
    t.controller.presented(100)
    expect(t.flushTimers()).toEqual([WARM_IDLE_MS])
    // 640 x 360 BGRA frames: 96 MiB holds 109 of them, 54 each side.
    expect(t.calls.at(-1)).toBe('warm trim-out 46-155')
  })

  it('sends the next seek anyway once a seek’s frame is overdue, the same frame again if nothing moved', async () => {
    const t = setup()
    t.controller.setFrame(10, 30)
    await openOn(t, 'a', 1)
    t.controller.setFrame(11, 30)
    t.flushFrame()
    expect(t.calls.filter((call) => call.startsWith('seek'))).toEqual(['seek trim-out 10'])
    expect(t.flushTimers()).toEqual([SEEK_TIMEOUT_MS])
    expect(t.flushTimers()).toEqual([SEEK_TIMEOUT_MS])
    expect(t.calls.filter((call) => call.startsWith('seek'))).toEqual(['seek trim-out 10', 'seek trim-out 11', 'seek trim-out 11'])
  })

  it('drops a pending warm when the frame moves, and warms again only after moving half a window', async () => {
    const t = setup()
    t.controller.setFrame(100, 30)
    await openOn(t, 'a', 1)
    t.controller.presented(100)
    t.controller.setFrame(101, 30)
    expect(t.flushTimers()).toEqual([])
    t.flushFrame()
    t.controller.presented(101)
    t.flushTimers()
    t.controller.setFrame(120, 30)
    t.flushFrame()
    t.controller.presented(120)
    t.flushTimers()
    t.controller.setFrame(200, 30)
    t.flushFrame()
    t.controller.presented(200)
    t.flushTimers()
    expect(t.calls.filter((call) => call.startsWith('warm'))).toEqual(['warm trim-out 47-156', 'warm trim-out 146-255'])
  })
})

/**
 * The controller on a virtual clock against a model of the host and the native viewer: each seek takes the next
 * request number; the engine, when free, renders the newest seek it has received, `renderMs` long; a rendered frame
 * reaches the viewport only if no later seek was sent before it arrived (main and the preload drop the frame of a
 * superseded request), and the viewport presents it at once. Animation frames tick at 120 Hz and messages take
 * `transitMs` each way.
 */
function slowEngine(renderMs: (frame: number, previous: number | null) => number, transitMs = 2) {
  let now = 0
  let order = 0
  let queue: { at: number; order: number; run: () => void }[] = []
  const at = (time: number, run: () => void) => {
    const event = { at: time, order: order++, run }
    queue.push(event)
    return () => {
      queue = queue.filter((queued) => queued !== event)
    }
  }
  let animationFrame: (() => void)[] = []
  const tick = () => {
    const due = animationFrame
    animationFrame = []
    for (const run of due) run()
    at(now + 1000 / 120, tick)
  }
  at(0, tick)
  const scheduler: TrimViewerScheduler = {
    frame(run) {
      animationFrame.push(run)
      return () => {
        animationFrame = animationFrame.filter((queued) => queued !== run)
      }
    },
    later: (run, ms) => at(now + ms, run),
  }

  let controller: TrimViewerController | null = null
  let requests = 0
  let newestSeek = 0
  let busy = false
  let waiting: { frame: number; request: number } | null = null
  let lastRendered: number | null = null
  const presented: { at: number; frame: number }[] = []
  const warms: number[] = []
  const render = (job: { frame: number; request: number }) => {
    busy = true
    at(now + renderMs(job.frame, lastRendered), () => {
      busy = false
      lastRendered = job.frame
      at(now + transitMs, () => {
        if (job.request < newestSeek) return
        presented.push({ at: now, frame: job.frame })
        controller?.presented(job.frame)
      })
      if (waiting) {
        const next = waiting
        waiting = null
        render(next)
      }
    })
  }
  const viewers = {
    open: () => Promise.resolve(info('a', 1)),
    close: () => Promise.resolve(),
    seek: (_key: string, frame: number) => {
      const job = { frame, request: ++requests }
      newestSeek = job.request
      at(now + transitMs, () => {
        if (busy) waiting = job
        else render(job)
      })
    },
    warm: () => warms.push(now),
  } as unknown as MediaViewerBridge

  return {
    viewers,
    scheduler,
    presented,
    warms,
    attach(next: TrimViewerController) {
      controller = next
    },
    /** Runs every event due up to `time`, in time order. */
    runUntil(time: number) {
      for (;;) {
        queue.sort((a, b) => a.at - b.at || a.order - b.order)
        const next = queue[0]
        if (!next || next.at > time) break
        queue.shift()
        now = next.at
        next.run()
      }
      now = time
    },
    at,
  }
}

describe('trim viewer seeks on an engine slower than the drag', () => {
  /** A forward step of a frame decodes on from the last one; any other seek decodes back from a keyframe. */
  const longGop = (frame: number, previous: number | null) => (previous !== null && frame - previous === 1 ? 4 : 40)

  async function drag(step: 1 | -1) {
    const engine = slowEngine(longGop)
    const controller = createTrimViewerController({ viewers: engine.viewers, key: 'trim-out', scheduler: engine.scheduler, onState: () => {} })
    engine.attach(controller)
    controller.setFrame(300, 30)
    controller.setTarget(spec('a'))
    await settled()
    controller.ready(1)
    engine.runUntil(200)
    // One second of pointer moves at 90 Hz, one frame each, then the pointer rests.
    const moves = 90
    for (let i = 1; i <= moves; i++) engine.at(200 + (i * 1000) / 90, () => controller.setFrame(300 + step * i, 30))
    engine.runUntil(1200)
    const duringDrag = engine.presented.filter((p) => p.at > 200 && p.at <= 1200)
    const warmsDuringDrag = engine.warms.filter((at) => at > 200 && at <= 1200)
    engine.runUntil(1600)
    return { duringDrag, warmsDuringDrag, last: engine.presented.at(-1), moves }
  }

  it('keeps presenting frames through a backward drag', async () => {
    const { duringDrag, warmsDuringDrag, last } = await drag(-1)
    // A 40 ms decode and two 2 ms hops per frame: about 22 frames in the second.
    expect(duringDrag.length).toBeGreaterThanOrEqual(15)
    expect(duringDrag.every((p, i) => i === 0 || p.frame < duringDrag[i - 1]!.frame)).toBe(true)
    expect(warmsDuringDrag).toEqual([])
    expect(last?.frame).toBe(210)
  })

  it('still presents a frame for nearly every pointer move of a forward drag', async () => {
    const { duringDrag, moves, last } = await drag(1)
    expect(duringDrag.length).toBeGreaterThanOrEqual(moves - 5)
    expect(last?.frame).toBe(390)
  })
})
