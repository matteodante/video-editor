import { EventEmitter } from 'node:events'
import * as fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  CLOUD_AUTH_REQUEST_CHANNEL,
  CLOUD_AUTH_SET_TOKEN_CHANNEL,
  CLOUD_AUTH_SIGN_OUT_CHANNEL,
  CLOUD_AUTH_STATUS_CHANNEL,
  SHELL_OPEN_EXTERNAL_CHANNEL,
  LIVE_LOG_CHANNEL,
  MEDIA_PROXY_DELETE_CHANNEL,
  MEDIA_PROXY_HAS_CHANNEL,
  MEDIA_RENDER_PROJECT_FRAME_CHANNEL,
  PLAY_CHANNEL,
  PLAY_REVERSE_CHANNEL,
  SESSION_APPLY_COMMAND_CHANNEL,
  SESSION_CHECK_JOURNAL_CHANNEL,
  SESSION_DELTA_EVENT_CHANNEL,
  SESSION_UNDO_CHANNEL,
  STOP_CHANNEL,
  VIEWPORT_ATTACH_CHANNEL,
} from '../src/channels'
import {
  assertWorkspaceSessionPath,
  isPathInside,
  resolveRelativeInside,
  retryOnBusy,
  sameFsPath,
  WorkspaceFs,
} from '../src/workspace-fs'
import {
  createAppProtocolHandler,
  registerMediaIpc,
  registerShellAndCloudAuthIpc,
  registerWorkspaceIpc,
} from '../src/workspace-ipc'
import { handlePlaybackMessage } from '../src/engine-worker-playback'
import { handleSessionMessage } from '../src/engine-worker-session'
import type { NativePlayback, WorkerContext } from '../src/engine-worker-types'

const tempDirs: string[] = []

async function makeTempDir(prefix: string): Promise<string> {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), prefix))
  tempDirs.push(dir)
  return dir
}

afterEach(async () => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop()!
    await fs.rm(dir, { recursive: true, force: true }).catch(() => {})
  }
})

describe('workspace-fs Windows path handling, serialization, and busy retries', () => {
  it('handles Windows drive-root (D:\\) and POSIX (/) inside checks without trailing separator bugs', () => {
    expect(isPathInside('D:\\', 'D:\\projects\\a.json', path.win32, true)).toBe(true)
    expect(isPathInside('D:\\', 'D:\\index.html', path.win32, false)).toBe(true)
    expect(isPathInside('D:\\', 'D:\\', path.win32, false)).toBe(false)
    expect(isPathInside('D:\\', 'E:\\other.json', path.win32, true)).toBe(false)
    expect(isPathInside('/', '/app/index.html', path.posix, false)).toBe(true)

    expect(resolveRelativeInside('D:\\', 'projects\\a.json', path.win32)).toBe('D:\\projects\\a.json')
    expect(resolveRelativeInside('D:\\', '..file.txt', path.win32)).toBe('D:\\..file.txt')
    expect(() => resolveRelativeInside('D:\\', '/', path.win32)).toThrow(/cannot be absolute/)
    expect(() => resolveRelativeInside('D:\\', '\\', path.win32)).toThrow(/cannot be absolute/)
    expect(() => resolveRelativeInside('D:\\', 'D:\\foo', path.win32)).toThrow(/cannot be absolute/)
    expect(() => resolveRelativeInside('D:\\ws', '..\\escape', path.win32)).toThrow(/escapes workspace root/)
  })

  it('compares paths case-insensitively on win32 in sameFsPath and serializes concurrent writes', async () => {
    expect(sameFsPath('D:\\Projects\\Demo', 'd:\\projects\\demo', true)).toBe(true)
    expect(sameFsPath('/Users/Ann', '/users/ann', false)).toBe(false)

    const root = await makeTempDir('wfs-serial-')
    const userDataDir = path.join(root, 'user')
    const cacheDir = path.join(root, 'cache')
    const wsDir = path.join(root, 'ws')
    await fs.mkdir(wsDir, { recursive: true })

    const wfs = new WorkspaceFs({ userDataDir, cacheDir, scheme: 'editor', defaultWorkspace: wsDir })
    await wfs.ensureInitialized()

    await Promise.all(
      Array.from({ length: 12 }, (_, idx) =>
        wfs.writeText('projects/p1/project.json', JSON.stringify({ rev: idx + 1 }), {
          backupDir: 'projects/p1/backups',
          maxBackups: 5,
        }),
      ),
    )

    const finalText = await wfs.readText('projects/p1/project.json')
    expect(JSON.parse(finalText)).toEqual({ rev: 12 })
    const backups = await wfs.list('projects/p1/backups')
    expect(backups.length).toBe(5)
  })

  it('performs checked project.json writes atomically, rejects revision mismatches without clobbering, and delegates to lockedProjectWriter', async () => {
    const root = await makeTempDir('wfs-checked-')
    const userDataDir = path.join(root, 'user')
    const cacheDir = path.join(root, 'cache')
    const wsDir = path.join(root, 'ws')
    await fs.mkdir(wsDir, { recursive: true })

    const wfs = new WorkspaceFs({ userDataDir, cacheDir, scheme: 'editor', defaultWorkspace: wsDir })
    await wfs.ensureInitialized()

    await wfs.writeText(
      'projects/p1/project.json',
      JSON.stringify({ id: 'p1', revision: 2, name: 'External Rev 2' }),
    )

    await expect(
      wfs.writeProjectJsonChecked(
        'projects/p1/project.json',
        JSON.stringify({ id: 'p1', revision: 1, name: 'Stale Local' }),
        { expectedBaseRevision: 1, backupDir: 'projects/p1/backups', maxBackups: 5 },
      ),
    ).rejects.toThrow(/revision conflict: expected 1, found 2/)

    expect(JSON.parse(await wfs.readText('projects/p1/project.json'))).toEqual({
      id: 'p1',
      revision: 2,
      name: 'External Rev 2',
    })
    expect(await wfs.list('projects/p1/backups')).toEqual([])

    await wfs.writeProjectJsonChecked(
      'projects/p1/project.json',
      JSON.stringify({ id: 'p1', revision: 3, name: 'Confirmed Rev 3' }),
      { expectedBaseRevision: 2, backupDir: 'projects/p1/backups', maxBackups: 5 },
    )
    expect(JSON.parse(await wfs.readText('projects/p1/project.json'))).toEqual({
      id: 'p1',
      revision: 3,
      name: 'Confirmed Rev 3',
    })
    expect((await wfs.list('projects/p1/backups')).length).toBe(1)

    const lockedCalls: Array<{ absPath: string; expected?: number }> = []
    await wfs.writeProjectJsonChecked(
      'projects/p1/project.json',
      JSON.stringify({ id: 'p1', revision: 4, name: 'Locked Rev 4' }),
      { expectedBaseRevision: 3, backupDir: 'projects/p1/backups', maxBackups: 5 },
      async (absPath, projectJson, expectedBaseRevision) => {
        lockedCalls.push({ absPath, expected: expectedBaseRevision })
        await fs.writeFile(absPath, projectJson, 'utf8')
        return 4
      },
    )
    expect(lockedCalls).toEqual([
      { absPath: path.join(wsDir, 'projects', 'p1', 'project.json'), expected: 3 },
    ])
    expect(JSON.parse(await wfs.readText('projects/p1/project.json'))).toEqual({
      id: 'p1',
      revision: 4,
      name: 'Locked Rev 4',
    })
  })

  it('retries EBUSY/EPERM errors in retryOnBusy', async () => {
    let attempts = 0
    const result = await retryOnBusy(async () => {
      attempts += 1
      if (attempts < 3) {
        const err = new Error('busy') as NodeJS.ErrnoException
        err.code = attempts === 1 ? 'EBUSY' : 'EPERM'
        throw err
      }
      return 'ok'
    })
    expect(result).toBe('ok')
    expect(attempts).toBe(3)
  })

  it('preserves user-selected workspace across restarts even when defaultWorkspace is provided', async () => {
    const root = await makeTempDir('wfs-persist-')
    const userDataDir = path.join(root, 'user')
    const cacheDir = path.join(root, 'cache')
    const defaultWs = path.join(root, 'default-ws')
    const customWs = path.join(root, 'custom-ws')
    await fs.mkdir(defaultWs, { recursive: true })
    await fs.mkdir(customWs, { recursive: true })

    const first = new WorkspaceFs({ userDataDir, cacheDir, scheme: 'editor', defaultWorkspace: defaultWs })
    await first.selectDirectory(customWs)

    const restarted = new WorkspaceFs({ userDataDir, cacheDir, scheme: 'editor', defaultWorkspace: defaultWs })
    const state = await restarted.getState()
    expect(state.activePath).toBe(path.resolve(customWs))
    expect(state.recentPaths).toContain(path.resolve(customWs))
  })
})

describe('workspace-ipc media and protocol handlers', () => {
  it('checks proxy size > 0 in hasProxy, cancels before deleteProxy, and wires renderProjectFrame', async () => {
    const root = await makeTempDir('wipc-')
    const userDataDir = path.join(root, 'user')
    const cacheDir = path.join(root, 'cache')
    const wsDir = path.join(root, 'ws')
    await fs.mkdir(path.join(cacheDir, 'proxies'), { recursive: true })
    await fs.mkdir(wsDir, { recursive: true })

    const wfs = new WorkspaceFs({ userDataDir, cacheDir, scheme: 'editor', defaultWorkspace: wsDir })
    await wfs.ensureInitialized()

    const handlers = new Map<string, (...args: unknown[]) => unknown>()
    const ipcMain = {
      handle: (channel: string, fn: (...args: unknown[]) => unknown) => {
        handlers.set(channel, fn)
      },
    }
    const callLog: string[] = []
    const fakeHost = {
      cancelProxy: vi.fn(async (mediaId: string) => {
        callLog.push(`cancel:${mediaId}`)
      }),
      renderProjectFrame: vi.fn(async (projectJson: string, frame: number) => {
        callLog.push(`render:${frame}:${projectJson.length}`)
        return 'data:image/png;base64,AAAA'
      }),
    }

    registerMediaIpc({
      ipcMain: ipcMain as never,
      workspaceFs: wfs,
      getHost: () => fakeHost as never,
    })

    const emptyProxy = path.join(cacheDir, 'proxies', 'clip1.mp4')
    await fs.writeFile(emptyProxy, Buffer.alloc(0))
    const hasProxy = handlers.get(MEDIA_PROXY_HAS_CHANNEL)!
    expect(await hasProxy(null, 'clip1')).toBeNull()

    await fs.writeFile(emptyProxy, Buffer.from('mp4bytes'))
    expect(await hasProxy(null, 'clip1')).toBe(emptyProxy)

    const deleteProxy = handlers.get(MEDIA_PROXY_DELETE_CHANNEL)!
    await deleteProxy(null, 'clip1')
    expect(fakeHost.cancelProxy).toHaveBeenCalledWith('clip1')
    expect(await hasProxy(null, 'clip1')).toBeNull()

    const renderFrame = handlers.get(MEDIA_RENDER_PROJECT_FRAME_CHANNEL)!
    const uri = await renderFrame(null, '{"timeline":{}}', 5, { m1: '/tmp/a.mp4' })
    expect(uri).toBe('data:image/png;base64,AAAA')
    expect(callLog).toContain('cancel:clip1')
    expect(callLog).toContain('render:5:15')
  })

  it('serves UI assets safely via createAppProtocolHandler and blocks traversal', async () => {
    const root = await makeTempDir('proto-')
    const uiDir = path.join(root, 'ui')
    await fs.mkdir(uiDir, { recursive: true })
    await fs.writeFile(path.join(uiDir, 'index.html'), '<html>ok</html>', 'utf8')
    await fs.writeFile(path.join(root, 'secret.txt'), 'nope', 'utf8')

    const wfs = new WorkspaceFs({
      userDataDir: path.join(root, 'user'),
      cacheDir: path.join(root, 'cache'),
      scheme: 'editor',
      defaultWorkspace: root,
    })
    const handler = createAppProtocolHandler({ uiDir, workspaceFs: wfs })
    const okResp = handler(new Request('editor://app/'))
    expect(okResp.status).toBe(200)

    const escapeResp = handler(new Request('editor://app/../secret.txt'))
    expect(escapeResp.status).toBe(404)
  })

  it('syncs preload watchProject cache on unwatchAll across workspace switches so re-watching the same projectId works in the new workspace', async () => {
    const root = await makeTempDir('wipc-watch-switch-')
    const userDataDir = path.join(root, 'user')
    const cacheDir = path.join(root, 'cache')
    const ws1 = path.join(root, 'ws1')
    const ws2 = path.join(root, 'ws2')
    const ws1ProjectDir = path.join(ws1, 'projects', 'proj-same')
    const ws2ProjectDir = path.join(ws2, 'projects', 'proj-same')
    await fs.mkdir(ws1ProjectDir, { recursive: true })
    await fs.mkdir(ws2ProjectDir, { recursive: true })
    const ws1Json = path.join(ws1ProjectDir, 'project.json')
    const ws2Json = path.join(ws2ProjectDir, 'project.json')
    await fs.writeFile(ws1Json, JSON.stringify({ id: 'proj-same', revision: 1 }), 'utf8')
    await fs.writeFile(ws2Json, JSON.stringify({ id: 'proj-same', revision: 1 }), 'utf8')

    const wfs = new WorkspaceFs({ userDataDir, cacheDir, scheme: 'editor', defaultWorkspace: ws1 })
    await wfs.ensureInitialized()

    const handlers = new Map<string, (event: unknown, ...args: unknown[]) => unknown>()
    const rendererListeners = new Map<string, Set<(...args: unknown[]) => void>>()
    const sender = Object.assign(new EventEmitter(), {
      id: 77,
      isDestroyed: () => false,
      send: (channel: string, ...args: unknown[]) => {
        for (const cb of rendererListeners.get(channel) ?? []) {
          cb({}, ...args)
        }
      },
    })
    const ipcMain = {
      handle: (channel: string, fn: (event: unknown, ...args: unknown[]) => unknown) => {
        handlers.set(channel, fn)
      },
    }
    const workspaceIpc = registerWorkspaceIpc({
      ipcMain: ipcMain as never,
      dialog: { showOpenDialog: vi.fn(), showSaveDialog: vi.fn() } as never,
      workspaceFs: wfs,
      getWindow: () => null,
    })

    vi.doMock('electron', () => ({
      contextBridge: { exposeInMainWorld: vi.fn() },
      ipcRenderer: {
        sendSync: () => ({ offlineOnly: false, disabledOptionalFeatures: [] }),
        on: (channel: string, cb: (...args: unknown[]) => void) => {
          const set = rendererListeners.get(channel) ?? new Set()
          set.add(cb)
          rendererListeners.set(channel, set)
        },
        send: vi.fn(),
        invoke: async (channel: string, ...args: unknown[]) => {
          const handler = handlers.get(channel)
          if (!handler) throw new Error(`Unhandled IPC channel: ${channel}`)
          return await handler({ sender }, ...args)
        },
      },
      sharedTexture: { setSharedTextureReceiver: vi.fn() },
      webUtils: { getPathForFile: vi.fn(() => '') },
    }))

    try {
      vi.resetModules()
      const { exposeHostBridge } = await import('../src/preload')
      const bridge = exposeHostBridge()

      const ws1Events: string[] = []
      const unsubWs1 = bridge.workspace.watchProject!('proj-same', (ev) => {
        ws1Events.push(ev.projectId)
      })
      await new Promise((resolve) => setTimeout(resolve, 100))

      await fs.writeFile(ws1Json, JSON.stringify({ id: 'proj-same', revision: 2 }), 'utf8')
      await vi.waitFor(() => expect(ws1Events).toEqual(['proj-same']), { timeout: 3000 })

      await bridge.workspace.selectDirectory(ws2)

      const ws2Events: string[] = []
      const unsubWs2 = bridge.workspace.watchProject!('proj-same', (ev) => {
        ws2Events.push(ev.projectId)
      })
      await new Promise((resolve) => setTimeout(resolve, 100))

      unsubWs1()

      await fs.writeFile(ws2Json, JSON.stringify({ id: 'proj-same', revision: 2 }), 'utf8')
      await vi.waitFor(() => expect(ws2Events).toEqual(['proj-same']), { timeout: 3000 })
      expect(ws1Events).toEqual(['proj-same'])

      await fs.writeFile(ws1Json, JSON.stringify({ id: 'proj-same', revision: 3 }), 'utf8')
      await new Promise((resolve) => setTimeout(resolve, 350))
      expect(ws1Events).toEqual(['proj-same'])
      expect(ws2Events).toEqual(['proj-same'])

      await bridge.workspace.forgetDirectory(ws1)
      await fs.writeFile(ws2Json, JSON.stringify({ id: 'proj-same', revision: 3 }), 'utf8')
      await vi.waitFor(() => expect(ws2Events).toEqual(['proj-same', 'proj-same']), {
        timeout: 3000,
      })

      await bridge.workspace.forgetDirectory(ws2)
      await fs.writeFile(ws2Json, JSON.stringify({ id: 'proj-same', revision: 4 }), 'utf8')
      await new Promise((resolve) => setTimeout(resolve, 350))
      expect(ws2Events).toEqual(['proj-same', 'proj-same'])

      unsubWs2()

      await bridge.workspace.selectDirectory(ws2)
      const retryEvents: string[] = []
      const unsubMissing = bridge.workspace.watchProject!('proj-late', (ev) => {
        retryEvents.push(ev.projectId)
      })
      await new Promise((resolve) => setTimeout(resolve, 100))

      const lateDir = path.join(ws2, 'projects', 'proj-late')
      await fs.mkdir(lateDir, { recursive: true })
      const lateJson = path.join(lateDir, 'project.json')
      await fs.writeFile(lateJson, JSON.stringify({ id: 'proj-late', revision: 1 }), 'utf8')

      const unsubLate = bridge.workspace.watchProject!('proj-late', (ev) => {
        retryEvents.push(`late:${ev.projectId}`)
      })
      await new Promise((resolve) => setTimeout(resolve, 100))
      await fs.writeFile(lateJson, JSON.stringify({ id: 'proj-late', revision: 2 }), 'utf8')
      await vi.waitFor(() => expect(retryEvents).toContain('late:proj-late'), { timeout: 3000 })

      unsubMissing()
      unsubLate()
    } finally {
      workspaceIpc.dispose()
      vi.doUnmock('electron')
    }
  })
})

describe('program reverse shuttle', () => {
  const programPlayback = (withReverse: boolean) => ({
    info: {
      frames: 120,
      width: 640,
      height: 360,
      rateNum: 30,
      rateDen: 1,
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
    totalReseeks: 0,
    gpuAllocatedMb: 0,
    connect: vi.fn(),
    connectScopes: vi.fn(),
    documentSnapshot: vi.fn(),
    cacheStatus: () => ({
      cachedRanges: [],
      cachedFrames: 0,
      budgetBytes: 0,
      usedBytes: 0,
      active: false,
      state: 'idle',
      currentFrame: null,
      rangeStart: 0,
      rangeEnd: 0,
      totalFrames: 120,
      version: 0,
    }),
    play: vi.fn(),
    stop: vi.fn(),
    seek: vi.fn(),
    close: vi.fn(),
    ...(withReverse ? { playReverse: vi.fn() } : {}),
  })

  it('engine-worker plays the program in reverse on its native playback, and reports a closed engine or an addon without it', async () => {
    const port = new EventEmitter() as EventEmitter & { postMessage: ReturnType<typeof vi.fn> }
    port.postMessage = vi.fn()
    const origParentPort = (process as unknown as { parentPort?: unknown }).parentPort
    const origAddon = process.env.EDITOR_ENGINE_ADDON
    const opened: Array<ReturnType<typeof programPlayback>> = []
    let nextWithReverse = true
    const mockAddon = {
      openProject: vi.fn(() => {
        const p = programPlayback(nextWithReverse)
        opened.push(p)
        return p
      }),
      engineCounts: () => ({ threads: 0, decoders: 0, leases: 0 }),
    }
    vi.doMock('node:module', () => ({ createRequire: () => () => mockAddon }))
    const send = (data: Record<string, unknown>) => port.emit('message', { data })
    const open = (id: number) =>
      send({ type: 'open', id, project: '{}', revision: 1, media: {}, ring: 4, playerWidth: 640, playerHeight: 360, devicePixelRatio: 1 })
    const posted = () => port.postMessage.mock.calls.map((c) => c[0] as Record<string, unknown>)
    try {
      ;(process as unknown as { parentPort: unknown }).parentPort = port
      process.env.EDITOR_ENGINE_ADDON = '/mock/addon.node'
      vi.resetModules()
      await import('../src/engine-worker')

      send({ type: 'playReverse', frame: 30, speed: 1, request: 1 })
      expect(posted()).toContainEqual({ type: 'commandError', what: 'playReverse', message: 'playReverse: the engine is not open' })

      open(1)
      await vi.waitFor(() => expect(posted()).toContainEqual(expect.objectContaining({ type: 'opened', id: 1 })))
      send({ type: 'playReverse', frame: 90, speed: 4, request: 7 })
      expect(opened[0]!.playReverse!.mock.calls).toEqual([[90, 4, 7]])

      nextWithReverse = false
      open(2)
      await vi.waitFor(() => expect(posted()).toContainEqual(expect.objectContaining({ type: 'opened', id: 2 })))
      send({ type: 'playReverse', frame: 60, speed: 2, request: 8 })
      expect(posted()).toContainEqual({
        type: 'commandError',
        what: 'playReverse',
        message: 'playReverse is not supported by this native addon',
      })

      send({ type: 'close', id: 3 })
      await vi.waitFor(() => expect(posted()).toContainEqual(expect.objectContaining({ type: 'closed', id: 3 })))
    } finally {
      ;(process as unknown as { parentPort?: unknown }).parentPort = origParentPort
      if (origAddon === undefined) delete process.env.EDITOR_ENGINE_ADDON
      else process.env.EDITOR_ENGINE_ADDON = origAddon
      vi.doUnmock('node:module')
    }
  })

  it('preload numbers playback.playReverse like play and seek, so frames from the request before are dropped', async () => {
    type Receiver = (
      payload: { importedSharedTexture: { getVideoFrame: () => unknown; release: () => void } },
      options?: Record<string, unknown>,
    ) => Promise<void>
    let receiver: Receiver | null = null
    const sent: Array<[string, Record<string, unknown>]> = []
    vi.doMock('electron', () => ({
      contextBridge: { exposeInMainWorld: vi.fn() },
      ipcRenderer: {
        sendSync: () => ({ offlineOnly: false, disabledOptionalFeatures: [] }),
        on: vi.fn(),
        send: (channel: string, payload: Record<string, unknown>) => {
          if (channel !== LIVE_LOG_CHANNEL) sent.push([channel, payload])
        },
        invoke: vi.fn(),
      },
      sharedTexture: {
        setSharedTextureReceiver: (fn: Receiver) => {
          receiver = fn
        },
      },
      webUtils: { getPathForFile: vi.fn(() => '') },
    }))
    try {
      vi.resetModules()
      const { exposeHostBridge } = await import('../src/preload')
      const bridge = exposeHostBridge()
      const seen: Array<[number, number]> = []
      bridge.frames.subscribe((f) => seen.push([f.n, f.request]))

      const deliver = (n: number, request: number) =>
        receiver!({ importedSharedTexture: { getVideoFrame: () => ({}), release: vi.fn() } }, { viewportKey: 'program', n, request })
      bridge.playback.play(10)
      bridge.playback.playReverse!(40, 2)
      await deliver(12, 1)
      await deliver(40, 2)
      bridge.playback.playReverse!(39, 4)
      await deliver(38, 2)
      await deliver(39, 3)
      bridge.playback.stop()
      await deliver(37, 3)
      expect(sent).toEqual([
        [PLAY_CHANNEL, { request: 1, frame: 10 }],
        [PLAY_REVERSE_CHANNEL, { request: 2, frame: 40, speed: 2 }],
        [PLAY_REVERSE_CHANNEL, { request: 3, frame: 39, speed: 4 }],
        [STOP_CHANNEL, { request: 4, frame: 0 }],
      ])
      expect(seen).toEqual([
        [40, 2],
        [39, 3],
      ])
    } finally {
      vi.doUnmock('electron')
    }
  })
})

describe('engine-worker renderProjectFrame & preload', () => {
  it('renders a frame to a temp PNG, returns base64 data URI, and cleans up temp dir even on failure', async () => {
    const port = new EventEmitter() as EventEmitter & { postMessage: ReturnType<typeof vi.fn> }
    port.postMessage = vi.fn()
    const origParentPort = (process as unknown as { parentPort?: unknown }).parentPort
    const origAddon = process.env.EDITOR_ENGINE_ADDON

    const createdDirs: string[] = []
    let shouldFailRender = false
    const mockAddon = {
      renderProjectFrame: vi.fn(async (_json: string, _frame: number, outPath: string) => {
        createdDirs.push(path.dirname(outPath))
        if (shouldFailRender) throw new Error('render boom')
        const fsSync = require('node:fs')
        fsSync.writeFileSync(outPath, Buffer.from([0x89, 0x50, 0x4e, 0x47]))
        return { path: outPath, width: 100, height: 100, layers: 1 }
      }),
    }

    vi.doMock('node:module', () => ({
      createRequire: () => () => mockAddon,
    }))

    try {
      ;(process as unknown as { parentPort: unknown }).parentPort = port
      process.env.EDITOR_ENGINE_ADDON = '/mock/addon.node'
      vi.resetModules()
      await import('../src/engine-worker')

      port.emit('message', {
        data: {
          type: 'renderProjectFrame',
          id: 42,
          projectJson: '{"timeline":{}}',
          frame: 7,
          mediaFiles: { m1: '/tmp/a.mp4' },
        },
      })
      await vi.waitFor(
        async () => {
          expect(port.postMessage).toHaveBeenCalledWith({
            type: 'renderProjectFrameResult',
            id: 42,
            dataUri: `data:image/png;base64,${Buffer.from([0x89, 0x50, 0x4e, 0x47]).toString('base64')}`,
          })
          await expect(fs.stat(createdDirs[0]!)).rejects.toThrow()
        },
        { timeout: 5000 },
      )

      shouldFailRender = true
      port.emit('message', {
        data: {
          type: 'renderProjectFrame',
          id: 43,
          projectJson: '{"timeline":{}}',
          frame: 8,
        },
      })
      await vi.waitFor(
        async () => {
          expect(port.postMessage).toHaveBeenCalledWith({
            type: 'error',
            id: 43,
            message: 'render boom',
          })
          await expect(fs.stat(createdDirs[1]!)).rejects.toThrow()
        },
        { timeout: 5000 },
      )

      const closeSpy = vi.fn()
      ;(mockAddon as Record<string, unknown>).openProject = vi.fn(() => ({
        documentSnapshot: () => {
          throw new Error('bad snapshot')
        },
        close: closeSpy,
      }))
      port.emit('message', {
        data: {
          type: 'open',
          id: 44,
          project: '{}',
          revision: 1,
          media: {},
          ring: 4,
          playerWidth: 320,
          playerHeight: 180,
          devicePixelRatio: 1,
        },
      })
      await vi.waitFor(
        () => {
          expect(closeSpy).toHaveBeenCalledTimes(1)
          expect(port.postMessage).toHaveBeenCalledWith({
            type: 'error',
            id: 44,
            message: 'bad snapshot',
          })
        },
        { timeout: 5000 },
      )
    } finally {
      ;(process as unknown as { parentPort?: unknown }).parentPort = origParentPort
      if (origAddon === undefined) delete process.env.EDITOR_ENGINE_ADDON
      else process.env.EDITOR_ENGINE_ADDON = origAddon
      vi.doUnmock('node:module')
    }
  })

  it('wires preload media.renderProjectFrame to MEDIA_RENDER_PROJECT_FRAME_CHANNEL', async () => {
    const invoke = vi.fn(async () => 'data:image/png;base64,BBBB')
    const exposeInMainWorld = vi.fn()
    vi.doMock('electron', () => ({
      contextBridge: { exposeInMainWorld },
      ipcRenderer: {
        sendSync: () => ({ offlineOnly: false, disabledOptionalFeatures: [] }),
        on: vi.fn(),
        send: vi.fn(),
        invoke,
      },
      sharedTexture: { setSharedTextureReceiver: vi.fn() },
      webUtils: { getPathForFile: vi.fn(() => '') },
    }))
    try {
      vi.resetModules()
      const { exposeHostBridge } = await import('../src/preload')
      const bridge = exposeHostBridge()
      expect(exposeInMainWorld).toHaveBeenCalledWith('editorHost', bridge)
      const result = await bridge.media?.renderProjectFrame?.('{"timeline":{}}', 9, {
        m1: '/tmp/a.mp4',
      })
      expect(result).toBe('data:image/png;base64,BBBB')
      expect(invoke).toHaveBeenCalledWith(
        MEDIA_RENDER_PROJECT_FRAME_CHANNEL,
        '{"timeline":{}}',
        9,
        { m1: '/tmp/a.mp4' },
      )
      await bridge.media?.renderProjectFrame?.('{"timeline":{}}', 9, { m1: '/tmp/a.mp4' }, {
        width: 320,
        height: 180,
      })
      expect(invoke).toHaveBeenCalledWith(
        MEDIA_RENDER_PROJECT_FRAME_CHANNEL,
        '{"timeline":{}}',
        9,
        { m1: '/tmp/a.mp4' },
        { width: 320, height: 180 },
      )
    } finally {
      vi.doUnmock('electron')
    }
  })

  it('blocks external links, cloud fetch and sign-out even with a configured cloud origin offline', async () => {
    const handlers = new Map<string, (...args: unknown[]) => unknown>()
    const network = vi.fn(async () => { throw new Error('unexpected request') })
    const openExternal = vi.fn(async () => {})
    registerShellAndCloudAuthIpc({
      ipcMain: { handle: (ch: string, fn: (...args: unknown[]) => unknown) => handlers.set(ch, fn) } as unknown as Parameters<typeof registerShellAndCloudAuthIpc>[0]['ipcMain'],
      shell: { openExternal },
      safeStorage: { isEncryptionAvailable: () => false, encryptString: vi.fn(), decryptString: vi.fn() },
      userDataDir: await makeTempDir('offline-'),
      offlineOnly: true, cloudOrigin: 'https://cloud.example.org', fetch: network,
    })
    await expect(handlers.get(CLOUD_AUTH_REQUEST_CHANNEL)!(null, '/v1/balance')).rejects.toThrow('cloudOrigin')
    await expect(handlers.get(SHELL_OPEN_EXTERNAL_CHANNEL)!(null, 'https://example.org')).rejects.toThrow('Offline')
    await handlers.get(CLOUD_AUTH_SIGN_OUT_CHANNEL)!(null)
    expect(network).not.toHaveBeenCalled()
    expect(openExternal).not.toHaveBeenCalled()
  })

  it('hardens cloudAuth IPC against non-relative URLs, basic_text, keychain prompts on status, and signed-out/sign-out flows', async () => {
    const userDataDir = await makeTempDir('cloud-auth-ipc-')
    const handlers = new Map<string, (...args: unknown[]) => unknown>()
    const ipcMain = {
      handle: (ch: string, fn: (...args: unknown[]) => unknown) => {
        handlers.set(ch, fn)
      },
    }
    const decryptSpy = vi.fn((buf: Buffer) => buf.toString('utf8'))
    const encryptSpy = vi.fn((text: string) => Buffer.from(text, 'utf8'))
    const fetchMock = vi.fn(async (url: string | URL | Request, init?: RequestInit) => {
      const target = String(url)
      if (target.endsWith('/api/auth/device/token')) {
        return new Response(JSON.stringify({ access_token: 'secret-tok-1', email: 'a@b.test' }), {
          status: 200,
          headers: { 'content-type': 'application/json', 'set-cookie': 'sess=leak; HttpOnly' },
        })
      }
      if (target.endsWith('/api/auth/sign-out')) {
        return new Response('{}', { status: 200, headers: { 'set-cookie': 'sess=; Max-Age=0' } })
      }
      if (target.endsWith('/v1/balance')) {
        return new Response(
          JSON.stringify({ auth: new Headers(init?.headers).get('authorization') }),
          { status: 200, headers: { 'content-type': 'application/json' } },
        )
      }
      return new Response('{}', { status: 404 })
    })

    await fs.writeFile(
      path.join(userDataDir, 'cloud-auth.bin'),
      JSON.stringify({ token: 'disk-tok', email: 'disk@b.test' }),
      { mode: 0o600 },
    )

    registerShellAndCloudAuthIpc({
      ipcMain: ipcMain as unknown as Parameters<typeof registerShellAndCloudAuthIpc>[0]['ipcMain'],
      shell: { openExternal: vi.fn(async () => {}) },
      safeStorage: {
        isEncryptionAvailable: () => true,
        encryptString: encryptSpy,
        decryptString: decryptSpy,
        getSelectedStorageBackend: () => 'kwallet5',
      },
      userDataDir,
      cloudOrigin: 'https://cloud.example.com',
      cloudForwardedHeaders: ['x-test-contract'],
      fetch: fetchMock as unknown as typeof fetch,
    })

    const call = (ch: string, ...args: unknown[]) => handlers.get(ch)!(null, ...args)

    expect(await call(CLOUD_AUTH_STATUS_CHANNEL)).toEqual({ signedIn: true })
    expect(decryptSpy).not.toHaveBeenCalled()

    await expect(call(CLOUD_AUTH_REQUEST_CHANNEL, 'https://evil.test/v1/balance')).rejects.toThrow(
      /non-relative/,
    )
    await expect(call(CLOUD_AUTH_REQUEST_CHANNEL, '//evil.test/v1/balance')).rejects.toThrow(
      /non-relative/,
    )
    await expect(call(CLOUD_AUTH_REQUEST_CHANNEL, '/admin/secret')).rejects.toThrow(
      /disallowed cloud route/,
    )
    await expect(call(CLOUD_AUTH_REQUEST_CHANNEL, '/v1/%2e%2e/admin/secret')).rejects.toThrow(
      /encoded path characters/,
    )
    await expect(call(CLOUD_AUTH_SET_TOKEN_CHANNEL, 'injected')).rejects.toThrow(
      /managed exclusively/,
    )

    await call(CLOUD_AUTH_SIGN_OUT_CHANNEL)
    expect(decryptSpy).toHaveBeenCalledTimes(1)
    expect(fetchMock).toHaveBeenCalledWith(
      'https://cloud.example.com/api/auth/sign-out',
      expect.objectContaining({ method: 'POST' }),
    )
    expect(await call(CLOUD_AUTH_STATUS_CHANNEL)).toEqual({ signedIn: false })

    const unauthRes = (await call(CLOUD_AUTH_REQUEST_CHANNEL, '/v1/balance')) as {
      status: number
      body: string
    }
    expect(unauthRes.status).toBe(401)
    expect(JSON.parse(unauthRes.body).error).toBe('unauthorized')

    const tokenRes = (await call(CLOUD_AUTH_REQUEST_CHANNEL, '/api/auth/device/token', {
      method: 'POST',
      body: '{}',
    })) as { status: number; headers: Record<string, string>; body: string }
    expect(JSON.parse(tokenRes.body).access_token).toBe('held-by-the-desktop-app')
    expect(tokenRes.headers['set-cookie']).toBeUndefined()
    const stat = await fs.stat(path.join(userDataDir, 'cloud-auth.bin'))
    if (process.platform !== 'win32') expect(stat.mode & 0o777).toBe(0o600)

    const relaySignOut = (await call(CLOUD_AUTH_REQUEST_CHANNEL, '/api/auth/sign-out', {
      method: 'POST',
      body: '{}',
    })) as { status: number; headers: Record<string, string> }
    expect(relaySignOut.status).toBe(200)
    expect(relaySignOut.headers['set-cookie']).toBeUndefined()
    expect(await call(CLOUD_AUTH_STATUS_CHANNEL)).toEqual({ signedIn: false })

    const basicDir = await makeTempDir('cloud-auth-basic-')
    const handlersBasic = new Map<string, (...args: unknown[]) => unknown>()
    registerShellAndCloudAuthIpc({
      ipcMain: {
        handle: (ch: string, fn: (...args: unknown[]) => unknown) => {
          handlersBasic.set(ch, fn)
        },
      } as unknown as Parameters<typeof registerShellAndCloudAuthIpc>[0]['ipcMain'],
      shell: { openExternal: vi.fn(async () => {}) },
      safeStorage: {
        isEncryptionAvailable: () => true,
        encryptString: encryptSpy,
        decryptString: decryptSpy,
        getSelectedStorageBackend: () => 'basic_text',
      },
      userDataDir: basicDir,
      cloudOrigin: 'https://cloud.example.com',
      fetch: fetchMock as unknown as typeof fetch,
    })
    await handlersBasic.get(CLOUD_AUTH_REQUEST_CHANNEL)!(null, '/api/auth/device/token', {
      method: 'POST',
      body: '{}',
    })
    await expect(fs.stat(path.join(basicDir, 'cloud-auth.bin'))).rejects.toThrow()
    expect(await handlersBasic.get(CLOUD_AUTH_STATUS_CHANNEL)!(null)).toEqual({
      signedIn: true,
      email: 'a@b.test',
    })

    const handlersUnconfigured = new Map<string, (...args: unknown[]) => unknown>()
    registerShellAndCloudAuthIpc({
      ipcMain: {
        handle: (ch: string, fn: (...args: unknown[]) => unknown) => {
          handlersUnconfigured.set(ch, fn)
        },
      } as unknown as Parameters<typeof registerShellAndCloudAuthIpc>[0]['ipcMain'],
      shell: { openExternal: vi.fn(async () => {}) },
      safeStorage: {
        isEncryptionAvailable: () => false,
        encryptString: encryptSpy,
        decryptString: decryptSpy,
      },
      userDataDir: basicDir,
      fetch: fetchMock as unknown as typeof fetch,
    })
    await expect(
      handlersUnconfigured.get(CLOUD_AUTH_REQUEST_CHANNEL)!(null, '/v1/balance'),
    ).rejects.toThrow(/cloudOrigin is not configured/)

    const handlersBasicRestart = new Map<string, (...args: unknown[]) => unknown>()
    registerShellAndCloudAuthIpc({
      ipcMain: {
        handle: (ch: string, fn: (...args: unknown[]) => unknown) => {
          handlersBasicRestart.set(ch, fn)
        },
      } as unknown as Parameters<typeof registerShellAndCloudAuthIpc>[0]['ipcMain'],
      shell: { openExternal: vi.fn(async () => {}) },
      safeStorage: {
        isEncryptionAvailable: () => true,
        encryptString: encryptSpy,
        decryptString: decryptSpy,
        getSelectedStorageBackend: () => 'basic_text',
      },
      userDataDir: basicDir,
    })
    expect(await handlersBasicRestart.get(CLOUD_AUTH_STATUS_CHANNEL)!(null)).toEqual({
      signedIn: false,
    })
  })

  it('avoids macOS Keychain probes via safeStorage.isEncryptionAvailable when signed out or checking status', async () => {
    const createHarness = (opts: {
      userDataDir: string
      platform: NodeJS.Platform
      isEncryptionAvailable?: () => boolean
      getSelectedStorageBackend?: () => string
      fetch?: typeof fetch
    }) => {
      const handlers = new Map<string, (...args: unknown[]) => unknown>()
      const isEncryptionAvailable = vi.fn(opts.isEncryptionAvailable ?? (() => true))
      const encryptString = vi.fn((text: string) => Buffer.from(text, 'utf8'))
      const decryptString = vi.fn((buf: Buffer) => buf.toString('utf8'))
      registerShellAndCloudAuthIpc({
        ipcMain: {
          handle: (ch: string, fn: (...args: unknown[]) => unknown) => {
            handlers.set(ch, fn)
          },
        } as unknown as Parameters<typeof registerShellAndCloudAuthIpc>[0]['ipcMain'],
        shell: { openExternal: vi.fn(async () => {}) },
        safeStorage: {
          isEncryptionAvailable,
          encryptString,
          decryptString,
          ...(opts.getSelectedStorageBackend
            ? { getSelectedStorageBackend: opts.getSelectedStorageBackend }
            : {}),
        },
        userDataDir: opts.userDataDir,
        cloudOrigin: 'https://cloud.example.com',
        platform: opts.platform,
        fetch: (opts.fetch ?? vi.fn()) as unknown as typeof fetch,
      })
      return {
        call: (ch: string, ...args: unknown[]) => handlers.get(ch)!(null, ...args),
        isEncryptionAvailable,
        encryptString,
        decryptString,
      }
    }

    const emptyDir = await makeTempDir('cloud-auth-empty-')
    for (const platform of ['darwin', 'win32', 'linux'] as const) {
      const statusHarness = createHarness({ userDataDir: emptyDir, platform })
      expect(await statusHarness.call(CLOUD_AUTH_STATUS_CHANNEL)).toEqual({ signedIn: false })
      expect(statusHarness.isEncryptionAvailable).not.toHaveBeenCalled()
      expect(statusHarness.decryptString).not.toHaveBeenCalled()

      const signOutHarness = createHarness({ userDataDir: emptyDir, platform })
      await signOutHarness.call(CLOUD_AUTH_SIGN_OUT_CHANNEL)
      expect(signOutHarness.isEncryptionAvailable).not.toHaveBeenCalled()
      expect(signOutHarness.decryptString).not.toHaveBeenCalled()

      const coldApiHarness = createHarness({ userDataDir: emptyDir, platform })
      const unauth = (await coldApiHarness.call(CLOUD_AUTH_REQUEST_CHANNEL, '/v1/balance')) as {
        status: number
      }
      expect(unauth.status).toBe(401)
      expect(coldApiHarness.isEncryptionAvailable).not.toHaveBeenCalled()
      expect(coldApiHarness.decryptString).not.toHaveBeenCalled()
      expect(coldApiHarness.encryptString).not.toHaveBeenCalled()
    }

    const tokenDir = await makeTempDir('cloud-auth-token-')
    await fs.writeFile(
      path.join(tokenDir, 'cloud-auth.bin'),
      JSON.stringify({ token: 'disk-tok', email: 'pilot@example.com' }),
      { mode: 0o600 },
    )

    const darwinHarness = createHarness({
      userDataDir: tokenDir,
      platform: 'darwin',
      fetch: vi.fn(async () => new Response('{"ok":true}', { status: 200 })) as unknown as typeof fetch,
    })
    expect(await darwinHarness.call(CLOUD_AUTH_STATUS_CHANNEL)).toEqual({ signedIn: true })
    expect(darwinHarness.isEncryptionAvailable).not.toHaveBeenCalled()
    expect(darwinHarness.decryptString).not.toHaveBeenCalled()

    const apiRes = (await darwinHarness.call(CLOUD_AUTH_REQUEST_CHANNEL, '/v1/balance')) as {
      status: number
    }
    expect(apiRes.status).toBe(200)
    expect(darwinHarness.isEncryptionAvailable).toHaveBeenCalledTimes(1)
    expect(darwinHarness.decryptString).toHaveBeenCalledTimes(1)

    const winHarness = createHarness({
      userDataDir: tokenDir,
      platform: 'win32',
      isEncryptionAvailable: () => false,
    })
    expect(await winHarness.call(CLOUD_AUTH_STATUS_CHANNEL)).toEqual({ signedIn: false })
    expect(winHarness.isEncryptionAvailable).toHaveBeenCalledTimes(1)

    const linuxBasicHarness = createHarness({
      userDataDir: tokenDir,
      platform: 'linux',
      getSelectedStorageBackend: () => 'basic_text',
    })
    expect(await linuxBasicHarness.call(CLOUD_AUTH_STATUS_CHANNEL)).toEqual({ signedIn: false })
    expect(linuxBasicHarness.isEncryptionAvailable).not.toHaveBeenCalled()
    const linuxUnauth = (await linuxBasicHarness.call(
      CLOUD_AUTH_REQUEST_CHANNEL,
      '/v1/balance',
    )) as { status: number }
    expect(linuxUnauth.status).toBe(401)
    expect(linuxBasicHarness.isEncryptionAvailable).not.toHaveBeenCalled()
    expect(linuxBasicHarness.decryptString).not.toHaveBeenCalled()
  })

  it('exposes HostBridge.session and HostBridge.viewports in preload and routes keyed sharedTexture frames', async () => {
    const onListeners = new Map<string, (...args: unknown[]) => void>()
    let textureReceiver: ((payload: { importedSharedTexture: { getVideoFrame: () => unknown; release: () => void } }, options?: Record<string, unknown>) => Promise<void>) | null = null
    const invoke = vi.fn(async (channel: string) => {
      if (channel === SESSION_APPLY_COMMAND_CHANNEL || channel === SESSION_UNDO_CHANNEL) {
        return {
          revision: 2,
          command: 'moveItem',
          compositionId: null,
          changes: ['items'],
          affectedItemIds: ['clip-0'],
          affectedFrameRanges: [[0, 60]],
        }
      }
      if (channel === SESSION_CHECK_JOURNAL_CHANNEL) {
        return {
          exists: true,
          recoverable: true,
          baseRevision: 1,
          entryCount: 1,
          ignoredTruncatedTail: false,
          error: null,
        }
      }
      if (channel === VIEWPORT_ATTACH_CHANNEL) {
        return {
          viewportKey: 'source',
          width: 640,
          height: 360,
          ring: 2,
          pixelFormat: 'bgra',
          surfaceIds: [1, 2],
        }
      }
      return null
    })
    vi.doMock('electron', () => ({
      contextBridge: { exposeInMainWorld: vi.fn() },
      ipcRenderer: {
        sendSync: () => ({ offlineOnly: false, disabledOptionalFeatures: [] }),
        on: (ch: string, cb: (...args: unknown[]) => void) => {
          onListeners.set(ch, cb)
        },
        send: vi.fn(),
        invoke,
      },
      sharedTexture: {
        setSharedTextureReceiver: (fn: typeof textureReceiver) => {
          textureReceiver = fn
        },
      },
      webUtils: { getPathForFile: vi.fn(() => '') },
    }))
    try {
      vi.resetModules()
      const { exposeHostBridge } = await import('../src/preload')
      const bridge = exposeHostBridge()

      const deltas: unknown[] = []
      const unsubDelta = bridge.session!.onDelta((d) => deltas.push(d))
      onListeners.get(SESSION_DELTA_EVENT_CHANNEL)?.(null, {
        revision: 2,
        command: 'moveItem',
        compositionId: null,
        changes: ['items'],
        affectedItemIds: ['clip-0'],
        affectedFrameRanges: [[0, 60]],
      })
      expect(deltas).toHaveLength(1)
      unsubDelta()

      const res = await bridge.session!.applyCommand(
        { op: 'moveItem', composition_id: null, item_id: 'clip-0', new_from: 12, new_track_id: null },
        1,
      )
      expect(res.revision).toBe(2)
      expect((await bridge.session!.checkJournal('/tmp/a.journal')).recoverable).toBe(true)

      const attached = await bridge.viewports!.attach('source', 640, 360, 2)
      expect(attached.viewportKey).toBe('source')

      const sourceFrames: number[] = []
      const programFrames: number[] = []
      const unsubSource = bridge.viewports!.subscribe('source', (f) => sourceFrames.push(f.n))
      const unsubProgram = bridge.frames.subscribe((f) => programFrames.push(f.n))

      const releaseSpy = vi.fn()
      await textureReceiver?.(
        { importedSharedTexture: { getVideoFrame: () => ({}), release: releaseSpy } },
        { viewportKey: 'source', n: 17, tick: 0, revision: 2, request: 1 },
      )
      await textureReceiver?.(
        { importedSharedTexture: { getVideoFrame: () => ({}), release: releaseSpy } },
        { viewportKey: 'program', n: 9, tick: 0, revision: 2, request: 0 },
      )

      expect(sourceFrames).toEqual([17])
      expect(programFrames).toEqual([9])
      expect(releaseSpy).toHaveBeenCalledTimes(2)
      unsubSource()
      unsubProgram()
    } finally {
      vi.doUnmock('electron')
    }
  })

  it('assertWorkspaceSessionPath restricts session and journal IPC paths to active workspace', () => {
    const wsRoot = process.platform === 'win32' ? 'D:\\Projects\\Demo' : '/tmp/demo-workspace'
    const validSave = path.join(wsRoot, 'projects', 'p1', 'project.json')
    const validJournal = path.join(wsRoot, 'projects', 'p1', 'session.journal.ndjson')
    expect(assertWorkspaceSessionPath(wsRoot, validSave)).toBe(path.resolve(validSave))
    expect(assertWorkspaceSessionPath(wsRoot, validJournal)).toBe(path.resolve(validJournal))

    expect(() => assertWorkspaceSessionPath('', validSave)).toThrow(/No active workspace/)
    expect(() => assertWorkspaceSessionPath(wsRoot, '')).toThrow(/non-empty/)
    expect(() => assertWorkspaceSessionPath(wsRoot, 'projects/p1/../../../escape.json')).toThrow(/escapes/)
    expect(() => assertWorkspaceSessionPath(wsRoot, path.join(wsRoot, 'projects', 'p1', 'notes.txt'))).toThrow(
      /Unsupported session path extension/,
    )
    expect(() => assertWorkspaceSessionPath(wsRoot, path.resolve(wsRoot, '..', 'other.ndjson'))).toThrow(/escapes/)
  })

  it('decouples EngineSession from viewport playback open/resize/close and routes preview patches cleanly', async () => {
    const port = new EventEmitter() as EventEmitter & { postMessage: ReturnType<typeof vi.fn> }
    port.postMessage = vi.fn()
    const origParentPort = (process as unknown as { parentPort?: unknown }).parentPort
    const origAddon = process.env.EDITOR_ENGINE_ADDON

    const sessionCalls: string[] = []
    const viewportCalls: string[] = []
    let sessionRev = 1

    class MockSession {
      openWithJournal(json: string, jpath: string) {
        sessionCalls.push(`openWithJournal:${jpath}:${JSON.parse(json).schemaVersion}`)
        sessionRev = 1
        return sessionRev
      }
      applyCommand(cmdJson: string) {
        sessionCalls.push(`applyCommand:${JSON.parse(cmdJson).op}`)
        sessionRev += 1
        return JSON.stringify({
          revision: sessionRev,
          command: 'setProjectMetadata',
          compositionId: null,
          changes: ['metadata'],
          affectedItemIds: [],
          affectedFrameRanges: [],
        })
      }
      undo() {
        sessionCalls.push('undo')
        sessionRev += 1
        return JSON.stringify({
          revision: sessionRev,
          command: 'undo',
          compositionId: null,
          changes: ['metadata'],
          affectedItemIds: [],
          affectedFrameRanges: [],
        })
      }
      revision() {
        return sessionRev
      }
      saveProject(dest: string) {
        sessionCalls.push(`saveProject:${dest}`)
        return sessionRev
      }
      close() {
        sessionCalls.push('sessionClose')
      }
    }

    const makeMockPlayback = (tag: string) => ({
      info: {
        frames: 60,
        width: 640,
        height: 360,
        rateNum: 30,
        rateDen: 1,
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
      totalReseeks: 0,
      gpuAllocatedMb: 0,
      connect: vi.fn(),
      connectScopes: vi.fn(),
      cacheStatus: () => ({
        cachedRanges: [],
        cachedFrames: 0,
        budgetBytes: 0,
        usedBytes: 0,
        active: false,
        state: 'idle',
        currentFrame: null,
        rangeStart: 0,
        rangeEnd: 0,
        totalFrames: 60,
        version: 0,
      }),
      syncFromSession: vi.fn((_s: unknown, comp?: string) => {
        viewportCalls.push(`${tag}:syncFromSession:${comp ?? 'root'}`)
      }),
      applyPreviewPatch: vi.fn((_s: unknown, _patch: string, rev: number, comp?: string) => {
        viewportCalls.push(`${tag}:applyPreviewPatch:${rev}:${comp ?? 'root'}`)
      }),
      clearPreviewPatch: vi.fn((_s: unknown, comp?: string) => {
        viewportCalls.push(`${tag}:clearPreviewPatch:${comp ?? 'root'}`)
      }),
      close: vi.fn(() => {
        viewportCalls.push(`${tag}:closePlayback`)
      }),
    })

    let vpCounter = 0
    const mockAddon = {
      EngineSession: MockSession,
      openViewportForSession: vi.fn((_s: unknown, opts: { compositionId?: string }) => {
        vpCounter += 1
        viewportCalls.push(`openViewport:${vpCounter}:${opts.compositionId ?? 'root'}`)
        return makeMockPlayback(`vp${vpCounter}`)
      }),
      openProject: vi.fn(() => {
        throw new Error('legacy openProject must not run when EngineSession is active')
      }),
      writeProjectJsonChecked: vi.fn((dest: string, _json: string, expected?: number) => {
        sessionCalls.push(`writeProjectJsonChecked:${dest}:${expected ?? 'none'}`)
        return 9
      }),
      engineCounts: () => ({ threads: 0, decoders: 0, leases: 0 }),
    }

    vi.doMock('node:module', () => ({
      createRequire: () => () => mockAddon,
    }))

    try {
      ;(process as unknown as { parentPort: unknown }).parentPort = port
      process.env.EDITOR_ENGINE_ADDON = '/mock/addon.node'
      vi.resetModules()
      await import('../src/engine-worker')

      // 1) Headless EngineSession works with ZERO viewport open
      port.emit('message', {
        data: {
          type: 'openWithJournal',
          id: 1,
          projectJson: '{"schemaVersion":"2.1","metadata":{"width":640,"height":360,"fps":30},"timeline":{"tracks":[],"items":[]}}',
          journalPath: '/tmp/ws/projects/p1/session.journal.ndjson',
        },
      })
      await vi.waitFor(() =>
        expect(port.postMessage).toHaveBeenCalledWith({ type: 'openWithJournalResult', id: 1, revision: 1 }),
      )

      port.emit('message', {
        data: { type: 'applyCommand', id: 2, commandJson: '{"op":"setProjectMetadata","width":1280}' },
      })
      await vi.waitFor(() =>
        expect(port.postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: 'applyCommandResult', id: 2 })),
      )
      expect(mockAddon.openViewportForSession).not.toHaveBeenCalled()

      // 2) Open root viewport -> resize -> close viewport -> open subcomp viewport without reopening session
      port.emit('message', {
        data: { type: 'open', id: 3, project: '{}', revision: 2, media: {}, ring: 4, playerWidth: 640, playerHeight: 360, devicePixelRatio: 1 },
      })
      await vi.waitFor(() => expect(port.postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: 'opened', id: 3 })))

      port.emit('message', {
        data: { type: 'open', id: 4, project: '{}', revision: 2, media: {}, ring: 4, playerWidth: 800, playerHeight: 450, devicePixelRatio: 1, compositionId: 'comp-1' },
      })
      await vi.waitFor(() => expect(port.postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: 'opened', id: 4 })))

      port.emit('message', { data: { type: 'patch', text: '{"ops":[]}', revision: 9 } })
      port.emit('message', { data: { type: 'clearPreviewPatch', compositionId: 'comp-1' } })
      port.emit('message', { data: { type: 'undo', id: 5 } })
      await vi.waitFor(() => expect(port.postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: 'undoResult', id: 5 })))

      port.emit('message', { data: { type: 'close', id: 6 } })
      await vi.waitFor(() => expect(port.postMessage).toHaveBeenCalledWith(expect.objectContaining({ type: 'closed', id: 6 })))

      // Session survives viewport close and still saves at rev 3!
      port.emit('message', { data: { type: 'saveProject', id: 7, destination: '/tmp/ws/projects/p1/project.json' } })
      await vi.waitFor(() =>
        expect(port.postMessage).toHaveBeenCalledWith({ type: 'saveProjectResult', id: 7, revision: 3 }),
      )

      port.emit('message', { data: { type: 'sessionClose', id: 8 } })
      await vi.waitFor(() => expect(port.postMessage).toHaveBeenCalledWith({ type: 'sessionClosed', id: 8 }))

      port.emit('message', {
        data: {
          type: 'writeProjectJsonChecked',
          id: 9,
          destination: '/tmp/ws/projects/p1/project.json',
          projectJson: '{"revision":9}',
          expectedBaseRevision: 8,
        },
      })
      await vi.waitFor(() =>
        expect(port.postMessage).toHaveBeenCalledWith({
          type: 'writeProjectJsonCheckedResult',
          id: 9,
          revision: 9,
        }),
      )

      expect(viewportCalls).toEqual([
        'openViewport:1:root',
        'vp1:closePlayback',
        'openViewport:2:comp-1',
        'vp2:applyPreviewPatch:9:comp-1',
        'vp2:clearPreviewPatch:comp-1',
        'vp2:syncFromSession:comp-1',
        'vp2:closePlayback',
      ])
      expect(sessionCalls).toEqual([
        'openWithJournal:/tmp/ws/projects/p1/session.journal.ndjson:2.1',
        'applyCommand:setProjectMetadata',
        'undo',
        'saveProject:/tmp/ws/projects/p1/project.json',
        'sessionClose',
        'writeProjectJsonChecked:/tmp/ws/projects/p1/project.json:8',
      ])
    } finally {
      ;(process as unknown as { parentPort?: unknown }).parentPort = origParentPort
      if (origAddon === undefined) delete process.env.EDITOR_ENGINE_ADDON
      else process.env.EDITOR_ENGINE_ADDON = origAddon
      vi.doUnmock('node:module')
    }
  })

  it('waits for delayed TSFN video releases before confirming stoppedPlayback', async () => {
    let onFrame: ((frame: Record<string, unknown>) => void) | null = null
    let onScopeFrame: ((frame: Record<string, unknown>) => void) | null = null
    const releasedVideo: Array<[number, number]> = []
    let queuedFrames = 1
    const releasedScopes: Array<[number, number]> = []
    const posted: Array<Record<string, unknown>> = []
    const replies: Array<Record<string, unknown>> = []
    const stopForClose = vi.fn()
    const play = vi.fn()
    const seek = vi.fn()

    const mockPlayback = {
      info: {
        frames: 60,
        width: 640,
        height: 360,
        rateNum: 30,
        rateDen: 1,
        ring: 4,
        pixelFormat: 'bgra',
        adapter: 'mock',
        surfaceIds: [1, 2, 3, 4],
        scopeSurfaceIds: [10, 11],
      },
      get held() { return queuedFrames },
      gpuErrors: 0,
      releaseErrors: 0,
      failure: null,
      connect: vi.fn((cb: (frame: Record<string, unknown>) => void) => {
        onFrame = cb
      }),
      connectScopes: vi.fn((cb: (frame: Record<string, unknown>) => void) => {
        onScopeFrame = cb
      }),
      release: vi.fn((slot: number, gen: number) => {
        queuedFrames--
        releasedVideo.push([slot, gen])
      }),
      releaseScope: vi.fn((slot: number, gen: number) => {
        releasedScopes.push([slot, gen])
      }),
      stopForClose,
      play,
      seek,
      documentSnapshot: vi.fn(),
      cacheStatus: () => ({
        cachedRanges: [],
        cachedFrames: 0,
        budgetBytes: 0,
        usedBytes: 0,
        active: false,
        state: 'idle',
        currentFrame: null,
        rangeStart: 0,
        rangeEnd: 0,
        totalFrames: 60,
        version: 0,
      }),
      close: vi.fn(),
    } as unknown as NativePlayback

    const ctx: WorkerContext = {
      addon: {
        openProject: vi.fn(() => mockPlayback),
      },
      port: {
        postMessage: (m: unknown) => posted.push(m as Record<string, unknown>),
      },
      state: {
        playback: null,
        playbackStopping: false,
        session: null,
        activeCompositionId: null,
        generation: 0,
        connectedAt: 0,
        cachePollTimer: null,
        lastCacheVersion: -1,
        lastCacheActive: false,
        viewers: new Map(),
      },
    }

    try {
      handlePlaybackMessage(
        ctx,
        {
          type: 'open',
          project: '{}',
          revision: 1,
          media: {},
          ring: 4,
          playerWidth: 640,
          playerHeight: 360,
          devicePixelRatio: 1,
        },
        (r) => replies.push(r),
      )

      expect(onFrame).not.toBeNull()
      expect(onScopeFrame).not.toBeNull()

      onFrame!({ n: 5, tick: 1, revision: 1, request: 1, slot: 0, generation: 1, readyMs: 1 })
      expect(posted.filter((m) => m.type === 'frame')).toHaveLength(1)
      expect(releasedVideo).toEqual([])

      handlePlaybackMessage(ctx, { type: 'stopPlayback' }, (r) => replies.push(r))
      expect(ctx.state.playbackStopping).toBe(true)
      expect(stopForClose).toHaveBeenCalledTimes(1)
      expect(replies.filter((r) => r.type === 'stoppedPlayback')).toHaveLength(0)

      handlePlaybackMessage(ctx, { type: 'play', frame: 10 }, (r) => replies.push(r))
      handlePlaybackMessage(ctx, { type: 'seek', frame: 12 }, (r) => replies.push(r))
      expect(play).not.toHaveBeenCalled()
      expect(seek).not.toHaveBeenCalled()

      await new Promise((resolve) => setTimeout(resolve, 10))
      expect(replies.filter((r) => r.type === 'stoppedPlayback')).toHaveLength(0)
      onFrame!({ n: 6, tick: 2, revision: 1, request: 1, slot: 2, generation: 7, readyMs: 2 })
      onScopeFrame!({ mode: 'waveform', slot: 1, generation: 3 })
      expect(releasedVideo).toEqual([[2, 7]])
      expect(releasedScopes).toEqual([[1, 3]])
      expect(posted.filter((m) => m.type === 'frame')).toHaveLength(1)
      expect(posted.filter((m) => m.type === 'scopeFrame')).toHaveLength(0)

      await vi.waitFor(() => expect(replies.filter((r) => r.type === 'stoppedPlayback')).toHaveLength(1))
      expect(mockPlayback.held).toBe(0)
    } finally {
      if (ctx.state.cachePollTimer !== null) clearInterval(ctx.state.cachePollTimer)
    }
  })

  it('preserves activeCompositionId across sessionClose + openWithJournal reload and falls back when missing', async () => {
    const syncCalls: Array<string | undefined> = []
    const posted: Array<Record<string, unknown>> = []
    const replies: Array<Record<string, unknown>> = []
    const closeSpy = vi.fn()
    let throwMissingComp = false

    class FakeSession {
      openWithJournal = vi.fn(() => 2)
      close = closeSpy
    }

    const mockPlayback = {
      syncFromSession: vi.fn((_session: unknown, compId?: string) => {
        syncCalls.push(compId)
        if (throwMissingComp && compId) {
          throw new Error(`composition ${compId} is not there`)
        }
      }),
    } as unknown as NativePlayback

    const ctx: WorkerContext = {
      addon: {
        EngineSession: FakeSession as unknown as WorkerContext['addon']['EngineSession'],
        engineCounts: () => ({}),
      } as unknown as WorkerContext['addon'],
      port: {
        postMessage: (m: unknown) => posted.push(m as Record<string, unknown>),
      },
      state: {
        playback: mockPlayback,
        playbackStopping: false,
        session: new FakeSession() as unknown as WorkerContext['state']['session'],
        activeCompositionId: 'comp-1',
        generation: 3,
        connectedAt: 0,
        cachePollTimer: null,
        lastCacheVersion: -1,
        lastCacheActive: false,
        viewers: new Map(),
      },
    }

    // 1. Reload from disk while inside comp-1: sessionClose must NOT clear activeCompositionId.
    handleSessionMessage(ctx, { type: 'sessionClose' }, (r) => replies.push(r))
    expect(closeSpy).toHaveBeenCalledTimes(1)
    expect(ctx.state.activeCompositionId).toBe('comp-1')

    handleSessionMessage(
      ctx,
      { type: 'openWithJournal', projectJson: '{}', journalPath: '/tmp/j' },
      (r) => replies.push(r),
    )
    expect(ctx.state.activeCompositionId).toBe('comp-1')
    expect(syncCalls).toEqual(['comp-1'])
    expect(posted).toEqual([])

    // 2. Switching to a different project lacking comp-1 falls back to root and requests reopen.
    throwMissingComp = true
    handleSessionMessage(ctx, { type: 'sessionClose' }, (r) => replies.push(r))
    handleSessionMessage(
      ctx,
      { type: 'openWithJournal', projectJson: '{}', journalPath: '/tmp/j2' },
      (r) => replies.push(r),
    )
    expect(ctx.state.activeCompositionId).toBeNull()
    expect(syncCalls).toEqual(['comp-1', 'comp-1', undefined])
    expect(posted).toHaveLength(1)
    expect((posted[0]?.delta as Record<string, unknown>)?.playbackNeedsReopen).toBe(true)

    // 3. Project exit (`close` playback, then `sessionClose`) must clear activeCompositionId
    // so it cannot leak into the next project opened.
    const { handlePlaybackMessage } = await import('../src/engine-worker-playback')
    const closePlaybackSpy = vi.fn()
    ctx.state.playback = {
      ...mockPlayback,
      close: closePlaybackSpy,
      cacheStatus: () => ({ cachedFrames: 0, totalFrames: 0, pending: 0, version: 0 }),
    } as unknown as NativePlayback
    ctx.state.activeCompositionId = 'comp-1'
    handlePlaybackMessage(ctx, { type: 'close' }, (r) => replies.push(r))
    expect(closePlaybackSpy).toHaveBeenCalledTimes(1)
    expect(ctx.state.playback).toBeNull()
    expect(ctx.state.activeCompositionId).toBeNull()

    // And `sessionClose` when playback is already null also resets activeCompositionId.
    ctx.state.activeCompositionId = 'comp-1'
    handleSessionMessage(ctx, { type: 'sessionClose' }, (r) => replies.push(r))
    expect(ctx.state.activeCompositionId).toBeNull()
  })
})
