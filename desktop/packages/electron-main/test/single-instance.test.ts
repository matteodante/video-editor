import * as fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  acquireSingleInstanceLock,
  focusExistingWindow,
  shouldUseSingleInstanceLock,
} from '../src/single-instance'
import { WorkspaceFs } from '../src/workspace-fs'
import { registerWorkspaceIpc } from '../src/workspace-ipc'
import { WORKSPACE_READ_TEXT_CHANNEL } from '../src/channels'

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

describe('single-instance lock', () => {
  it('enables locking on normal launches and skips isolated test/smoke/user-data-dir launches', () => {
    expect(shouldUseSingleInstanceLock({}, ['app'])).toBe(true)
    expect(shouldUseSingleInstanceLock({ EDITOR_SMOKE: '1' }, ['app'])).toBe(false)
    expect(shouldUseSingleInstanceLock({ EDITOR_TEST: '1' }, ['app'])).toBe(false)
    expect(shouldUseSingleInstanceLock({ EDITOR_ALLOW_MULTI_INSTANCE: '1' }, ['app'])).toBe(false)
    expect(shouldUseSingleInstanceLock({ EDITOR_USER_DATA: '/tmp/profile' }, ['app'])).toBe(false)
    expect(shouldUseSingleInstanceLock({}, ['app', '--user-data-dir=/tmp/isolated'])).toBe(false)
    expect(shouldUseSingleInstanceLock({}, ['app', '--user-data-dir', '/tmp/isolated'])).toBe(false)
  })

  it('quits the second launch when lock acquisition fails and focuses the primary window on second-instance', () => {
    const quit = vi.fn()
    const on = vi.fn()
    const denied = acquireSingleInstanceLock({
      app: {
        requestSingleInstanceLock: () => false,
        on,
        quit,
      },
      getMainWindow: () => null,
      env: {},
      argv: ['app'],
    })
    expect(denied).toBe(false)
    expect(quit).toHaveBeenCalledTimes(1)
    expect(on).not.toHaveBeenCalled()

    let secondInstanceHandler: (() => void) | null = null
    const win = {
      isDestroyed: () => false,
      isMinimized: () => true,
      restore: vi.fn(),
      show: vi.fn(),
      focus: vi.fn(),
    }
    const granted = acquireSingleInstanceLock({
      app: {
        requestSingleInstanceLock: () => true,
        on: (_event, listener) => {
          secondInstanceHandler = listener
        },
        quit: vi.fn(),
      },
      getMainWindow: () => win,
      env: {},
      argv: ['app'],
    })
    expect(granted).toBe(true)
    expect(secondInstanceHandler).not.toBeNull()
    secondInstanceHandler!()
    expect(win.restore).toHaveBeenCalledTimes(1)
    expect(win.show).toHaveBeenCalledTimes(1)
    expect(win.focus).toHaveBeenCalledTimes(1)

    // Destroyed windows are safely ignored
    const destroyed = {
      isDestroyed: () => true,
      isMinimized: () => false,
      restore: vi.fn(),
      show: vi.fn(),
      focus: vi.fn(),
    }
    focusExistingWindow(destroyed)
    expect(destroyed.show).not.toHaveBeenCalled()
  })
})

describe('workspace-fs optional reads (zero ENOENT throw on first run)', () => {
  it('returns null from readTextIfExists and optional IPC reads for missing index files without throwing', async () => {
    const root = await makeTempDir('wfs-optional-')
    const userDataDir = path.join(root, 'user')
    const cacheDir = path.join(root, 'cache')
    const wsDir = path.join(root, 'ws')
    await fs.mkdir(wsDir, { recursive: true })

    const wfs = new WorkspaceFs({ userDataDir, cacheDir, scheme: 'editor', defaultWorkspace: wsDir })
    await wfs.ensureInitialized()

    expect(await wfs.readTextIfExists('index.json')).toBeNull()
    expect(await wfs.readTextIfExists('looks/index.json')).toBeNull()

    await wfs.writeText('looks/index.json', '{"looks":[]}')
    expect(await wfs.readTextIfExists('looks/index.json')).toBe('{"looks":[]}')
    await expect(wfs.readTextIfExists('../escape.json')).rejects.toThrow(/escapes workspace root/)

    const handlers = new Map<string, (...args: unknown[]) => Promise<unknown>>()
    const ipcMain = {
      handle: (channel: string, fn: (...args: unknown[]) => Promise<unknown>) => {
        handlers.set(channel, fn)
      },
      removeHandler: (channel: string) => {
        handlers.delete(channel)
      },
    }
    const reg = registerWorkspaceIpc({
      ipcMain: ipcMain as never,
      policy: { scheme: 'editor' },
      dialog: {} as never,
      workspaceFs: wfs,
      shell: {} as never,
      getWindow: () => null,
      getHost: () => null,
    })

    const readTextHandler = handlers.get(WORKSPACE_READ_TEXT_CHANNEL)
    expect(readTextHandler).toBeDefined()
    expect(await readTextHandler!({}, 'index.json', { optional: true })).toBeNull()
    expect(await readTextHandler!({}, 'looks/index.json', { optional: true })).toBe('{"looks":[]}')
    await expect(readTextHandler!({}, 'index.json')).rejects.toThrow(/ENOENT/)

    reg.dispose()
  })
})
