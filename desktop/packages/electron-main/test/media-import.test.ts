import * as fs from 'node:fs/promises'
import path from 'node:path'
import { describe, expect, it, vi } from 'vitest'
import type { NativeFileInfo } from '@editor/host-bridge'
import { FILES_PICK_MEDIA_CHANNEL } from '../src/channels'
import { WorkspaceFs } from '../src/workspace-fs'
import { registerWorkspaceIpc } from '../src/workspace-ipc'
import { useTempDirTracker } from './test-helpers'

const { makeTempDir } = useTempDirTracker()

vi.mock('node:fs/promises', async (original) => {
  const native = await original<typeof fs>()
  return { ...native, copyFile: vi.fn(native.copyFile), rename: vi.fn(native.rename) }
})

async function picker(allowed = true) {
  const root = await makeTempDir('media-picker-')
  const workspace = path.join(root, 'workspace')
  await fs.mkdir(workspace)
  const workspaceFs = new WorkspaceFs({
    userDataDir: path.join(root, 'user'), cacheDir: path.join(root, 'cache'),
    scheme: 'editor', defaultWorkspace: workspace,
  })
  const file = path.join(root, 'clip.mp4')
  await fs.writeFile(file, 'original')
  const filePaths = [file]
  let pick!: (event: unknown, options: { importMode: string }) =>
    Promise<Array<NativeFileInfo & { workspaceMediaId?: string; importError?: string }>>
  registerWorkspaceIpc({
    ipcMain: { handle(channel: string, handler: typeof pick) {
      if (channel === FILES_PICK_MEDIA_CHANNEL) pick = handler
    } } as never,
    dialog: { showOpenDialog: async () => ({ canceled: false, filePaths }) } as never,
    workspaceFs, getWindow: () => null,
    policy: { authorizeOperation: async () => ({ allowed }) },
  })
  return { file, filePaths, root, workspace, workspaceFs, pick: (importMode: string) => pick({}, { importMode }) }
}

describe('native media import', () => {
  it('links the original or makes independent copies, including repeated picks', async () => {
    const { file, workspace, pick } = await picker()
    expect(await pick('link')).toMatchObject([{ path: file }])
    const [a, b] = (await Promise.all([pick('copy'), pick('copy')])).flat()
    expect(a?.workspaceMediaId).toBeTruthy()
    expect(a?.path).toBe(path.join(workspace, 'media', a!.workspaceMediaId!, 'clip.mp4'))
    expect(b?.path).not.toBe(a?.path)
    await fs.writeFile(file, 'modified')
    await fs.rename(file, file + '.moved')
    for (const copy of [a!, b!]) {
      expect(await fs.readFile(copy.path, 'utf8')).toBe('original')
      expect(await fs.readdir(path.dirname(copy.path))).toEqual(['clip.mp4'])
    }
  })

  it.each(['first copy', 'last rename'])('rolls back the batch when switching workspaces during the %s', async (phase) => {
    const { file, filePaths, root, workspace, workspaceFs, pick } = await picker()
    const next = path.join(root, 'next')
    const sibling = path.join(root, 'other.mp4')
    await fs.writeFile(sibling, 'second')
    filePaths.push(sibling)
    const native = await vi.importActual<typeof fs>('node:fs/promises')
    if (phase === 'first copy') {
      vi.mocked(fs.copyFile).mockImplementationOnce(async (...args) => {
        await native.copyFile(...args)
        await workspaceFs.selectDirectory(next)
      })
    } else {
      vi.mocked(fs.rename).mockImplementationOnce(native.rename).mockImplementationOnce(async (...args) => {
        await native.rename(...args)
        await workspaceFs.selectDirectory(next)
      })
    }

    expect(await pick('copy')).toMatchObject([
      { path: file, importError: 'copy' }, { path: sibling, importError: 'copy' },
    ])
    expect(await fs.readdir(path.join(workspace, 'media'))).toEqual([])
    expect(await fs.readdir(next)).toEqual([])
    expect(await fs.readFile(file, 'utf8')).toBe('original')
    expect(await fs.readFile(sibling, 'utf8')).toBe('second')
  })

  it('reports an unreadable selection without losing other files', async () => {
    const { file, filePaths, pick } = await picker()
    filePaths.unshift(file + '.missing')
    expect(await pick('link')).toMatchObject([{ importError: 'read' }, { path: file }])
    expect(await pick('copy')).toMatchObject([{ importError: 'read' }, { workspaceMediaId: expect.any(String) }])
  })

  it('requires edit access before copying', async () => {
    const { workspace, pick } = await picker(false)
    await expect(pick('copy')).rejects.toThrow('Operation denied')
    expect(await fs.readdir(workspace)).toEqual([])
  })

  it('will not write through a redirected media directory', async () => {
    const { workspace, root, pick } = await picker()
    const outside = path.join(root, 'outside')
    await fs.mkdir(outside)
    await fs.symlink(outside, path.join(workspace, 'media'), 'junction')
    expect(await pick('copy')).toMatchObject([{ importError: 'copy' }])
    expect(await fs.readdir(outside)).toEqual([])
  })
})
