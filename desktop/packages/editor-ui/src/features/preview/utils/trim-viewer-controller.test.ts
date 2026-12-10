import { describe, expect, it } from 'vitest'
import type { MediaViewerBridge, MediaViewerInfo, MediaViewerSpec } from '@editor/host-bridge'
import {
  acquireTrimViewer,
  createTrimViewerController,
  WARM_IDLE_MS,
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
  it('seeks only once the viewport is ready, then once per animation frame to the latest frame', async () => {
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
    expect(t.calls.filter((call) => call.startsWith('seek'))).toEqual(['seek trim-out 10', 'seek trim-out 13'])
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

  it('converts the clip’s source rate to the file’s rate and clamps to the file', async () => {
    const t = setup()
    await openOn(t, 'a', 1)
    t.controller.setFrame(30, 60)
    t.flushFrame()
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
