import { createReadStream, existsSync } from 'node:fs'
import * as fs from 'node:fs/promises'
import path from 'node:path'
import { writeFileAtomic } from './workspace-fs'

/** Which examples this installation already received, kept with the app's own data so a deleted one stays deleted. */
const RECEIPT_FILE = 'example-projects.json'
const INDEX_FILE = 'index.json'

interface IndexEntry {
  id: string
  name: string
  updatedAt: number
}

export interface InstallExamplesOptions {
  /** A project library shipped with the app: `projects/<id>/` and `media/<id>/`, laid out as in a user's own. */
  readonly examplesDir: string
  readonly workspaceDir: string
  readonly userDataDir: string
  readonly now?: number
}

async function readJson<T>(file: string): Promise<T | null> {
  try {
    return JSON.parse(await fs.readFile(file, 'utf8')) as T
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code === 'ENOENT') return null
    throw err
  }
}

async function readReceipt(file: string): Promise<string[]> {
  const receipt = await readJson<{ installed?: unknown }>(file)
  return Array.isArray(receipt?.installed)
    ? receipt.installed.filter((id): id is string => typeof id === 'string')
    : []
}

function checkSegment(id: string): void {
  if (!id || id === '.' || id === '..' || /[\\/:]/.test(id)) throw new Error('Invalid example path')
}

async function directoryExists(dir: string): Promise<boolean> {
  const stat = await fs.lstat(dir).catch((error: NodeJS.ErrnoException) => {
    if (error.code !== 'ENOENT') throw error
    return null
  })
  if (!stat) return false
  if (!stat.isDirectory()) throw new Error(`Expected directory at ${dir}`)
  return true
}

async function verifyFile(file: string): Promise<void> {
  if (!(await fs.lstat(file)).isFile()) throw new Error(`Expected file at ${file}`)
}

// A media directory may already have been published by an interrupted install.
// Never assume an arbitrary library entry belongs to us just because the ID matches.
async function sameFile(source: string, target: string): Promise<boolean> {
  await verifyFile(target)
  const { size } = await fs.stat(source)
  if ((await fs.stat(target)).size !== size) return false
  const existing = await fs.open(target, 'r')
  try {
    let pos = 0
    const buffer = Buffer.alloc(64 * 1024)
    for await (const chunk of createReadStream(source, { highWaterMark: buffer.length })) {
      const { bytesRead } = await existing.read(buffer, 0, chunk.length, pos)
      if (bytesRead !== chunk.length || !buffer.subarray(0, bytesRead).equals(chunk)) return false
      pos += bytesRead
    }
    return pos === size
  } finally {
    await existing.close()
  }
}

async function installExample(options: InstallExamplesOptions, id: string, now: number): Promise<IndexEntry> {
  const { examplesDir, workspaceDir } = options
  const source = path.join(examplesDir, 'projects', id)
  const project = await readJson<IndexEntry & { media?: Record<string, string> }>(path.join(source, 'project.json'))
  if (!project || project.id !== id || !project.name) throw new Error(`Invalid example project: ${id}`)

  // Stage outside projects/ and media/ so a library scan can never see half a copy.
  const staging = await fs.mkdtemp(path.join(workspaceDir, '.install-example-'))
  try {
    const media: Record<string, string> = Object.create(null)
    const copies: Array<{ from: string; to: string }> = []
    for (const [mediaId, relative] of Object.entries(project.media ?? {})) {
      checkSegment(mediaId)
      const name = path.basename(relative)
      checkSegment(name)
      const shipped = path.join(examplesDir, 'media', mediaId)
      const destination = path.join(workspaceDir, 'media', mediaId)
      const metadata = await readJson<{ id: string; fileName: string; storageType: string }>(
        path.join(shipped, 'metadata.json'),
      )
      if (metadata?.id !== mediaId || metadata.fileName !== name || metadata.storageType !== 'workspace') {
        throw new Error(`Invalid example media: ${mediaId}`)
      }
      const file = path.join(shipped, name)
      await verifyFile(file)
      media[mediaId] = path.join(destination, name)
      if (await directoryExists(destination)) {
        const record = path.join(destination, 'metadata.json')
        if (
          !existsSync(record) ||
          !(await sameFile(path.join(shipped, 'metadata.json'), record)) ||
          !(await sameFile(file, media[mediaId]))
        ) {
          throw new Error(`Example media ID already in use: ${mediaId}`)
        }
        continue
      }
      const from = path.join(staging, 'media', mediaId)
      await fs.cp(shipped, from, { recursive: true, errorOnExist: true, force: false })
      copies.push({ from, to: destination })
    }
    const stagedProject = path.join(staging, 'project')
    await fs.cp(source, stagedProject, { recursive: true })
    // The project list loads the workspace cover only when the document refers to it.
    const cover = path.join(stagedProject, 'thumbnail.jpg')
    const document = {
      ...project,
      media,
      createdAt: now,
      updatedAt: now,
      thumbnailId: existsSync(cover) ? `project:${id}:cover` : undefined,
    }
    await writeFileAtomic(path.join(stagedProject, 'project.json'), `${JSON.stringify(document)}\n`)
    for (const copy of copies) await fs.rename(copy.from, copy.to)
    await fs.rename(stagedProject, path.join(workspaceDir, 'projects', id))
    return { id, name: project.name, updatedAt: now }
  } finally {
    await fs.rm(staging, { recursive: true, force: true })
  }
}

/** Install each shipped example once. A deleted example stays deleted. */
export async function installExampleProjects(options: InstallExamplesOptions): Promise<string[]> {
  const shipped = path.join(options.examplesDir, 'projects')
  if (!existsSync(shipped)) return []
  const receiptFile = path.join(options.userDataDir, RECEIPT_FILE)
  const installed = await readReceipt(receiptFile)
  const pending = (await fs.readdir(shipped, { withFileTypes: true }))
    .filter((entry) => entry.isDirectory() && !installed.includes(entry.name))
    .map((entry) => entry.name)
  if (pending.length === 0) return []

  const indexFile = path.join(options.workspaceDir, INDEX_FILE)
  const index = await readJson<{ projects: IndexEntry[] }>(indexFile)
  if (index && !Array.isArray(index.projects)) throw new Error('Invalid project index')
  for (const name of ['projects', 'media']) {
    const dir = path.join(options.workspaceDir, name)
    if (!(await directoryExists(dir))) await fs.mkdir(dir, { recursive: true })
  }
  const added: string[] = []
  const failures: string[] = []
  for (const id of pending) {
    let entry: IndexEntry
    try {
      checkSegment(id)
      const target = path.join(options.workspaceDir, 'projects', id)
      // Reconcile the index from the actual document after an interrupted rename.
      if (await directoryExists(target)) {
        const existing = await readJson<IndexEntry>(path.join(target, 'project.json'))
        if (!existing || existing.id !== id) throw new Error(`Example project ID already in use: ${id}`)
        entry = { id, name: existing.name, updatedAt: existing.updatedAt }
      } else {
        entry = await installExample(options, id, options.now ?? Date.now())
        added.push(id)
      }
    } catch (error) {
      // A broken example must not block other examples or get a success receipt.
      failures.push(`${id}: ${String(error)}`)
      continue
    }
    // A missing or empty index is rebuilt by scanning the library on first load.
    if (index?.projects.length && !index.projects.some((item) => item.id === id)) {
      index.projects.unshift(entry)
      const next = { ...index, updatedAt: options.now ?? Date.now() }
      await writeFileAtomic(indexFile, `${JSON.stringify(next, null, 2)}\n`)
    }
    installed.push(id)
    await writeFileAtomic(receiptFile, `${JSON.stringify({ installed }, null, 2)}\n`)
  }
  if (failures.length) throw new Error(failures.join('\n'))
  return added
}
