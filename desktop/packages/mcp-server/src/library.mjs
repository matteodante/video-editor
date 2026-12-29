// The project library the desktop app shows on its home page: `index.json`, `projects/<id>/` and `media/<id>/`.
// The app defines the format (`editor-ui/src/infrastructure/storage/workspace-fs`); `test/library.test.ts` reads what is
// written here back through the app's own code.
import crypto from 'node:crypto'
import { existsSync } from 'node:fs'
import * as fs from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'

const FORMAT_VERSION = '1.0'
const MARKER = '.freecut-workspace.json'
const TRASHED = '.freecut-trashed.json'
const OPEN_PROJECT_MARKER = '.project-open.json'
const DEFAULT_CANVAS = { width: 1920, height: 1080, fps: 30 }
const THUMBNAIL_WIDTH = 320
const ID_CHARS = '0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ'
const BUSY_RETRY_DELAYS_MS = [15, 30, 60, 100, 150]
const LOCK_STALE_MS = 30_000
const LOCK_TIMEOUT_MS = 5_000

const sameFsPath = (a, b) =>
  typeof a === 'string' && typeof b === 'string' && (process.platform === 'win32' ? a.toLowerCase() === b.toLowerCase() : a === b)

async function retryOnBusy(fn) {
  for (let attempt = 0; ; attempt += 1) {
    try {
      return await fn()
    } catch (err) {
      if ((err?.code !== 'EBUSY' && err?.code !== 'EPERM') || attempt >= BUSY_RETRY_DELAYS_MS.length) throw err
      await new Promise((r) => setTimeout(r, BUSY_RETRY_DELAYS_MS[attempt]))
    }
  }
}

async function withFileLock(targetFile, fn) {
  const lockPath = `${targetFile}.lock`
  await fs.mkdir(path.dirname(lockPath), { recursive: true })
  const deadline = Date.now() + LOCK_TIMEOUT_MS
  let handle = null
  while (!handle) {
    try {
      handle = await fs.open(lockPath, 'wx')
    } catch (err) {
      if (err.code !== 'EEXIST') throw err
      const stat = await fs.stat(lockPath).catch(() => null)
      if (stat && Date.now() - stat.mtimeMs > LOCK_STALE_MS) {
        await retryOnBusy(() => fs.rm(lockPath, { force: true })).catch(() => {})
        continue
      }
      if (Date.now() >= deadline) throw new Error(`Timed out waiting for library lock: ${lockPath}`)
      await new Promise((r) => setTimeout(r, 15))
    }
  }
  try {
    return await fn()
  } finally {
    await handle.close().catch(() => {})
    await retryOnBusy(() => fs.rm(lockPath, { force: true })).catch(() => {})
  }
}

const WORKSPACE_ARG = {
  type: 'string',
  description: "The library's folder (defaults to EDITOR_WORKSPACE, then to the folder the desktop app uses)",
}

export const LIBRARY_TOOLS = [
  {
    name: 'projects',
    title: "List the projects of the app's library",
    description:
      "List the projects of the desktop app's library, newest first, with each one's `projectPath` for `run`, `frame` and `export`. Pass `trashed: true` to list trashed projects instead (newest deletion first).",
    inputSchema: {
      type: 'object',
      properties: {
        filter: { type: 'string', description: 'Only projects whose name contains this text (case ignored)' },
        trashed: { type: 'boolean', description: 'List only trashed projects, newest deletion first (default false)' },
        workspace: WORKSPACE_ARG,
      },
    },
  },
  {
    name: 'create_project',
    title: "Create a project in the app's library",
    description:
      "Create a project in the desktop app's library, optionally from an existing project.json and with media files linked to it. If `workspace` explicitly names a missing or empty folder, it is initialized as a new project library. Without width, height and fps the canvas follows the first video. Returns the `projectPath` to edit with `run`.",
    inputSchema: {
      type: 'object',
      properties: {
        name: { type: 'string', description: 'Project name, as the app shows it' },
        files: { type: 'array', items: { type: 'string' }, description: 'Media files to link to the new project (see `import_media`)' },
        from: { type: 'string', description: 'Path to a schema 2.1 project.json to copy: its timeline, settings and media' },
        width: { type: 'number', description: 'Canvas width, 320 to 7680' },
        height: { type: 'number', description: 'Canvas height, 240 to 4320' },
        fps: { type: 'number', description: 'Timeline frames per second, 1 to 240 (fractions such as 59.94005994005994 are kept)' },
        description: { type: 'string', description: 'Optional description' },
        workspace: WORKSPACE_ARG,
      },
      required: ['name'],
    },
  },
  {
    name: 'import_media',
    title: 'Link media files to a project of the library',
    description:
      'Link video, audio or image files to a project of the library, so they appear in its media panel and their `mediaId` can be used by `run`. Files stay where they are. A file the library already knows keeps its `mediaId`.',
    inputSchema: {
      type: 'object',
      properties: {
        projectPath: { type: 'string', description: 'Path to a library project.json (optional if EDITOR_PROJECT is set)' },
        files: { type: 'array', items: { type: 'string' }, description: 'Paths of the media files' },
      },
      required: ['files'],
    },
  },
  {
    name: 'trash_project',
    title: 'Move a library project to the trash',
    description:
      "Move a project of the desktop app's library to the trash without deleting any project or media files. Refuses paths outside a library or projects open in the desktop app. The app purges trashed projects after 30 days.",
    inputSchema: {
      type: 'object',
      properties: {
        projectPath: {
          type: 'string',
          description: 'Path to a library project.json or its project folder (must be explicit; does not fall back to EDITOR_PROJECT)',
        },
      },
      required: ['projectPath'],
    },
  },
  {
    name: 'restore_project',
    title: 'Restore a trashed project in the library',
    description:
      "Restore a trashed project of the desktop app's library so it appears in the library again.",
    inputSchema: {
      type: 'object',
      properties: {
        projectPath: {
          type: 'string',
          description: 'Path to a library project.json or its project folder (must be explicit; does not fall back to EDITOR_PROJECT)',
        },
      },
      required: ['projectPath'],
    },
  },
]

function isProcessAlive(pid) {
  if (!Number.isInteger(pid) || pid <= 0) return false
  try {
    process.kill(pid, 0)
    return true
  } catch (err) {
    return err?.code === 'EPERM'
  }
}

/**
 * Returns the live desktop app PID owning `.project-open.json`, or null. The app may be writing the marker right now:
 * with `strict`, one that cannot be read is an error instead of a project that is not open.
 */
export async function readOpenProjectPid(projectPath, { removeStale = false, strict = false } = {}) {
  const markerPath = path.join(path.dirname(projectPath), OPEN_PROJECT_MARKER)
  try {
    const marker = await readJson(markerPath)
    if (!marker) return null
    if (isProcessAlive(marker.pid)) return marker.pid
  } catch (err) {
    if (strict) throw new Error(`Cannot tell whether the project is open in the desktop app: ${err.message}`)
    // Corrupt marker counts as stale.
    if (!(err instanceof CorruptJsonError)) return null
  }
  if (removeStale) {
    await fs.rm(markerPath, { force: true }).catch(() => {})
  }
  return null
}

class CorruptJsonError extends Error {}

/** A corrupt file counts as missing; one that cannot be read right now does not. */
const skipCorrupt = (err) => {
  if (err instanceof CorruptJsonError) return null
  throw err
}

async function readJson(file) {
  let text
  try {
    text = await retryOnBusy(() => fs.readFile(file, 'utf8'))
  } catch (err) {
    if (err.code === 'ENOENT') return null
    throw err
  }
  try {
    return JSON.parse(text)
  } catch (err) {
    throw new CorruptJsonError(`Corrupt JSON at ${file}: ${err.message}`)
  }
}

async function writeJson(file, value) {
  await fs.mkdir(path.dirname(file), { recursive: true })
  const tmp = `${file}.${process.pid}-${crypto.randomBytes(3).toString('hex')}.tmp`
  try {
    await fs.writeFile(tmp, JSON.stringify(value, null, 2), 'utf8')
    await retryOnBusy(() => fs.rename(tmp, file))
  } catch (err) {
    await fs.rm(tmp, { force: true }).catch(() => {})
    throw err
  }
}

function appDataDir() {
  if (process.platform === 'darwin') return path.join(os.homedir(), 'Library', 'Application Support')
  if (process.platform === 'win32') return process.env.APPDATA || path.join(os.homedir(), 'AppData', 'Roaming')
  return process.env.XDG_CONFIG_HOME || path.join(os.homedir(), '.config')
}

async function appWorkspace(appTitle) {
  const config = await readJson(path.join(appDataDir(), appTitle, 'workspace-config.json')).catch(() => null)
  if (typeof config?.activePath === 'string' && existsSync(config.activePath)) return config.activePath
  return path.join(os.homedir(), 'Documents', `${appTitle} Projects`)
}

const WORKSPACE_SCHEMA_VERSION = '2.0'

async function resolveWorkspace(explicit, { allowInit = false } = {}) {
  const hasExplicit = typeof explicit === 'string' && explicit.trim().length > 0
  const named = hasExplicit ? explicit : process.env.EDITOR_WORKSPACE
  const root = named
    ? path.resolve(named)
    : process.env.EDITOR_APP_TITLE
      ? await appWorkspace(process.env.EDITOR_APP_TITLE)
      : null
  if (!root) {
    throw new Error('No project library: pass `workspace` or set EDITOR_WORKSPACE.')
  }
  if (existsSync(path.join(root, MARKER))) {
    return { root, needsInit: false }
  }
  // Discover existing projects without initializing the folder. Mutations
  // still require a marker or a new, explicitly selected empty directory.
  if (!allowInit && hasExplicit && await isUninitializedLibrary(root)) {
    return { root, needsInit: false }
  }
  if (allowInit && hasExplicit) {
    let stat = null
    try {
      stat = await fs.stat(root)
    } catch (err) {
      if (err.code !== 'ENOENT') throw err
    }
    if (!stat) {
      return { root, needsInit: true }
    }
    if (stat.isDirectory()) {
      const entries = await fs.readdir(root)
      if (entries.length === 0) {
        return { root, needsInit: true }
      }
    }
  }
  throw new Error(`Not a project library: ${root} (the desktop app sets one up the first time it opens the folder).`)
}

const projectFile = (root, id) => path.join(root, 'projects', id, 'project.json')
const trashedMarkerFile = (root, id) => path.join(root, 'projects', id, TRASHED)
const linksFile = (root, id) => path.join(root, 'projects', id, 'media-links.json')
const metadataFile = (root, id) => path.join(root, 'media', id, 'metadata.json')

/** The library a project.json belongs to, or null when it is a file of its own. */
function libraryOf(projectPath) {
  const dir = path.dirname(projectPath)
  const root = path.dirname(path.dirname(dir))
  const isLibrary =
    sameFsPath(path.basename(projectPath), 'project.json') &&
    sameFsPath(path.basename(path.dirname(dir)), 'projects') &&
    existsSync(path.join(root, MARKER))
  return isLibrary ? { root, id: path.basename(dir) } : null
}

async function isUninitializedLibrary(root) {
  const stat = file => fs.lstat(file).catch(err => {
    if (err.code !== 'ENOENT') throw err
    return null
  })
  const projects = path.join(root, 'projects')
  if (!(await stat(root))?.isDirectory() || !(await stat(projects))?.isDirectory()) return false
  let found = false
  for (const id of await listDirs(projects)) {
    const file = projectFile(root, id)
    const info = await stat(file)
    if ((await stat(trashedMarkerFile(root, id)))?.isSymbolicLink()) return false
    if (!info) continue
    if (!info.isFile()) return false
    const doc = await readJson(file).catch(skipCorrupt)
    if (!doc) continue
    if (doc.id !== id || doc.schemaVersion !== '2.1' || !doc.timeline) return false
    found = true
  }
  return found
}

async function listDirs(dir) {
  try {
    return (await fs.readdir(dir, { withFileTypes: true })).filter((e) => e.isDirectory()).map((e) => e.name)
  } catch (err) {
    if (err.code === 'ENOENT') return []
    throw err
  }
}

/** `unreadable(id)` stands in for a project whose file cannot be read right now. */
async function readProjects(root, unreadable = () => null) {
  const projects = []
  for (const id of await listDirs(path.join(root, 'projects'))) {
    if (existsSync(path.join(root, 'projects', id, TRASHED))) continue
    const doc = await readJson(projectFile(root, id)).catch(skipCorrupt).catch(() => unreadable(id))
    if (doc) projects.push({ ...doc, id: doc.id ?? id })
  }
  return projects.sort((a, b) => (b.updatedAt ?? 0) - (a.updatedAt ?? 0))
}

/** The app reads its home page from this index and scans the folders only when it lists nothing. */
async function refreshIndex(root) {
  const file = path.join(root, 'index.json')
  await withFileLock(file, async () => {
    const listed = (await readJson(file).catch(skipCorrupt))?.projects ?? []
    const projects = await readProjects(root, (id) => listed.find((entry) => entry.id === id))
    const entries = projects.map(({ id, name, updatedAt }) => ({
      id,
      name: name ?? '',
      updatedAt: updatedAt ?? 0,
    }))
    await writeJson(file, { version: FORMAT_VERSION, updatedAt: Date.now(), projects: entries })
  })
}

async function readLinks(root, projectId) {
  const links = await readJson(linksFile(root, projectId))
  return Array.isArray(links?.mediaIds) ? links : { version: FORMAT_VERSION, mediaIds: [] }
}

async function linkMedia(root, projectId, mediaIds) {
  if (mediaIds.length === 0) return
  const file = linksFile(root, projectId)
  await withFileLock(file, async () => {
    const links = await readLinks(root, projectId)
    const known = new Set(links.mediaIds.map((entry) => entry.id))
    const added = mediaIds.filter((id) => !known.has(id))
    if (added.length === 0) return
    const addedAt = Date.now()
    await writeJson(file, { ...links, mediaIds: [...links.mediaIds, ...added.map((id) => ({ id, addedAt }))] })
  })
}

async function readLibraryMedia(root) {
  const records = []
  for (const id of await listDirs(path.join(root, 'media'))) {
    const record = await readJson(metadataFile(root, id)).catch(skipCorrupt)
    if (record) records.push(record)
  }
  return records
}

async function statFile(filePath) {
  let stat = null
  try {
    stat = await fs.stat(filePath)
  } catch (err) {
    if (err.code !== 'ENOENT') throw err
  }
  if (!stat) throw new Error(`Media file does not exist: ${filePath}`)
  if (stat.isDirectory()) throw new Error(`${filePath} is a folder, not a media file`)
  if (!stat.isFile()) throw new Error(`Media path is not a file: ${filePath}`)
  return { filePath, fileName: path.basename(filePath), fileSize: stat.size, fileLastModified: Math.trunc(stat.mtimeMs) }
}

const isSameFile = (record, file) =>
  sameFsPath(record.filePath, file.filePath) ||
  (record.fileName === file.fileName &&
    record.fileSize === file.fileSize &&
    Math.trunc(record.fileLastModified ?? 0) === file.fileLastModified)

const isFileChanged = (record, file) =>
  record.fileSize !== file.fileSize ||
  Math.trunc(record.fileLastModified ?? 0) !== file.fileLastModified

function mediaRecord(id, file, probed) {
  const now = Date.now()
  const record = {
    id,
    storageType: 'path',
    ...file,
    mimeType: probed.mimeType,
    duration: probed.duration,
    width: probed.width,
    height: probed.height,
    fps: 30,
    codec: 'unknown',
    bitrate: 0,
    audioCodecSupported: true,
    videoCodecSupported: true,
    tags: [],
    createdAt: now,
    updatedAt: now,
  }
  if (probed.mediaType === 'audio') {
    return {
      ...record,
      codec: probed.audioCodec ?? 'unknown',
      bitrate: probed.bitrate,
      ...(probed.audioChannels && { audioChannels: probed.audioChannels }),
    }
  }
  if (probed.mediaType !== 'video') return record
  const fps = probed.fps || 30
  return {
    ...record,
    fps,
    frameRateMetrics: {
      underlyingFrameRate: probed.fps || null,
      bestGuessFrameRate: fps,
      minFrameRate: probed.minFps || fps,
      maxFrameRate: probed.maxFps || fps,
      averageFrameRate: fps,
      medianFrameRate: fps,
      frameRateIsConstant: probed.frameRateIsConstant,
      probedPacketCount: probed.keyframeTimestamps.length,
    },
    codec: probed.codec ?? 'unknown',
    bitrate: probed.bitrate,
    ...(probed.audioCodec && { audioCodec: probed.audioCodec }),
    ...(probed.audioChannels && { audioChannels: probed.audioChannels }),
    audioCodecSupported: probed.audioCodecSupported,
    ...(probed.droneModel && { droneModel: probed.droneModel }),
    keyframeTimestamps: probed.keyframeTimestamps,
    ...(probed.gopInterval > 0 && { gopInterval: probed.gopInterval }),
  }
}

async function writeThumbnail(root, id, file, probed, editor) {
  if (probed.mediaType !== 'video' && probed.mimeType !== 'image/svg+xml') return undefined
  const aspect = probed.width > 0 && probed.height > 0 ? probed.height / probed.width : 9 / 16
  const height = Math.max(2, Math.round(THUMBNAIL_WIDTH * aspect))
  const at = Math.min(1, Math.max(0, (probed.duration ?? 0) / 2))
  const out = path.join(root, 'media', id, 'thumbnail.jpg')
  try {
    await fs.mkdir(path.dirname(out), { recursive: true })
    await editor(['thumbnail', file.filePath, '--at', String(at), '--width', String(THUMBNAIL_WIDTH), '--height', String(height), '--out', out])
    return crypto.randomUUID()
  } catch {
    return undefined
  }
}

const IMPORT_CONCURRENCY = 4

async function mapWithConcurrency(items, limit, fn) {
  if (items.length === 0) return []
  const results = new Array(items.length)
  let nextIdx = 0
  let failed = false
  const workers = Array.from({ length: Math.min(limit, items.length) }, async () => {
    while (!failed) {
      const idx = nextIdx++
      if (idx >= items.length) return
      try {
        results[idx] = await fn(items[idx], idx)
      } catch (err) {
        failed = true
        throw err
      }
    }
  })
  await Promise.all(workers)
  return results
}

/**
 * Reads every file and decides its id, writing nothing, so one bad path leaves the library as it was.
 * `wanted` entries carry an `id` when a copied timeline already refers to it.
 */
async function planMedia(root, wanted, editor) {
  const library = await readLibraryMedia(root)
  const files = await mapWithConcurrency(wanted, IMPORT_CONCURRENCY, ({ filePath }) => statFile(filePath))

  const slots = []
  const probeJobs = []
  const pendingById = new Map()
  for (let i = 0; i < wanted.length; i += 1) {
    const { id, filePath } = wanted[i]
    const file = files[i]
    const knownIdx = library.findIndex((record) => (id ? record.id === id : isSameFile(record, file)))
    const known = knownIdx >= 0 ? library[knownIdx] : null
    if (known && !isSameFile(known, file)) {
      throw new Error(`Media id "${id}" already names another file in this library: ${known.filePath ?? known.fileName}`)
    }
    if (known) {
      if (pendingById.has(known.id)) {
        slots.push({ kind: 'batch-dup', id: known.id, file })
      } else if (isFileChanged(known, file)) {
        const slot = { kind: 'refresh', id: known.id, filePath, file, known }
        library[knownIdx] = { ...known, ...file }
        pendingById.set(known.id, slot)
        slots.push(slot)
        probeJobs.push(slot)
      } else if (known.mimeType === 'image/svg+xml') {
        const slot = { kind: 'known-svg', id: known.id, filePath, file, known }
        pendingById.set(known.id, slot)
        slots.push(slot)
        probeJobs.push(slot)
      } else {
        slots.push({ kind: 'known', file, known })
      }
    } else {
      const assignedId = id ?? crypto.randomUUID()
      const placeholder = { id: assignedId, ...file }
      library.push(placeholder)
      const slot = { kind: 'new', id: assignedId, filePath, file, placeholder }
      pendingById.set(assignedId, slot)
      slots.push(slot)
      probeJobs.push(slot)
    }
  }

  await mapWithConcurrency(probeJobs, IMPORT_CONCURRENCY, async (slot) => {
    const probed = JSON.parse((await editor(['probe', '--record', slot.filePath])).stdout)
    if (slot.kind !== 'known-svg' && !probed.mimeType) {
      throw new Error(`Not a video, audio or image file the app can import: ${slot.filePath}`)
    }
    slot.probed = probed
  })

  const resolvedById = new Map()
  for (const slot of probeJobs) {
    const warnings = Array.isArray(slot.probed?.warnings) ? slot.probed.warnings : []
    if (slot.kind === 'known-svg') {
      resolvedById.set(slot.id, { record: slot.known, warnings })
      continue
    }
    if (slot.kind === 'refresh') {
      const refreshedRecord = {
        ...mediaRecord(slot.known.id, slot.file, slot.probed),
        createdAt: slot.known.createdAt ?? Date.now(),
        tags: Array.isArray(slot.known.tags) ? slot.known.tags : [],
      }
      resolvedById.set(slot.id, { record: refreshedRecord, probed: slot.probed, warnings })
      continue
    }
    const record = mediaRecord(slot.id, slot.file, slot.probed)
    resolvedById.set(slot.id, { record, probed: slot.probed, warnings })
  }

  const planned = []
  for (const slot of slots) {
    if (slot.kind === 'known') {
      planned.push({ file: slot.file, record: slot.known, alreadyInLibrary: true, refreshed: false, warnings: [] })
      continue
    }
    if (slot.kind === 'known-svg') {
      const resolved = resolvedById.get(slot.id)
      planned.push({ file: slot.file, record: resolved.record, alreadyInLibrary: true, refreshed: false, warnings: resolved.warnings })
      continue
    }
    if (slot.kind === 'refresh') {
      const resolved = resolvedById.get(slot.id)
      planned.push({ file: slot.file, probed: resolved.probed, record: resolved.record, alreadyInLibrary: true, refreshed: true, warnings: resolved.warnings })
      continue
    }
    if (slot.kind === 'batch-dup') {
      const resolved = resolvedById.get(slot.id)
      const warnings = resolved.record.mimeType === 'image/svg+xml' ? resolved.warnings : []
      planned.push({ file: slot.file, record: resolved.record, alreadyInLibrary: true, refreshed: false, warnings })
      continue
    }
    const resolved = resolvedById.get(slot.id)
    planned.push({ file: slot.file, probed: resolved.probed, record: resolved.record, alreadyInLibrary: false, refreshed: false, warnings: resolved.warnings })
  }
  return planned
}

async function writeMedia(root, planned, editor) {
  const pendingById = new Map()
  for (const entry of planned) {
    if ((!entry.alreadyInLibrary || entry.refreshed) && !pendingById.has(entry.record.id)) {
      pendingById.set(entry.record.id, entry)
    }
  }
  await mapWithConcurrency([...pendingById.values()], IMPORT_CONCURRENCY, async ({ file, probed, record }) => {
    const thumbnailId = await writeThumbnail(root, record.id, file, probed, editor)
    await writeJson(metadataFile(root, record.id), { ...record, ...(thumbnailId && { thumbnailId }) })
    await writeJson(path.join(root, 'media', record.id, 'source.link.json'), { version: 1, ...file })
  })
}

function filesArg(files, required) {
  if (files === undefined && !required) return []
  if (!Array.isArray(files) || files.length === 0 || !files.every((f) => typeof f === 'string' && f.length > 0)) {
    throw new Error('`files` must be a list of one or more media file paths.')
  }
  const unique = []
  for (const f of files) {
    const resolved = path.resolve(f)
    if (!unique.some((existing) => sameFsPath(existing, resolved))) unique.push(resolved)
  }
  return unique
}

const describeMedia = ({ file, record, alreadyInLibrary, refreshed = false, warnings = [] }) => ({
  mediaId: record.id,
  path: file.filePath,
  mimeType: record.mimeType,
  durationSeconds: record.duration,
  ...(record.width > 0 && { width: record.width, height: record.height }),
  ...(record.mimeType?.startsWith('video/') && { fps: record.fps }),
  ...(warnings.length > 0 && { warnings }),
  alreadyInLibrary,
  ...(refreshed && { refreshed: true }),
})

const collectMediaWarnings = (media) =>
  media.flatMap(({ file, warnings = [] }) =>
    warnings.map((w) => `${path.basename(file.filePath)}: ${w}`),
  )

const inRange = (value, min, max, whole) =>
  Number.isFinite(value) && value >= min && value <= max && (!whole || Number.isInteger(value))

function canvasFor(args, base, media) {
  const video = media.map((m) => m.record).find((r) => r.mimeType?.startsWith('video/'))
  const inferred =
    !base && video
      ? {
          width: inRange(video.width, 320, 7680, true) ? video.width : DEFAULT_CANVAS.width,
          height: inRange(video.height, 240, 4320, true) ? video.height : DEFAULT_CANVAS.height,
          fps: inRange(video.fps, 1, 240, false) ? video.fps : DEFAULT_CANVAS.fps,
        }
      : null
  const from = base ?? inferred ?? DEFAULT_CANVAS
  const canvas = {
    width: args.width ?? from.width ?? DEFAULT_CANVAS.width,
    height: args.height ?? from.height ?? DEFAULT_CANVAS.height,
    fps: args.fps ?? from.fps ?? DEFAULT_CANVAS.fps,
  }
  const within = (key, min, max) => {
    const value = canvas[key]
    if (!inRange(value, min, max, key !== 'fps')) {
      throw new Error(`\`${key}\` must be ${key === 'fps' ? 'a number' : 'a whole number'} from ${min} to ${max}, not ${value}.`)
    }
  }
  within('width', 320, 7680)
  within('height', 240, 4320)
  within('fps', 1, 240)
  return canvas
}

async function reserveProjectId(root) {
  const projectsDir = path.join(root, 'projects')
  await fs.mkdir(projectsDir, { recursive: true })
  for (let attempt = 0; attempt < 32; attempt += 1) {
    const id = Array.from(crypto.randomBytes(8), (b) => ID_CHARS[b % ID_CHARS.length]).join('')
    try {
      await fs.mkdir(path.join(projectsDir, id))
      return id
    } catch (err) {
      if (err.code !== 'EEXIST') throw err
    }
  }
  throw new Error('Could not allocate an unused project id.')
}

async function readSourceProject(from) {
  let file = path.resolve(from)
  let stat = null
  try {
    stat = await fs.stat(file)
  } catch (err) {
    if (err?.code === 'ENOENT') throw new Error(`Project file does not exist: ${file}`)
    throw err
  }
  if (stat.isDirectory()) {
    const inside = path.join(file, 'project.json')
    const insideStat = await fs.stat(inside).catch(() => null)
    if (!insideStat?.isFile()) {
      throw new Error(`${file} is a folder, not a project.json`)
    }
    file = inside
  }
  const doc = await readJson(file)
  if (!doc) throw new Error(`Project file does not exist: ${file}`)
  if (doc.schemaVersion !== '2.1') {
    throw new Error(`Unsupported project schemaVersion ${JSON.stringify(doc.schemaVersion)}; schema "2.1" is required.`)
  }
  const media = Object.entries(doc.media ?? {}).map(([id, raw]) => ({ id, filePath: path.resolve(path.dirname(file), raw) }))
  return { doc, media }
}

/** The two tracks the app gives a project without any. */
const newTracks = () =>
  ['video', 'audio'].map((kind, order) => ({
    id: `track-${order + 1}`,
    name: kind === 'video' ? 'V1' : 'A1',
    kind,
    height: 44,
    locked: false,
    syncLock: true,
    visible: true,
    muted: false,
    solo: false,
    volume: 0,
    order,
    items: [],
  }))

async function createProject(args, { editor }) {
  const name = typeof args.name === 'string' ? args.name.trim() : ''
  if (!name || name.length > 100) throw new Error('`name` is required, up to 100 characters.')
  const { root, needsInit } = await resolveWorkspace(args.workspace, { allowInit: true })
  const source = args.from ? await readSourceProject(args.from) : null
  const files = filesArg(args.files, false).filter((f) => !source?.media.some((m) => sameFsPath(m.filePath, f)))
  const media = await planMedia(root, [...(source?.media ?? []), ...files.map((filePath) => ({ filePath }))], editor)
  const canvas = canvasFor(args, source?.doc.metadata, media)
  if (needsInit) {
    await fs.mkdir(root, { recursive: true })
    await writeJson(path.join(root, MARKER), { schemaVersion: WORKSPACE_SCHEMA_VERSION, createdAt: Date.now() })
  }
  await writeMedia(root, media, editor)

  const { thumbnail: _t, thumbnailId: _i, ...copied } = source?.doc ?? {}
  const now = Date.now()
  const id = await reserveProjectId(root)
  const project = {
    ...copied,
    id,
    name,
    description: args.description ?? copied.description ?? '',
    metadata: { ...copied.metadata, ...canvas },
    media: Object.fromEntries(media.map(({ file, record }) => [record.id, file.filePath])),
    timeline: copied.timeline ?? { tracks: newTracks(), items: [] },
    createdAt: now,
    updatedAt: now,
    duration: copied.duration ?? 0,
    schemaVersion: '2.1',
    revision: 1,
  }
  const projectPath = projectFile(root, id)
  await writeJson(projectPath, project)
  await linkMedia(root, id, media.map(({ record }) => record.id))
  await refreshIndex(root)
  const warnings = collectMediaWarnings(media)
  return {
    projectId: id,
    name,
    projectPath,
    ...canvas,
    tracks: (project.timeline?.tracks ?? []).map((t) => ({ id: t.id, name: t.name, kind: t.kind })),
    media: media.map(describeMedia),
    ...(warnings.length > 0 && { warnings }),
  }
}

async function importMedia(args, { editor, applyCommands, resolveProjectPath, checkOpenProjectWarning }) {
  const projectPath = await resolveProjectPath(args.projectPath)
  const library = libraryOf(projectPath)
  if (!library) {
    throw new Error(
      `${projectPath} is not in a project library. Create one with \`create_project\`, or bind the file with \`run\` and \`{ op: "setMediaPath", mediaId, path }\`.`,
    )
  }
  const doc = await readJson(projectPath)
  if (!doc) throw new Error(`Project file does not exist: ${projectPath}`)
  if (doc.schemaVersion !== '2.1') {
    throw new Error(`Unsupported project schemaVersion ${JSON.stringify(doc.schemaVersion)}; schema "2.1" is required.`)
  }
  await readLinks(library.root, library.id) // refuses a corrupt file before anything is written
  const openWarning = await checkOpenProjectWarning?.(projectPath)
  const wanted = filesArg(args.files, true).map((filePath) => ({ filePath }))
  const media = await planMedia(library.root, wanted, editor)
  await writeMedia(library.root, media, editor)
  const bound = doc.media ?? {}
  const commands = media
    .filter(({ file, record }) => !sameFsPath(bound[record.id], file.filePath))
    .map(({ file, record }) => ({ op: 'setMediaPath', mediaId: record.id, path: file.filePath }))
  const applied = commands.length > 0 ? await applyCommands(projectPath, commands) : null
  await linkMedia(library.root, library.id, media.map(({ record }) => record.id))
  const warnings = collectMediaWarnings(media)
  if (openWarning && !warnings.includes(openWarning)) warnings.push(openWarning)
  return {
    projectId: library.id,
    projectPath,
    ...(applied && { revision: applied.revision }),
    media: media.map(describeMedia),
    ...(warnings.length > 0 && { warnings }),
  }
}

const isValidTimestamp = (ms) => typeof ms === 'number' && Number.isFinite(ms) && !Number.isNaN(new Date(ms).getTime())

async function resolveExplicitLibraryProject(rawPath, toolName) {
  if (typeof rawPath !== 'string' || rawPath.trim().length === 0) {
    throw new Error(`\`projectPath\` is required for \`${toolName}\` (does not fall back to EDITOR_PROJECT).`)
  }
  let candidate = path.resolve(rawPath.trim())
  const stat = await fs.stat(candidate).catch((err) => {
    if (err?.code === 'ENOENT') return null
    throw err
  })
  if (stat?.isDirectory()) {
    const inside = path.join(candidate, 'project.json')
    const insideStat = await fs.stat(inside).catch((err) => {
      if (err?.code === 'ENOENT') return null
      throw err
    })
    if (insideStat?.isFile()) {
      candidate = inside
    } else {
      if (!libraryOf(inside)) {
        throw new Error(`${candidate} is not in a project library.`)
      }
      throw new Error(`Project file does not exist: ${inside}`)
    }
  } else if (stat && !stat.isFile()) {
    throw new Error(`Project path is not a file: ${candidate}`)
  }
  const library = libraryOf(candidate)
  if (!library) {
    throw new Error(`${candidate} is not in a project library.`)
  }
  // The app does not list a project folder that is a link, and what it leads to is not the library's to change.
  const folder = path.dirname(candidate)
  const real = await fs.realpath(folder).catch(() => null)
  if (real && !sameFsPath(real, path.join(await fs.realpath(path.dirname(folder)), path.basename(folder)))) {
    throw new Error(`${folder} is a link to a folder outside the project library.`)
  }
  return { projectPath: candidate, library }
}

/**
 * What a trash marker says, or null without one. A damaged one still counts: the project keeps its own name and the
 * marker's file date.
 */
async function readTrashMarker(root, id, doc) {
  const file = trashedMarkerFile(root, id)
  const stat = await fs.stat(file).catch(() => null)
  if (!stat) return null
  const marker = await readJson(file).catch(skipCorrupt)
  const intact = isValidTimestamp(marker?.deletedAt)
  const names = [marker?.originalName, doc?.name, id]
  return {
    name: names.find((name) => typeof name === 'string' && name.length > 0),
    deletedAt: new Date(intact ? marker.deletedAt : stat.mtimeMs),
    ...(!intact && { corruptMarker: true }),
  }
}

async function readTrashedProjects(root) {
  const trashed = []
  for (const id of await listDirs(path.join(root, 'projects'))) {
    const doc = await readJson(projectFile(root, id)).catch(() => null)
    const marker = await readTrashMarker(root, id, doc)
    if (!marker) continue
    trashed.push({
      projectId: id,
      projectPath: projectFile(root, id),
      width: doc?.metadata?.width,
      height: doc?.metadata?.height,
      fps: doc?.metadata?.fps,
      ...marker,
    })
  }
  return trashed.sort((a, b) => b.deletedAt - a.deletedAt)
}

async function trashProject(args) {
  const { projectPath, library } = await resolveExplicitLibraryProject(args.projectPath, 'trash_project')
  const openPid = await readOpenProjectPid(projectPath, { strict: true })
  if (openPid !== null) {
    const err = new Error(
      `Cannot trash project while it is open in the desktop app (PID ${openPid}). Close the project in the app first.`,
    )
    err.code = 'PROJECT_OPEN'
    throw err
  }
  const doc = await readJson(projectPath)
  if (!doc) throw new Error(`Project file does not exist: ${projectPath}`)

  const before = await readTrashMarker(library.root, library.id, doc)
  const marker = { deletedAt: Date.now(), originalName: doc.name ?? library.id }
  if (!before) await writeJson(trashedMarkerFile(library.root, library.id), marker)
  await refreshIndex(library.root)
  return {
    projectId: library.id,
    projectPath,
    trashed: true,
    alreadyTrashed: before !== null,
    ...(before ?? { name: marker.originalName, deletedAt: new Date(marker.deletedAt) }),
  }
}

async function restoreProject(args) {
  const { projectPath, library } = await resolveExplicitLibraryProject(args.projectPath, 'restore_project')
  const doc = await readJson(projectPath)
  if (!doc) {
    throw new Error(`Project file does not exist (it may have been purged): ${projectPath}`)
  }

  const markerPath = trashedMarkerFile(library.root, library.id)
  if (!existsSync(markerPath)) {
    return {
      projectId: library.id,
      name: doc.name ?? library.id,
      projectPath,
      restored: false,
      wasTrashed: false,
      message: 'Project is not in the trash.',
    }
  }

  await retryOnBusy(() => fs.rm(markerPath, { force: true }))
  await refreshIndex(library.root)
  return {
    projectId: library.id,
    name: doc.name ?? library.id,
    projectPath,
    restored: true,
    wasTrashed: true,
  }
}

async function listProjects(args) {
  if (args.trashed !== undefined && typeof args.trashed !== 'boolean') {
    throw new Error('`trashed` must be a boolean.')
  }
  const { root } = await resolveWorkspace(args.workspace)
  const filter = String(args.filter ?? '').trim().toLowerCase()
  if (args.trashed === true) {
    const projects = await readTrashedProjects(root)
    return { workspace: root, projects: projects.filter((p) => p.name.toLowerCase().includes(filter)) }
  }
  const projects = (await readProjects(root)).filter((p) => String(p.name ?? '').toLowerCase().includes(filter))
  return {
    workspace: root,
    projects: projects.map((p) => ({
      projectId: p.id,
      name: p.name,
      projectPath: projectFile(root, p.id),
      width: p.metadata?.width,
      height: p.metadata?.height,
      fps: p.metadata?.fps,
      updatedAt: new Date(p.updatedAt ?? 0).toISOString(),
    })),
  }
}

const HANDLERS = {
  projects: listProjects,
  create_project: createProject,
  import_media: importMedia,
  trash_project: trashProject,
  restore_project: restoreProject,
}

/** `host` runs the native `editor` (`editor(args) -> { stdout }`) and applies typed commands to a project file. */
export async function handleLibraryCall(name, args, host) {
  const result = await HANDLERS[name](args, host)
  return { content: [{ type: 'text', text: JSON.stringify(result, null, 2) }] }
}
