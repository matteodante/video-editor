import { describe, expect, it, vi } from 'vitest'
import type { HostBridge, MediaViewerBridge, MediaViewerInfo, StreamInfo } from '@editor/host-bridge'
import { resolveViewportStream } from './stream'

const programInfo: StreamInfo = { frames: 300, width: 1920, height: 1080, rate: { num: 30, den: 1 }, preroll: 4 }
const sourceInfo: MediaViewerInfo = {
  frames: 120,
  width: 256,
  height: 144,
  rate: { num: 25, den: 1 },
  preroll: 2,
  viewportKey: 'source',
  mediaId: 'm1',
  generation: 3,
  openMs: 40,
}

function fakeHost(withViewers = true) {
  const programUnsub = vi.fn()
  const viewerUnsub = vi.fn()
  const viewers = {
    open: vi.fn(),
    close: vi.fn(),
    info: vi.fn(async (key: string) => (key === 'source' ? sourceInfo : null)),
    play: vi.fn(),
    playReverse: vi.fn(),
    stop: vi.fn(),
    seek: vi.fn(),
    warm: vi.fn(),
    startAudio: vi.fn(async () => {}),
    setMonitor: vi.fn(),
    telemetry: vi.fn(async () => ({ frame: 7, reverse: true })),
    subscribe: vi.fn(() => viewerUnsub),
  }
  const host = {
    frames: { info: vi.fn(async () => programInfo), subscribe: vi.fn(() => programUnsub) },
    playback: { play: vi.fn(), stop: vi.fn(), seek: vi.fn() },
    document: { snapshot: vi.fn(), patch: vi.fn() },
    engine: { open: vi.fn(), startAudio: vi.fn(async () => {}) },
    audio: { setMonitor: vi.fn(), telemetry: vi.fn() },
    ...(withViewers ? { viewers: viewers as unknown as MediaViewerBridge } : {}),
  } as unknown as HostBridge
  return { host, viewers, programUnsub, viewerUnsub }
}

describe('resolveViewportStream', () => {
  it('reads the program stream, its audio start and its audio clock without a viewer key', async () => {
    const { host, viewers, programUnsub } = fakeHost()
    const stream = resolveViewportStream(host)
    const onFrame = vi.fn()

    expect(await stream.info()).toBe(programInfo)
    expect(stream.subscribe(onFrame)).toBe(programUnsub)
    expect(host.frames.subscribe).toHaveBeenCalledWith(onFrame)
    stream.startAudio(5, 12)
    expect(host.engine?.startAudio).toHaveBeenCalledWith(5, 12)
    expect(stream.audio).toBe(host.audio)
    expect(viewers.subscribe).not.toHaveBeenCalled()
    expect(viewers.info).not.toHaveBeenCalled()
  })

  it('reads only the keyed viewer for a viewer key', async () => {
    const { host, viewers, viewerUnsub } = fakeHost()
    const stream = resolveViewportStream(host, 'source')
    const onFrame = vi.fn()

    expect(await stream.info()).toBe(sourceInfo)
    expect(viewers.info).toHaveBeenCalledWith('source')
    expect(stream.subscribe(onFrame)).toBe(viewerUnsub)
    expect(viewers.subscribe).toHaveBeenCalledWith('source', onFrame)
    stream.startAudio(9, 40)
    expect(viewers.startAudio).toHaveBeenCalledWith('source', 9, 40)
    expect(await stream.audio?.telemetry()).toEqual({ frame: 7, reverse: true })
    expect(viewers.telemetry).toHaveBeenCalledWith('source')
    stream.audio?.setMonitor(0.5, true)
    expect(viewers.setMonitor).toHaveBeenCalledWith('source', 0.5, true)
    expect(host.frames.subscribe).not.toHaveBeenCalled()
    expect(host.frames.info).not.toHaveBeenCalled()
    expect(host.engine?.startAudio).not.toHaveBeenCalled()
  })

  it('shares one audio clock per viewer key so the telemetry poller is shared', () => {
    const { host } = fakeHost()
    const a = resolveViewportStream(host, 'trim-in').audio
    const b = resolveViewportStream(host, 'trim-in').audio
    const c = resolveViewportStream(host, 'trim-out').audio
    expect(a).toBe(b)
    expect(a).not.toBe(c)
  })

  it('fails the stream info of a viewer that is not open, and of a host without viewers', async () => {
    const { host } = fakeHost()
    await expect(resolveViewportStream(host, 'trim-out').info()).rejects.toThrow('the trim-out viewer is not open')
    const bare = fakeHost(false).host
    const stream = resolveViewportStream(bare, 'source')
    await expect(stream.info()).rejects.toThrow('no media viewers')
    expect(stream.audio).toBeUndefined()
  })
})
