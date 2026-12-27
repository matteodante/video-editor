// What `library.mjs` writes, read back by the desktop app's own code on a real folder.
import { spawn } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdir, mkdtemp, readdir, readFile, rename, rm, rmdir, symlink, utimes, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { WorkspaceFs } from '../../electron-main/src/workspace-fs'
import { createDefaultClassicTracks } from '@/features/timeline/utils/classic-tracks'
import { migrateProject } from '@/shared/projects/migrations'
import { createProject as appCreateProject, getAllProjects, getProject } from '@/infrastructure/storage/workspace-fs/projects'
import { listTrashedProjects, softDeleteProject } from '@/infrastructure/storage/workspace-fs/trash'
import { createMedia } from '@/infrastructure/storage/workspace-fs/media'
import { getMediaForProject } from '@/infrastructure/storage/workspace-fs/project-media'
import { getThumbnailsByMediaIds } from '@/infrastructure/storage/workspace-fs/thumbnails'
import { setWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import type { Project } from '@/types/project'
import type { MediaMetadata } from '@/types/storage'
// @ts-expect-error plain JavaScript module
import { handleLibraryCall } from '../src/library.mjs'

const VIDEO = {
  mediaType: 'video', mimeType: 'video/mp4', duration: 10, width: 3840, height: 2880, fps: 59.94005994005994,
  codec: 'hevc', bitrate: 90_000_000, audioCodec: 'aac', audioCodecSupported: true, audioChannels: 2, droneModel: null,
  frameRateIsConstant: true, minFps: 59.94, maxFps: 59.94, gopInterval: 1, keyframeTimestamps: [0, 1, 2],
}
const SONG = {
  mediaType: 'audio', mimeType: 'audio/wav', duration: 162.5, width: 0, height: 0, fps: 0, codec: null, bitrate: 2_304_000,
  audioCodec: 'pcm_s24le', audioCodecSupported: true, audioChannels: 2, droneModel: null, frameRateIsConstant: true,
  minFps: 0, maxFps: 0, gopInterval: 0, keyframeTimestamps: [],
}
const TINY_VIDEO = { ...VIDEO, width: 256, height: 144, fps: 24 }

let dir: string
let workspace: string
let clip: string
let song: string

const host = {
  editor: async (args: string[]) => {
    if (args[0] === 'thumbnail') await writeFile(args[args.indexOf('--out') + 1]!, 'picture')
    const file = args.at(-1)!
    return {
      stdout: JSON.stringify(
        file.endsWith('.txt')
          ? { mediaType: 'image', mimeType: '' }
          : file.endsWith('.wav')
            ? SONG
            : file.endsWith('tiny.mp4')
              ? TINY_VIDEO
              : VIDEO,
      ),
    }
  },
  applyCommands: async (projectPath: string, commands: Array<{ mediaId: string; path: string }>) => {
    const doc = JSON.parse(await readFile(projectPath, 'utf8'))
    for (const { mediaId, path: file } of commands) doc.media[mediaId] = file
    doc.revision += 1
    await writeFile(projectPath, JSON.stringify(doc))
    return { revision: doc.revision }
  },
  resolveProjectPath: async (p: string) => p,
}

async function call(name: string, args: Record<string, unknown>) {
  const result = await handleLibraryCall(name, args, host)
  return JSON.parse(result.content[0].text)
}

beforeEach(async () => {
  dir = await mkdtemp(path.join(tmpdir(), 'editor-library-'))
  workspace = path.join(dir, 'Projects')
  const fs = new WorkspaceFs({ userDataDir: path.join(dir, 'user'), cacheDir: path.join(dir, 'cache'), scheme: 'editor', defaultWorkspace: workspace })
  await fs.ensureInitialized()
  await writeFile(path.join(workspace, '.freecut-workspace.json'), JSON.stringify({ schemaVersion: '2.0', createdAt: 1 }))
  vi.stubGlobal('window', { editorHost: { workspace: fs } })
  setWorkspaceRoot(workspace)
  clip = path.join(dir, 'clip.mp4')
  song = path.join(dir, 'song.wav')
  await writeFile(clip, 'clip')
  await writeFile(song, 'song!')
})

afterEach(async () => {
  setWorkspaceRoot(null)
  vi.unstubAllGlobals()
  await rm(dir, { recursive: true, force: true })
})

test('a created project opens in the app with its files in the media panel', async () => {
  const made = await call('create_project', { name: 'Flight', files: [clip, song], workspace })
  expect(made).toMatchObject({ width: 3840, height: 2880, fps: 59.94005994005994 })

  const [listed] = await getAllProjects()
  expect(listed).toMatchObject({ id: made.projectId, name: 'Flight' })
  const { project, appliedMigrations, warnings } = migrateProject(listed!)
  expect({ appliedMigrations, warnings }).toEqual({ appliedMigrations: [], warnings: [] })
  expect(project.timeline?.tracks).toEqual(createDefaultClassicTracks())

  const media = await getMediaForProject(made.projectId)
  expect(media.map((m) => [m.fileName, m.mimeType, m.duration])).toEqual([
    ['clip.mp4', 'video/mp4', 10],
    ['song.wav', 'audio/wav', 162.5],
  ])
  expect((await getThumbnailsByMediaIds(media.map((m) => m.id))).size).toBe(1)
})

test('importing a file twice keeps one media entry, also when the app imported it first', async () => {
  const { mtime } = await utimes(clip, 1_700_000_000, 1_700_000_000).then(() => ({ mtime: 1_700_000_000_000 }))
  const appRecord = {
    id: 'app-media', storageType: 'path', filePath: clip, fileName: 'clip.mp4', fileSize: 4, fileLastModified: mtime, mimeType: 'video/mp4',
    duration: 10, width: 3840, height: 2880, fps: 30, codec: 'hevc', bitrate: 0, tags: [], createdAt: 1, updatedAt: 1,
  } as MediaMetadata
  await createMedia(appRecord)
  const { projectPath, projectId } = await call('create_project', { name: 'Flight', workspace })
  const first = await call('import_media', { files: [clip, song], projectPath })
  const again = await call('import_media', { files: [song, clip, song], projectPath })
  expect(first.media[0]).toMatchObject({ mediaId: 'app-media', alreadyInLibrary: true })
  expect(new Set(again.media.map((m: { mediaId: string }) => m.mediaId))).toEqual(new Set(first.media.map((m: { mediaId: string }) => m.mediaId)))
  expect(await getMediaForProject(projectId)).toHaveLength(2)
  expect(Object.values((await getProject(projectId))!.media ?? {})).toEqual([clip, song])
})

test('projects the app made stay listed, newest first', async () => {
  const old = { id: 'old', name: 'Old', description: '', metadata: { width: 1920, height: 1080, fps: 30 }, createdAt: 1, updatedAt: 1, duration: 0, schemaVersion: '2.1', revision: 1 } as unknown as Project
  await appCreateProject(old)
  const made = await call('create_project', { name: 'New', workspace })
  expect((await getAllProjects()).map((p) => p.id)).toEqual([made.projectId, 'old'])
  expect((await call('projects', { workspace })).projects.map((p: { name: string }) => p.name)).toEqual(['New', 'Old'])
})

test('a copied project keeps its timeline and the media ids it uses', async () => {
  const source = path.join(dir, 'cut.json')
  const timeline = { tracks: [{ id: 't', order: 0 }], items: [{ id: 'i', trackId: 't', type: 'video', mediaId: 'm_01', from: 0, durationInFrames: 10 }] }
  await writeFile(source, JSON.stringify({ schemaVersion: '2.1', id: 'x', name: 'x', revision: 40, metadata: { width: 1080, height: 1920, fps: 60 }, media: { m_01: 'clip.mp4' }, timeline }))
  const made = await call('create_project', { name: 'Copy', from: source, workspace })
  const project = (await getProject(made.projectId))!
  expect(project).toMatchObject({ name: 'Copy', revision: 1, metadata: { width: 1080, height: 1920, fps: 60 }, media: { m_01: clip }, timeline })
  expect((await getMediaForProject(made.projectId)).map((m) => m.id)).toEqual(['m_01'])

  // The same id for another file would show the wrong clip in one of the two projects.
  await writeFile(source, JSON.stringify({ schemaVersion: '2.1', metadata: { width: 1080, height: 1920, fps: 60 }, media: { m_01: song }, timeline }))
  await expect(call('create_project', { name: 'Clash', from: source, workspace })).rejects.toThrow(/"m_01" already names another file/)
})

test.each([
  ['a missing file', () => [clip, path.join(dir, 'gone.mp4')], /does not exist/],
  ['a file that is not media', () => [clip, path.join(dir, 'notes.txt')], /Not a video, audio or image/],
])('%s leaves the library as it was', async (_what, files, message) => {
  await writeFile(path.join(dir, 'notes.txt'), 'x')
  await expect(call('create_project', { name: 'Flight', files: files(), workspace })).rejects.toThrow(message)
  expect(await getAllProjects()).toEqual([])
  expect((await call('projects', { workspace })).projects).toEqual([])
})

test('a folder that is no library is refused', async () => {
  await expect(call('create_project', { name: 'Flight', workspace: dir })).rejects.toThrow(/Not a project library/)
})

test('concurrent project creations keep every project in index.json', async () => {
  const existing = { id: 'old', name: 'Old', description: '', metadata: { width: 1920, height: 1080, fps: 30 }, createdAt: 1, updatedAt: 1, duration: 0, schemaVersion: '2.1', revision: 1 } as unknown as Project
  await appCreateProject(existing)
  const created = await Promise.all(
    Array.from({ length: 5 }, (_, i) => call('create_project', { name: `Parallel ${i}`, workspace })),
  )
  const listed = (await getAllProjects()).map((p) => p.id)
  expect(new Set(listed)).toEqual(new Set(['old', ...created.map((c) => c.projectId)]))
})

test('a corrupt index.json is rebuilt from the project folders', async () => {
  const old = { id: 'old', name: 'Old', description: '', metadata: { width: 1920, height: 1080, fps: 30 }, createdAt: 1, updatedAt: 1, duration: 0, schemaVersion: '2.1', revision: 1 } as unknown as Project
  await appCreateProject(old)
  await writeFile(path.join(workspace, 'index.json'), '{not json')
  const made = await call('create_project', { name: 'Recovered', workspace })
  expect((await getAllProjects()).map((p) => p.id)).toEqual([made.projectId, 'old'])
})

test('import_media refuses a corrupt media-links.json before it changes anything', async () => {
  const made = await call('create_project', { name: 'Flight', files: [clip], workspace })
  const links = path.join(workspace, 'projects', made.projectId, 'media-links.json')
  await writeFile(links, '{"mediaIds": [{"id": "lost"')
  const before = { project: await readFile(made.projectPath, 'utf8'), media: await readdir(path.join(workspace, 'media')) }
  await expect(call('import_media', { files: [song], projectPath: made.projectPath })).rejects.toThrow(/Corrupt JSON at .*media-links\.json/)
  expect(await readFile(links, 'utf8')).toBe('{"mediaIds": [{"id": "lost"')
  expect(await readFile(made.projectPath, 'utf8')).toBe(before.project)
  expect(await readdir(path.join(workspace, 'media'))).toEqual(before.media)
})

test('a project that cannot be read is never dropped from index.json', async () => {
  const made = await call('create_project', { name: 'Locked', workspace })
  // A folder where the file should be fails to read on every system, root included.
  await rename(made.projectPath, `${made.projectPath}.away`)
  await mkdir(made.projectPath)
  const second = await call('create_project', { name: 'Second', workspace })
  await rmdir(made.projectPath)
  await rename(`${made.projectPath}.away`, made.projectPath)
  expect(new Set((await getAllProjects()).map((p) => p.id))).toEqual(new Set([made.projectId, second.projectId]))
})

test('a video smaller than the minimum canvas falls back to default dimensions unless explicit sizes are given', async () => {
  const tiny = path.join(dir, 'tiny.mp4')
  await writeFile(tiny, 'tiny')
  const made = await call('create_project', { name: 'Tiny', files: [tiny], workspace })
  expect(made).toMatchObject({ width: 1920, height: 1080, fps: 24 })
  await expect(call('create_project', { name: 'Bad', width: 256, workspace })).rejects.toThrow(/width/)
})

test('import_media into an invalid project file leaves media/ untouched', async () => {
  const made = await call('create_project', { name: 'Broken', workspace })
  await writeFile(made.projectPath, JSON.stringify({ schemaVersion: '1.0', id: made.projectId }))
  await expect(call('import_media', { files: [clip], projectPath: made.projectPath })).rejects.toThrow(/schemaVersion/)
  expect(await readdir(path.join(workspace, 'media')).catch(() => [])).toEqual([])
})

test('import_media re-probes a modified file while keeping its id, createdAt, and tags', async () => {
  await utimes(clip, 1_700_000_000, 1_700_000_000)
  const appRecord = {
    id: 'stable-id',
    storageType: 'path',
    filePath: clip,
    fileName: 'clip.mp4',
    fileSize: 4,
    fileLastModified: 1_700_000_000_000,
    mimeType: 'video/mp4',
    duration: 5,
    width: 1920,
    height: 1080,
    fps: 24,
    codec: 'avc',
    bitrate: 0,
    tags: ['hero', 'select'],
    createdAt: 12345,
    updatedAt: 12345,
  } as MediaMetadata
  await createMedia(appRecord)
  const { projectPath, projectId } = await call('create_project', { name: 'Refresh', workspace })

  // Unchanged file keeps old metadata and does not set refreshed.
  const first = await call('import_media', { files: [clip], projectPath })
  expect(first.media[0]).toMatchObject({
    mediaId: 'stable-id',
    alreadyInLibrary: true,
    durationSeconds: 5,
  })
  expect(first.media[0].refreshed).toBeUndefined()

  // Rewrite file with new size & mtime -> re-probes, keeps id/createdAt/tags, updates metadata/link/thumbnail.
  await writeFile(clip, 'longer-re-rendered-clip')
  await utimes(clip, 1_700_001_000, 1_700_001_000)
  const second = await call('import_media', { files: [clip], projectPath })
  expect(second.media[0]).toMatchObject({
    mediaId: 'stable-id',
    alreadyInLibrary: true,
    refreshed: true,
    durationSeconds: 10,
    width: 3840,
    height: 2880,
    fps: 59.94005994005994,
  })

  const [stored] = await getMediaForProject(projectId)
  expect(stored).toMatchObject({
    id: 'stable-id',
    createdAt: 12345,
    tags: ['hero', 'select'],
    duration: 10,
    width: 3840,
    height: 2880,
    fileSize: 'longer-re-rendered-clip'.length,
    fileLastModified: 1_700_001_000_000,
  })
  expect(stored?.thumbnailId).toBeTruthy()
  const link = JSON.parse(await readFile(path.join(workspace, 'media', 'stable-id', 'source.link.json'), 'utf8'))
  expect(link.fileSize).toBe('longer-re-rendered-clip'.length)
  expect(link.fileLastModified).toBe(1_700_001_000_000)
})

test('projects can inspect schema 2.1 folders without initializing them or following aliases', async () => {
  const root = path.join(dir, 'uninitialized')
  const folder = path.join(root, 'projects', 'p1')
  const file = path.join(folder, 'project.json')
  const doc = { schemaVersion: '2.1', id: 'p1', name: 'Flight', timeline: { items: [] } }
  await mkdir(folder, { recursive: true })
  await writeFile(file, JSON.stringify(doc))
  expect((await call('projects', { workspace: root })).projects).toMatchObject([{ projectPath: file, name: 'Flight' }])
  await expect(call('create_project', { workspace: root, name: 'New' })).rejects.toThrow(/Not a project library/)
  expect(await readdir(root)).toEqual(['projects'])
  await writeFile(file, JSON.stringify({ ...doc, id: '../outside' }))
  await expect(call('projects', { workspace: root })).rejects.toThrow(/Not a project library/)
  await writeFile(file, JSON.stringify(doc))
  const alias = path.join(dir, 'alias')
  await symlink(root, alias, 'junction')
  await expect(call('projects', { workspace: alias })).rejects.toThrow(/Not a project library/)
})

test('create_project initializes an explicitly named missing or empty workspace folder, while projects never does', async () => {
  const freshDir = path.join(dir, 'brand-new-library')
  const emptyDir = path.join(dir, 'empty-library')
  await mkdir(emptyDir)

  // `projects` must never create or initialize folders.
  await expect(call('projects', { workspace: freshDir })).rejects.toThrow(/Not a project library/)
  await expect(call('projects', { workspace: emptyDir })).rejects.toThrow(/Not a project library/)
  expect(await readdir(emptyDir)).toEqual([])

  // `EDITOR_WORKSPACE` without explicit `workspace` must also refuse a missing folder.
  const prevEnv = process.env.EDITOR_WORKSPACE
  process.env.EDITOR_WORKSPACE = freshDir
  try {
    await expect(call('create_project', { name: 'EnvOnly' })).rejects.toThrow(/Not a project library/)
  } finally {
    if (prevEnv === undefined) delete process.env.EDITOR_WORKSPACE
    else process.env.EDITOR_WORKSPACE = prevEnv
  }

  // Failed create_project (bad media) leaves the missing folder uncreated.
  await expect(
    call('create_project', { name: 'Fail', files: [path.join(dir, 'missing.mp4')], workspace: freshDir }),
  ).rejects.toThrow(/does not exist/)
  await expect(readdir(freshDir)).rejects.toThrow()

  // Explicit missing folder is initialized with schemaVersion 2.0 marker and readable by the app.
  const made1 = await call('create_project', { name: 'Fresh', files: [clip], workspace: freshDir })
  const marker1 = JSON.parse(await readFile(path.join(freshDir, '.freecut-workspace.json'), 'utf8'))
  expect(marker1.schemaVersion).toBe('2.0')
  expect(typeof marker1.createdAt).toBe('number')
  expect((await call('projects', { workspace: freshDir })).projects.map((p: { projectId: string }) => p.projectId)).toEqual([
    made1.projectId,
  ])

  // Explicit empty folder is also initialized cleanly.
  const made2 = await call('create_project', { name: 'FromEmpty', workspace: emptyDir })
  const marker2 = JSON.parse(await readFile(path.join(emptyDir, '.freecut-workspace.json'), 'utf8'))
  expect(marker2.schemaVersion).toBe('2.0')
  expect((await call('projects', { workspace: emptyDir })).projects.map((p: { projectId: string }) => p.projectId)).toEqual([
    made2.projectId,
  ])
})

test('trash_project and restore_project round-trip with the app workspace-fs trash implementation', async () => {
  const made = await call('create_project', { name: 'Coastal Run', files: [clip], workspace })
  const beforeDefault = await call('projects', { workspace })
  expect(beforeDefault.projects).toHaveLength(1)
  expect(Object.keys(beforeDefault.projects[0]).sort()).toEqual([
    'fps',
    'height',
    'name',
    'projectId',
    'projectPath',
    'updatedAt',
    'width',
  ])

  // Trash via MCP -> app hides it from active projects and lists it in trash with identical marker format.
  const trashed = await call('trash_project', { projectPath: made.projectPath })
  expect(trashed).toMatchObject({
    projectId: made.projectId,
    name: 'Coastal Run',
    projectPath: made.projectPath,
    trashed: true,
    alreadyTrashed: false,
  })
  expect(Number.isNaN(Date.parse(trashed.deletedAt))).toBe(false)

  const markerPath = path.join(path.dirname(made.projectPath), '.freecut-trashed.json')
  const rawMarker = JSON.parse(await readFile(markerPath, 'utf8'))
  expect(rawMarker).toEqual({
    deletedAt: Date.parse(trashed.deletedAt),
    originalName: 'Coastal Run',
  })

  // Project and media files are never deleted.
  expect(existsSync(made.projectPath)).toBe(true)
  expect(existsSync(clip)).toBe(true)
  expect(await getAllProjects()).toEqual([])
  expect(await getProject(made.projectId)).toBeUndefined()
  const indexAfterTrash = JSON.parse(await readFile(path.join(workspace, 'index.json'), 'utf8'))
  expect(indexAfterTrash.projects).toEqual([])

  const appTrashed = await listTrashedProjects()
  expect(appTrashed).toEqual([
    { id: made.projectId, marker: { deletedAt: rawMarker.deletedAt, originalName: 'Coastal Run' } },
  ])

  const mcpActive = await call('projects', { workspace })
  expect(mcpActive.projects).toEqual([])
  const mcpTrashed = await call('projects', { workspace, trashed: true })
  expect(mcpTrashed.projects).toHaveLength(1)
  expect(mcpTrashed.projects[0]).toMatchObject({
    projectId: made.projectId,
    name: 'Coastal Run',
    projectPath: made.projectPath,
    deletedAt: trashed.deletedAt,
  })

  // Restore via MCP -> marker removed, index rebuilt, app sees project again.
  const restored = await call('restore_project', { projectPath: made.projectPath })
  expect(restored).toEqual({
    projectId: made.projectId,
    name: 'Coastal Run',
    projectPath: made.projectPath,
    restored: true,
    wasTrashed: true,
  })
  expect(existsSync(markerPath)).toBe(false)
  expect((await getAllProjects()).map((p) => p.id)).toEqual([made.projectId])
  expect((await getProject(made.projectId))?.name).toBe('Coastal Run')
  expect(await listTrashedProjects()).toEqual([])
  expect((await call('projects', { workspace, trashed: true })).projects).toEqual([])
  expect(await call('projects', { workspace })).toEqual(beforeDefault)

  // Reverse direction: trashed by the app, listed and restored via MCP (accepting the project folder too).
  const appMarker = await softDeleteProject(made.projectId)
  const listedAfterAppTrash = await call('projects', { workspace, trashed: true })
  expect(listedAfterAppTrash.projects).toHaveLength(1)
  expect(listedAfterAppTrash.projects[0].deletedAt).toBe(new Date(appMarker.deletedAt).toISOString())

  const restoredByDir = await call('restore_project', { projectPath: path.dirname(made.projectPath) })
  expect(restoredByDir.restored).toBe(true)
  expect((await getAllProjects()).map((p) => p.id)).toEqual([made.projectId])
})

test('trash_project keeps the first marker when already trashed, and restore_project reports not-trashed', async () => {
  const made = await call('create_project', { name: 'Idempotent', workspace })
  const notTrashed = await call('restore_project', { projectPath: made.projectPath })
  expect(notTrashed).toMatchObject({
    projectId: made.projectId,
    projectPath: made.projectPath,
    restored: false,
    wasTrashed: false,
  })
  expect(notTrashed.message).toMatch(/not in the trash/i)

  const markerPath = path.join(path.dirname(made.projectPath), '.freecut-trashed.json')
  const firstMarker = { deletedAt: 1_700_000_000_000, originalName: 'Original Title' }
  await writeFile(markerPath, JSON.stringify(firstMarker, null, 2))

  const second = await call('trash_project', { projectPath: made.projectPath })
  expect(second).toMatchObject({
    projectId: made.projectId,
    name: 'Original Title',
    trashed: true,
    alreadyTrashed: true,
    deletedAt: new Date(firstMarker.deletedAt).toISOString(),
  })
  expect(JSON.parse(await readFile(markerPath, 'utf8'))).toEqual(firstMarker)
})

test('trash_project and restore_project refuse paths outside a library, missing project.json, and EDITOR_PROJECT fallback', async () => {
  const standalone = path.join(dir, 'standalone', 'project.json')
  await mkdir(path.dirname(standalone), { recursive: true })
  await writeFile(standalone, JSON.stringify({ schemaVersion: '2.1', id: 's1', name: 'Standalone' }))

  await expect(call('trash_project', { projectPath: standalone })).rejects.toThrow(/not in a project library/)
  await expect(call('restore_project', { projectPath: standalone })).rejects.toThrow(/not in a project library/)
  await expect(call('trash_project', { projectPath: path.dirname(standalone) })).rejects.toThrow(/not in a project library/)

  const made = await call('create_project', { name: 'Explicit Only', workspace })
  const prevEnv = process.env.EDITOR_PROJECT
  process.env.EDITOR_PROJECT = made.projectPath
  try {
    await expect(call('trash_project', {})).rejects.toThrow(/projectPath.*required/i)
    await expect(call('restore_project', {})).rejects.toThrow(/projectPath.*required/i)
  } finally {
    if (prevEnv === undefined) delete process.env.EDITOR_PROJECT
    else process.env.EDITOR_PROJECT = prevEnv
  }
  expect(await getAllProjects()).toHaveLength(1)

  const purgedPath = path.join(workspace, 'projects', 'purged-id', 'project.json')
  await expect(call('restore_project', { projectPath: purgedPath })).rejects.toThrow(/does not exist/)
  await expect(call('trash_project', { projectPath: purgedPath })).rejects.toThrow(/does not exist/)
})

test('trash_project refuses a project open in the desktop app (live PID) but allows a stale dead PID marker', async () => {
  const made = await call('create_project', { name: 'Open Project', workspace })
  const openMarker = path.join(path.dirname(made.projectPath), '.project-open.json')
  const trashMarker = path.join(path.dirname(made.projectPath), '.freecut-trashed.json')

  await writeFile(openMarker, JSON.stringify({ pid: process.pid, projectId: made.projectId, openedAt: Date.now() }))
  await expect(call('trash_project', { projectPath: made.projectPath })).rejects.toThrow(
    new RegExp(`open in the desktop app.*PID ${process.pid}`, 'i'),
  )
  expect(existsSync(trashMarker)).toBe(false)
  expect((await getAllProjects()).map((p) => p.id)).toEqual([made.projectId])

  const deadPid = await new Promise<number>((resolve, reject) => {
    const child = spawn(process.execPath, ['-e', 'process.exit(0)'], { stdio: 'ignore' })
    child.on('error', reject)
    child.on('exit', () => resolve(child.pid!))
  })
  await writeFile(openMarker, JSON.stringify({ pid: deadPid, projectId: made.projectId, openedAt: 1 }))
  const trashed = await call('trash_project', { projectPath: made.projectPath })
  expect(trashed.trashed).toBe(true)
  expect(existsSync(trashMarker)).toBe(true)
})

test('trash_project refuses a project whose open marker is damaged and a folder that links out of the library', async () => {
  const made = await call('create_project', { name: 'Half Written', workspace })
  const folder = path.dirname(made.projectPath)
  await writeFile(path.join(folder, '.project-open.json'), '{"pid":')
  await expect(call('trash_project', { projectPath: made.projectPath })).rejects.toThrow(/Cannot tell whether/)
  expect(existsSync(path.join(folder, '.freecut-trashed.json'))).toBe(false)

  const outside = path.join(workspace, 'outside')
  await mkdir(outside)
  await writeFile(path.join(outside, 'project.json'), JSON.stringify({ schemaVersion: '2.1', id: 'outside', name: 'Outside' }))
  const link = path.join(workspace, 'projects', 'linked')
  await symlink(outside, link, 'junction')
  await expect(call('trash_project', { projectPath: link })).rejects.toThrow(/link to a folder outside/)
  expect(existsSync(path.join(outside, '.freecut-trashed.json'))).toBe(false)
})

test('projects({ trashed: true }) sorts newest deletion first and survives a corrupt marker', async () => {
  const older = await call('create_project', { name: 'Alpha Old', workspace })
  const newer = await call('create_project', { name: 'Beta New', workspace })
  const broken = await call('create_project', { name: 'Gamma Corrupt', workspace })
  const active = await call('create_project', { name: 'Delta Active', workspace })

  await writeFile(
    path.join(path.dirname(older.projectPath), '.freecut-trashed.json'),
    JSON.stringify({ deletedAt: 1_700_000_000_000, originalName: 'Alpha Old' }),
  )
  await writeFile(
    path.join(path.dirname(newer.projectPath), '.freecut-trashed.json'),
    JSON.stringify({ deletedAt: 1_700_100_000_000, originalName: 'Beta New' }),
  )
  const brokenMarker = path.join(path.dirname(broken.projectPath), '.freecut-trashed.json')
  await writeFile(brokenMarker, '{not valid json')
  await utimes(brokenMarker, 1_699_000_000, 1_699_000_000)

  const listed = await call('projects', { workspace, trashed: true })
  expect(listed.projects.map((p: { projectId: string }) => p.projectId)).toEqual([
    newer.projectId,
    older.projectId,
    broken.projectId,
  ])
  expect(listed.projects[0]).toMatchObject({
    projectId: newer.projectId,
    name: 'Beta New',
    projectPath: newer.projectPath,
    deletedAt: new Date(1_700_100_000_000).toISOString(),
  })
  expect(listed.projects[2]).toMatchObject({
    projectId: broken.projectId,
    name: 'Gamma Corrupt',
    projectPath: broken.projectPath,
    corruptMarker: true,
  })
  expect(Number.isNaN(Date.parse(listed.projects[2].deletedAt))).toBe(false)

  // Filter works with trashed: true, and default list only includes active projects.
  const filtered = await call('projects', { workspace, trashed: true, filter: 'beta' })
  expect(filtered.projects.map((p: { projectId: string }) => p.projectId)).toEqual([newer.projectId])
  expect((await call('projects', { workspace })).projects.map((p: { projectId: string }) => p.projectId)).toEqual([
    active.projectId,
  ])
})
