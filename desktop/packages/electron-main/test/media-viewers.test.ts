import { EventEmitter } from 'node:events'
import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  LIVE_LOG_CHANNEL,
  SEEK_CHANNEL,
  VIEWER_CLOSE_CHANNEL,
  VIEWER_INFO_CHANNEL,
  VIEWER_OPEN_CHANNEL,
  VIEWER_PLAY_CHANNEL,
  VIEWER_PLAY_REVERSE_CHANNEL,
  VIEWER_SEEK_CHANNEL,
  VIEWER_SET_MONITOR_CHANNEL,
  VIEWER_START_AUDIO_CHANNEL,
  VIEWER_STOP_CHANNEL,
  VIEWER_TELEMETRY_CHANNEL,
  VIEWER_WARM_CHANNEL,
} from '../src/channels'
import { closeViewersWithRenderer, registerViewerIpc, type ViewerHost } from '../src/viewer-ipc'

const spec = {
  mediaId: 'clip',
  path: '/tmp/clip.mp4',
  frames: 600,
  rate: { num: 30000, den: 1001 },
  width: 3840,
  height: 2160,
  hasAudio: true,
  renderWidth: 960,
  renderHeight: 540,
}

function mockPlayback(tag: string, closed: string[]) {
  let onFrame: ((frame: Record<string, unknown>) => void) | null = null
  return {
    info: {
      frames: 600,
      width: 960,
      height: 540,
      rateNum: 30000,
      rateDen: 1001,
      ring: 4,
      pixelFormat: 'bgra',
      adapter: 'mock',
      surfaceIds: [1, 2, 3, 4],
      scopeSurfaceIds: [],
    },
    held: 0,
    gpuErrors: 0,
    releaseErrors: 0,
    failure: null,
    reseeks: 0,
    connect: vi.fn((cb: (frame: Record<string, unknown>) => void) => {
      onFrame = cb
    }),
    emit: (frame: Record<string, unknown>) => onFrame?.(frame),
    play: vi.fn(),
    playSpan: vi.fn(),
    playReverse: vi.fn(),
    stop: vi.fn(),
    seek: vi.fn(),
    ramPreview: vi.fn(),
    startAudio: vi.fn(),
    setMonitorAudio: vi.fn(),
    release: vi.fn(),
    audioTelemetry: () => ({
      samplePosition: 0,
      timeSeconds: 0,
      frame: 40,
      playing: true,
      peakL: 0.3,
      peakR: 0.3,
      rmsL: 0.1,
      rmsR: 0.1,
      underruns: 0,
      headless: false,
      reverse: true,
    }),
    close: vi.fn(() => {
      closed.push(tag)
    }),
  }
}

describe('engine-worker media viewers', () => {
  afterEach(() => {
    vi.doUnmock('node:module')
  })

  it('opens a viewer per key under the host generation, tags its frames, gates stale commands and survives a program close', async () => {
    const port = new EventEmitter() as EventEmitter & { postMessage: ReturnType<typeof vi.fn> }
    port.postMessage = vi.fn()
    const origParentPort = (process as unknown as { parentPort?: unknown }).parentPort
    const origAddon = process.env.EDITOR_ENGINE_ADDON
    const closed: string[] = []
    const playbacks: Array<ReturnType<typeof mockPlayback>> = []
    const mockAddon = {
      openMediaViewer: vi.fn((description: Record<string, unknown>) => {
        const p = mockPlayback(`${String(description.viewportKey)}:${String(description.mediaId)}`, closed)
        playbacks.push(p)
        return p
      }),
      engineCounts: () => ({ threads: 0, decoders: 0, leases: 0 }),
    }
    vi.doMock('node:module', () => ({ createRequire: () => () => mockAddon }))
    const send = (data: Record<string, unknown>) => port.emit('message', { data })
    const replyFor = (id: number) =>
      port.postMessage.mock.calls.map((c) => c[0] as Record<string, unknown>).find((m) => m.id === id)
    try {
      ;(process as unknown as { parentPort: unknown }).parentPort = port
      process.env.EDITOR_ENGINE_ADDON = '/mock/addon.node'
      vi.resetModules()
      await import('../src/engine-worker')

      send({ type: 'openViewer', id: 1, viewportKey: 'source', viewerGeneration: 7, spec, ring: 4 })
      await vi.waitFor(() => expect(replyFor(1)).toBeDefined())
      expect(mockAddon.openMediaViewer).toHaveBeenCalledWith({
        viewportKey: 'source',
        mediaId: 'clip',
        path: '/tmp/clip.mp4',
        frames: 600,
        rateNum: 30000,
        rateDen: 1001,
        width: 3840,
        height: 2160,
        hasAudio: true,
        renderWidth: 960,
        renderHeight: 540,
        ring: 4,
      })
      expect(replyFor(1)).toMatchObject({ type: 'viewerOpened', info: { width: 960, surfaceIds: [1, 2, 3, 4] }, closedReport: null })
      expect(typeof replyFor(1)!.openMs).toBe('number')
      const source = playbacks[0]!

      source.emit({ n: 5, tick: 0, revision: 0, request: 3, slot: 1, generation: 9, readyMs: 2 })
      expect(port.postMessage).toHaveBeenLastCalledWith(
        expect.objectContaining({ type: 'viewerFrame', viewportKey: 'source', viewerGeneration: 7, n: 5, request: 3, slot: 1, generation: 9 }),
      )

      send({ type: 'viewerSeek', viewportKey: 'source', viewerGeneration: 7, frame: 10, request: 3 })
      send({ type: 'viewerSeek', viewportKey: 'source', viewerGeneration: 6, frame: 11, request: 4 })
      send({ type: 'viewerPlay', viewportKey: 'source', viewerGeneration: 7, frame: 20, request: 5 })
      send({ type: 'viewerPlay', viewportKey: 'source', viewerGeneration: 7, frame: 20, request: 6, rateNum: 2, rateDen: 1 })
      send({ type: 'viewerPlayReverse', viewportKey: 'source', viewerGeneration: 7, frame: 90, speed: 4, request: 7 })
      send({ type: 'viewerStop', viewportKey: 'source', viewerGeneration: 7, request: 8 })
      send({ type: 'viewerWarm', viewportKey: 'source', viewerGeneration: 7, frame: 0, end: 48, request: 9 })
      send({ type: 'viewerStartAudio', viewportKey: 'source', viewerGeneration: 7, request: 5, fromFrame: 20 })
      send({ type: 'viewerSetMonitor', viewportKey: 'source', viewerGeneration: 7, volume: 0.5, muted: true })
      send({ type: 'releaseViewer', viewportKey: 'source', viewerGeneration: 7, slot: 1, generation: 9 })
      send({ type: 'releaseViewer', viewportKey: 'source', viewerGeneration: 6, slot: 2, generation: 10 })
      send({ type: 'viewerTelemetry', id: 2, viewportKey: 'source', viewerGeneration: 7 })
      send({ type: 'viewerTelemetry', id: 3, viewportKey: 'trim-in', viewerGeneration: 7 })
      await vi.waitFor(() => expect(replyFor(3)).toBeDefined())
      expect(source.seek.mock.calls).toEqual([[10, 3]])
      expect(source.play.mock.calls).toEqual([[20, 5]])
      expect(source.playSpan.mock.calls).toEqual([[20, undefined, 2, 1, undefined, 6]])
      expect(source.playReverse.mock.calls).toEqual([[90, 4, 7]])
      expect(source.stop.mock.calls).toEqual([[8]])
      expect(source.ramPreview.mock.calls).toEqual([[0, 48, 9]])
      expect(source.startAudio.mock.calls).toEqual([[5, 20]])
      expect(source.setMonitorAudio.mock.calls).toEqual([[0.5, true]])
      expect(source.release.mock.calls).toEqual([[1, 9]])
      expect(replyFor(2)).toMatchObject({ type: 'viewerTelemetryResult', telemetry: { frame: 40, reverse: true } })
      expect(replyFor(3)).toMatchObject({ type: 'viewerTelemetryResult', telemetry: { playing: false, reverse: false } })

      send({ type: 'openViewer', id: 4, viewportKey: 'trim-in', viewerGeneration: 8, spec: { ...spec, mediaId: 'in' }, ring: 4 })
      send({ type: 'openViewer', id: 5, viewportKey: 'source', viewerGeneration: 9, spec: { ...spec, mediaId: 'next' }, ring: 4 })
      await vi.waitFor(() => expect(replyFor(5)).toBeDefined())
      expect(closed).toEqual(['source:clip'])
      expect(replyFor(5)!.closedReport).toMatchObject({ viewportKey: 'source', generation: 7, framesDelivered: 1 })
      const report = replyFor(5)!.closedReport as Record<string, unknown>
      expect(typeof report.firstFrameMs).toBe('number')
      expect(report.openMs).toBe(replyFor(1)!.openMs)
      send({ type: 'viewerSeek', viewportKey: 'source', viewerGeneration: 7, frame: 30, request: 10 })
      expect(source.seek.mock.calls).toHaveLength(1)

      send({ type: 'close', id: 6 })
      await vi.waitFor(() => expect(replyFor(6)).toBeDefined())
      expect(replyFor(6)).toMatchObject({ type: 'closed', viewerReports: [] })
      expect(closed).toEqual(['source:clip'])

      send({ type: 'diag', id: 7 })
      await vi.waitFor(() => expect(replyFor(7)).toBeDefined())
      const diag = replyFor(7)!.diag as { viewers: Array<Record<string, unknown>> }
      expect(diag.viewers.map((v) => [v.viewportKey, v.generation, v.firstFrameMs])).toEqual([
        ['trim-in', 8, null],
        ['source', 9, null],
      ])

      send({ type: 'closeViewer', id: 8, viewportKey: 'trim-in' })
      await vi.waitFor(() => expect(replyFor(8)).toBeDefined())
      expect(replyFor(8)).toMatchObject({ type: 'viewerClosed', closedReport: { viewportKey: 'trim-in', generation: 8 }, counts: { threads: 0 } })

      send({ type: 'close', id: 9, viewers: true })
      await vi.waitFor(() => expect(replyFor(9)).toBeDefined())
      expect(closed).toEqual(['source:clip', 'trim-in:in', 'source:next'])
      expect((replyFor(9)!.viewerReports as unknown[]).length).toBe(1)

      send({ type: 'openViewer', id: 10, viewportKey: 'program', viewerGeneration: 10, spec, ring: 4 })
      await vi.waitFor(() => expect(replyFor(10)).toBeDefined())
      expect(replyFor(10)).toMatchObject({ type: 'error', message: expect.stringMatching(/not a media viewer key/) })
    } finally {
      ;(process as unknown as { parentPort?: unknown }).parentPort = origParentPort
      if (origAddon === undefined) delete process.env.EDITOR_ENGINE_ADDON
      else process.env.EDITOR_ENGINE_ADDON = origAddon
    }
  })
})

describe('preload viewers bridge', () => {
  afterEach(() => {
    vi.doUnmock('electron')
  })

  it('numbers requests per key, drops stale frames per key without letting a warm raise the bar, and keeps viewer frames off attached viewports', async () => {
    type Receiver = (
      payload: { importedSharedTexture: { getVideoFrame: () => unknown; release: () => void } },
      options?: Record<string, unknown>,
    ) => Promise<void>
    let receiver: Receiver | null = null
    const sent: Array<[string, Record<string, unknown>]> = []
    const invoke = vi.fn(async (channel: string, ..._args: unknown[]) => (channel === VIEWER_INFO_CHANNEL ? null : { ok: channel }))
    vi.doMock('electron', () => ({
      contextBridge: { exposeInMainWorld: vi.fn() },
      ipcRenderer: {
        sendSync: () => ({ offlineOnly: false, disabledOptionalFeatures: [] }),
        on: vi.fn(),
        send: (channel: string, payload: Record<string, unknown>) => {
          if (channel !== LIVE_LOG_CHANNEL) sent.push([channel, payload])
        },
        invoke,
      },
      sharedTexture: {
        setSharedTextureReceiver: (fn: Receiver) => {
          receiver = fn
        },
      },
      webUtils: { getPathForFile: vi.fn(() => '') },
    }))
    vi.resetModules()
    const { exposeHostBridge } = await import('../src/preload')
    const bridge = exposeHostBridge()
    const viewers = bridge.viewers!
    const release = vi.fn()
    const deliver = (tags: Record<string, unknown>) =>
      receiver!({ importedSharedTexture: { getVideoFrame: () => ({}), release } }, tags)
    const seen: Array<[string, number, number]> = []
    viewers.subscribe('source', (f) => seen.push(['source', f.n, f.request]))
    viewers.subscribe('trim-in', (f) => seen.push(['trim-in', f.n, f.request]))
    const attached: number[] = []
    bridge.viewports!.subscribe('source', (f) => attached.push(f.n))

    viewers.seek('source', 10)
    viewers.seek('trim-in', 5)
    bridge.playback.seek(3)
    viewers.warm('source', 0, 20)
    viewers.play('source', 12, { rate: { num: 2, den: 1 } })
    viewers.playReverse('trim-in', 80, 4)
    viewers.stop('trim-in')
    viewers.setMonitor('source', 0.5, false)
    expect(sent).toEqual([
      [VIEWER_SEEK_CHANNEL, { key: 'source', frame: 10, request: 1 }],
      [VIEWER_SEEK_CHANNEL, { key: 'trim-in', frame: 5, request: 1 }],
      [SEEK_CHANNEL, { request: 1, frame: 3 }],
      [VIEWER_WARM_CHANNEL, { key: 'source', frame: 0, end: 20, request: 2 }],
      [VIEWER_PLAY_CHANNEL, { key: 'source', frame: 12, rate: { num: 2, den: 1 }, request: 3 }],
      [VIEWER_PLAY_REVERSE_CHANNEL, { key: 'trim-in', frame: 80, speed: 4, request: 2 }],
      [VIEWER_STOP_CHANNEL, { key: 'trim-in', frame: 0, request: 3 }],
      [VIEWER_SET_MONITOR_CHANNEL, { key: 'source', volume: 0.5, muted: false }],
    ])

    await deliver({ viewportKey: 'source', stream: 'viewer', n: 10, request: 1 })
    await deliver({ viewportKey: 'source', stream: 'viewer', n: 12, request: 3 })
    await deliver({ viewportKey: 'source', stream: 'viewer', n: 11, request: 1 })
    await deliver({ viewportKey: 'trim-in', stream: 'viewer', n: 80, request: 2 })
    await deliver({ viewportKey: 'trim-in', stream: 'viewer', n: 80, request: 3 })
    await deliver({ viewportKey: 'source', n: 7, request: 1 })
    await deliver({ viewportKey: 'program', stream: 'viewer', n: 1, request: 9 })
    expect(seen).toEqual([
      ['source', 12, 3],
      ['trim-in', 80, 3],
    ])
    expect(attached).toEqual([7])
    expect(release).toHaveBeenCalledTimes(7)

    viewers.seek('source', 4)
    expect(sent.at(-1)).toEqual([VIEWER_SEEK_CHANNEL, { key: 'source', frame: 4, request: 4 }])
    viewers.warm('source', 0, 10)
    await deliver({ viewportKey: 'source', stream: 'viewer', n: 4, request: 4 })
    expect(seen.at(-1)).toEqual(['source', 4, 4])

    await viewers.open('source', spec)
    await viewers.close('trim-in')
    await viewers.info('source')
    await viewers.startAudio('source', 3, 12)
    await viewers.telemetry('source')
    expect(invoke.mock.calls).toEqual([
      [VIEWER_OPEN_CHANNEL, { key: 'source', spec }],
      [VIEWER_CLOSE_CHANNEL, 'trim-in'],
      [VIEWER_INFO_CHANNEL, 'source'],
      [VIEWER_START_AUDIO_CHANNEL, 'source', 3, 12],
      [VIEWER_TELEMETRY_CHANNEL, 'source'],
    ])
  })
})

describe('viewer IPC', () => {
  it('forwards each channel to the host for viewer keys only', async () => {
    const handlers = new Map<string, (...args: unknown[]) => unknown>()
    const listeners = new Map<string, (...args: unknown[]) => void>()
    const ipcMain = {
      handle: (channel: string, fn: (...args: unknown[]) => unknown) => handlers.set(channel, fn),
      on: (channel: string, fn: (...args: unknown[]) => void) => listeners.set(channel, fn),
    }
    const host = {
      openViewer: vi.fn(async () => ({ viewportKey: 'source' })),
      closeViewer: vi.fn(async () => {}),
      viewerInfo: vi.fn(() => null),
      viewerPlay: vi.fn(),
      viewerPlayReverse: vi.fn(),
      viewerStop: vi.fn(),
      viewerSeek: vi.fn(),
      viewerWarm: vi.fn(),
      viewerStartAudio: vi.fn(),
      viewerSetMonitor: vi.fn(),
      viewerTelemetry: vi.fn(async () => ({ reverse: false })),
    }
    registerViewerIpc({ ipcMain: ipcMain as never, getHost: () => host as unknown as ViewerHost })

    await handlers.get(VIEWER_OPEN_CHANNEL)!(null, { key: 'source', spec })
    expect(host.openViewer).toHaveBeenCalledWith('source', spec)
    await expect(async () => handlers.get(VIEWER_OPEN_CHANNEL)!(null, { key: 'program', spec })).rejects.toThrow(
      /not a media viewer key/,
    )
    await handlers.get(VIEWER_CLOSE_CHANNEL)!(null, 'trim-out')
    expect(host.closeViewer).toHaveBeenCalledWith('trim-out')
    expect(await handlers.get(VIEWER_INFO_CHANNEL)!(null, 'trim-in')).toBeNull()
    listeners.get(VIEWER_PLAY_CHANNEL)!(null, { key: 'source', frame: 3, request: 4, rate: { num: 2, den: 1 } })
    listeners.get(VIEWER_PLAY_REVERSE_CHANNEL)!(null, { key: 'source', frame: 90, speed: 2, request: 5 })
    listeners.get(VIEWER_STOP_CHANNEL)!(null, { key: 'source', frame: 0, request: 6 })
    listeners.get(VIEWER_SEEK_CHANNEL)!(null, { key: 'trim-in', frame: 8, request: 1 })
    listeners.get(VIEWER_WARM_CHANNEL)!(null, { key: 'trim-in', frame: 0, end: 30, request: 2 })
    listeners.get(VIEWER_SEEK_CHANNEL)!(null, { key: 'scopes', frame: 8, request: 1 })
    listeners.get(VIEWER_SET_MONITOR_CHANNEL)!(null, { key: 'source', volume: 0.2, muted: true })
    await handlers.get(VIEWER_START_AUDIO_CHANNEL)!(null, 'source', 4, 3)
    await handlers.get(VIEWER_TELEMETRY_CHANNEL)!(null, 'source')
    expect(host.viewerPlay).toHaveBeenCalledWith('source', 3, { end: undefined, rate: { num: 2, den: 1 }, loopFrom: undefined }, 4)
    expect(host.viewerPlayReverse).toHaveBeenCalledWith('source', 90, 2, 5)
    expect(host.viewerStop).toHaveBeenCalledWith('source', 6)
    expect(host.viewerSeek.mock.calls).toEqual([['trim-in', 8, 1]])
    expect(host.viewerWarm).toHaveBeenCalledWith('trim-in', 0, 30, 2)
    expect(host.viewerSetMonitor).toHaveBeenCalledWith('source', 0.2, true)
    expect(host.viewerStartAudio).toHaveBeenCalledWith('source', 4, 3)
    expect(host.viewerTelemetry).toHaveBeenCalledWith('source')
  })
})

describe('viewers and the renderer', () => {
  it('closes every viewer when the main frame reloads or navigates, or the renderer crashes, and not on in-page moves', async () => {
    const webContents = new EventEmitter()
    const host = { closeAllViewers: vi.fn(async () => {}) }
    const errors: string[] = []
    closeViewersWithRenderer({ webContents: webContents as never, getHost: () => host, onError: (m) => errors.push(m) })
    webContents.emit('did-start-navigation', { isMainFrame: true, isSameDocument: true })
    webContents.emit('did-start-navigation', { isMainFrame: false, isSameDocument: false })
    expect(host.closeAllViewers).not.toHaveBeenCalled()
    webContents.emit('did-start-navigation', { isMainFrame: true, isSameDocument: false })
    expect(host.closeAllViewers).toHaveBeenCalledTimes(1)
    webContents.emit('render-process-gone', {}, { reason: 'crashed', exitCode: 1 })
    expect(host.closeAllViewers).toHaveBeenCalledTimes(2)
    host.closeAllViewers.mockRejectedValueOnce(new Error('worker gone'))
    webContents.emit('did-start-navigation', { isMainFrame: true, isSameDocument: false })
    await vi.waitFor(() => expect(errors).toEqual(['worker gone']))
  })
})

