import { EventEmitter } from 'node:events'
import * as fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  MEDIA_PROXY_DELETE_CHANNEL,
  MEDIA_PROXY_HAS_CHANNEL,
  MEDIA_RENDER_PROJECT_FRAME_CHANNEL,
} from '../src/channels'
import {
  isPathInside,
  resolveRelativeInside,
  retryOnBusy,
  sameFsPath,
  WorkspaceFs,
} from '../src/workspace-fs'
import { createAppProtocolHandler, registerMediaIpc } from '../src/workspace-ipc'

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
    expect(sameFsPath('/Users/Matteo', '/users/matteo', false)).toBe(false)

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
      renderProjectFrame: vi.fn((_json: string, _frame: number, outPath: string) => {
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
      await new Promise((r) => setTimeout(r, 30))

      expect(port.postMessage).toHaveBeenCalledWith({
        type: 'renderProjectFrameResult',
        id: 42,
        dataUri: `data:image/png;base64,${Buffer.from([0x89, 0x50, 0x4e, 0x47]).toString('base64')}`,
      })
      await expect(fs.stat(createdDirs[0]!)).rejects.toThrow()

      // Error case also cleans up temp dir
      shouldFailRender = true
      port.emit('message', {
        data: {
          type: 'renderProjectFrame',
          id: 43,
          projectJson: '{"timeline":{}}',
          frame: 8,
        },
      })
      await new Promise((r) => setTimeout(r, 30))
      expect(port.postMessage).toHaveBeenCalledWith({
        type: 'error',
        id: 43,
        message: 'render boom',
      })
      await expect(fs.stat(createdDirs[1]!)).rejects.toThrow()

      // Partial open failure closes NativePlayback instead of leaking it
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
      await new Promise((r) => setTimeout(r, 30))
      expect(closeSpy).toHaveBeenCalledTimes(1)
      expect(port.postMessage).toHaveBeenCalledWith({
        type: 'error',
        id: 44,
        message: 'bad snapshot',
      })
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
    } finally {
      vi.doUnmock('electron')
    }
  })
})
