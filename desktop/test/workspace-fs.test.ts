import assert from 'node:assert/strict'
import * as fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import test from 'node:test'
import { serveNativeMedia, WorkspaceFs } from '../packages/electron-main/src/workspace-fs.ts'

async function withTempDirs(run: (ctx: { userDataDir: string; cacheDir: string; wsDir: string }) => Promise<void>) {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'editor-m8a-ws-'))
  try {
    const userDataDir = path.join(root, 'userData')
    const cacheDir = path.join(root, 'cache')
    const wsDir = path.join(root, 'workspace')
    await fs.mkdir(wsDir, { recursive: true })
    await run({ userDataDir, cacheDir, wsDir })
  } finally {
    await fs.rm(root, { recursive: true, force: true })
  }
}

test('atomic writes rotate up to maxBackups and recover from corrupt primary JSON', async () => {
  await withTempDirs(async ({ userDataDir, cacheDir, wsDir }) => {
    const wfs = new WorkspaceFs({ userDataDir, cacheDir, scheme: 'editor', defaultWorkspace: wsDir })
    await wfs.ensureInitialized()

    for (let i = 1; i <= 8; i++) {
      await wfs.writeText('projects/p1/project.json', JSON.stringify({ rev: i }), {
        backupDir: 'projects/p1/backups',
        maxBackups: 5,
      })
    }

    const backups = await wfs.list('projects/p1/backups')
    assert.equal(backups.length, 5, 'keeps only newest 5 backups')

    // Corrupt primary JSON directly on disk.
    const primaryAbs = await wfs.resolvePath('projects/p1/project.json')
    await fs.writeFile(primaryAbs, '{corrupt json', 'utf8')

    const recovered = await wfs.readText('projects/p1/project.json', {
      backupDir: 'projects/p1/backups',
    })
    assert.deepEqual(JSON.parse(recovered), { rev: 7 }, 'falls back to newest valid backup and heals primary')
  })
})

test('resolveInside rejects path traversal and absolute paths', async () => {
  await withTempDirs(async ({ userDataDir, cacheDir, wsDir }) => {
    const wfs = new WorkspaceFs({ userDataDir, cacheDir, scheme: 'editor', defaultWorkspace: wsDir })
    await wfs.ensureInitialized()
    assert.throws(() => wfs.resolveInside('../escape.txt'), /escapes workspace root/)
    assert.throws(() => wfs.resolveInside('/etc/passwd'), /cannot be absolute/)
    assert.equal(wfs.resolveInside('projects/abc/project.json'), path.join(wsDir, 'projects/abc/project.json'))
  })
})

test('scanFolderForMedia finds nested files case-insensitively and serveNativeMedia handles byte ranges', async () => {
  await withTempDirs(async ({ userDataDir, cacheDir, wsDir }) => {
    const mediaRoot = path.join(wsDir, 'media-raw')
    const nested = path.join(mediaRoot, 'reel', 'day1')
    await fs.mkdir(nested, { recursive: true })
    const sampleFile = path.join(nested, 'DJI_0020.MP4')
    await fs.writeFile(sampleFile, Buffer.from('0123456789abcdef'))

    const wfs = new WorkspaceFs({ userDataDir, cacheDir, scheme: 'editor', defaultWorkspace: wsDir })
    await wfs.ensureInitialized()

    const matched = await wfs.scanFolderForMedia(mediaRoot, ['dji_0020.mp4', 'missing.mov'])
    assert.equal(matched['dji_0020.mp4']?.path, sampleFile)
    assert.equal(matched['missing.mov'], undefined)

    const url = wfs.mediaUrlForPath(sampleFile)
    const token = url.split('__native_media/')[1]!
    const resolved = wfs.resolveMediaToken(token)
    assert.equal(resolved, sampleFile)

    const rangeResp = serveNativeMedia(
      new Request(url, { headers: { range: 'bytes=4-9' } }),
      resolved,
      { 'Cross-Origin-Resource-Policy': 'same-origin' },
    )
    assert.equal(rangeResp.status, 206)
    assert.equal(rangeResp.headers.get('content-range'), 'bytes 4-9/16')
    assert.equal(await rangeResp.text(), '456789')
  })
})
