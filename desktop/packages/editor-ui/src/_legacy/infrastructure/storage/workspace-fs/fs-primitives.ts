/**
 * Filesystem primitives backed natively by `window.editorHost.workspace`.
 *
 * Path inputs remain arrays of segments so higher-level workspace-fs modules
 * keep exact relative layout (`projects/<id>/project.json`, `media/<id>/...`),
 * while reads/writes/atomic backups run directly through Node fs in main.
 */

import type { AtomicWriteOptions } from '@editor/host-bridge'
import { createLogger } from '@/shared/logging/logger'
import { requireWorkspaceHost } from '@/studio/desktop/bridge'
import { getWorkspaceRoot, type WorkspaceRoot } from './root'
import { PROJECTS_DIR } from './paths'

const PROJECT_FILENAME = 'project.json'

const logger = createLogger('WorkspaceFS')
const PROJECT_BACKUP_COUNT = 5

/** A file exists but its content is not valid JSON. */
export class WorkspaceFileCorruptError extends Error {
  constructor(
    public readonly path: string,
    cause: unknown,
  ) {
    super(`Corrupt JSON at ${path}`)
    this.name = 'WorkspaceFileCorruptError'
    this.cause = cause
  }
}

export interface DirectoryEntry {
  name: string
  kind: 'file' | 'directory'
}

function joinSegments(segments: string[]): string {
  return segments.filter(Boolean).join('/')
}

function projectBackupDir(segments: string[]): string | undefined {
  if (
    segments.length === 3 &&
    segments[0] === PROJECTS_DIR &&
    segments[2] === PROJECT_FILENAME
  ) {
    return `${PROJECTS_DIR}/${segments[1]}/backups`
  }
  return undefined
}

function isNotFoundError(error: unknown): boolean {
  if (!error) return false
  if (typeof error === 'object' && 'code' in error && (error as { code?: unknown }).code === 'ENOENT') {
    return true
  }
  const msg = error instanceof Error ? error.message : String(error)
  return /\bENOENT\b|no such file or directory|not found/i.test(msg)
}

async function ensureActiveWorkspace(root: WorkspaceRoot): Promise<void> {
  const workspace = requireWorkspaceHost()
  const active = getWorkspaceRoot()
  if (active === root) return
  await workspace.selectDirectory(root)
}

export type WritableBlobData = Blob | ArrayBufferView | ArrayBuffer | string

async function toUint8Array(data: WritableBlobData): Promise<Uint8Array> {
  if (typeof data === 'string') {
    return new TextEncoder().encode(data)
  }
  if (data instanceof Blob) {
    return new Uint8Array(await data.arrayBuffer())
  }
  if (data instanceof ArrayBuffer) {
    return new Uint8Array(data)
  }
  return new Uint8Array(data.buffer, data.byteOffset, data.byteLength)
}

/* ────────────────────────────── Read helpers ─────────────────────────── */

export async function readJson<T>(root: WorkspaceRoot, segments: string[]): Promise<T | null> {
  await ensureActiveWorkspace(root)
  const relPath = joinSegments(segments)
  const backupDir = projectBackupDir(segments)
  try {
    const text = await requireWorkspaceHost().readText(
      relPath,
      backupDir ? { backupDir } : undefined,
    )
    try {
      return JSON.parse(text) as T
    } catch (parseError) {
      throw new WorkspaceFileCorruptError(relPath, parseError)
    }
  } catch (error) {
    if (error instanceof WorkspaceFileCorruptError) throw error
    if (isNotFoundError(error)) return null
    logger.warn('readJson failed', { relPath, error })
    throw error
  }
}

export async function readBlob(root: WorkspaceRoot, segments: string[]): Promise<Blob | null> {
  await ensureActiveWorkspace(root)
  const relPath = joinSegments(segments)
  try {
    const bytes = await requireWorkspaceHost().readBytes(relPath)
    const copy = new Uint8Array(bytes.byteLength)
    copy.set(bytes)
    return new Blob([copy.buffer])
  } catch (error) {
    if (isNotFoundError(error)) return null
    logger.warn('readBlob failed', { relPath, error })
    throw error
  }
}

export async function readArrayBuffer(
  root: WorkspaceRoot,
  segments: string[],
): Promise<ArrayBuffer | null> {
  await ensureActiveWorkspace(root)
  const relPath = joinSegments(segments)
  try {
    const bytes = await requireWorkspaceHost().readBytes(relPath)
    const copy = new Uint8Array(bytes.byteLength)
    copy.set(bytes)
    return copy.buffer
  } catch (error) {
    if (isNotFoundError(error)) return null
    logger.warn('readArrayBuffer failed', { relPath, error })
    throw error
  }
}

/* ────────────────────────────── Write helpers ────────────────────────── */

export async function writeJsonAtomic(
  root: WorkspaceRoot,
  segments: string[],
  data: unknown,
): Promise<void> {
  await ensureActiveWorkspace(root)
  const relPath = joinSegments(segments)
  const backupDir = projectBackupDir(segments)
  const options: AtomicWriteOptions | undefined = backupDir
    ? { backupDir, maxBackups: PROJECT_BACKUP_COUNT }
    : undefined
  await requireWorkspaceHost().writeText(relPath, JSON.stringify(data, null, 2), options)
}

export async function writeBlob(
  root: WorkspaceRoot,
  segments: string[],
  data: WritableBlobData,
): Promise<void> {
  await ensureActiveWorkspace(root)
  const relPath = joinSegments(segments)
  if (typeof data === 'string') {
    await requireWorkspaceHost().writeText(relPath, data)
    return
  }
  const bytes = await toUint8Array(data)
  await requireWorkspaceHost().writeBytes(relPath, bytes)
}

/* ────────────────────────────── Delete helper ────────────────────────── */

export async function removeEntry(
  root: WorkspaceRoot,
  segments: string[],
  options: { recursive?: boolean } = {},
): Promise<void> {
  if (segments.length === 0) {
    throw new Error('fs-primitives: refusing to remove empty path')
  }
  await ensureActiveWorkspace(root)
  const relPath = joinSegments(segments)
  try {
    await requireWorkspaceHost().remove(relPath, { recursive: options.recursive ?? false })
  } catch (error) {
    if (isNotFoundError(error)) return
    throw error
  }
}

/* ────────────────────────────── Enumeration ──────────────────────────── */

export async function listDirectory(
  root: WorkspaceRoot,
  segments: string[],
): Promise<DirectoryEntry[]> {
  await ensureActiveWorkspace(root)
  const relPath = joinSegments(segments)
  try {
    const entries = await requireWorkspaceHost().list(relPath)
    return entries.map((entry) => ({ name: entry.name, kind: entry.kind }))
  } catch (error) {
    if (isNotFoundError(error)) return []
    throw error
  }
}

export async function readDirectoryFiles(
  root: WorkspaceRoot,
  segments: string[],
  filter?: (entry: DirectoryEntry) => boolean,
): Promise<Array<{ name: string; blob: Blob }>> {
  await ensureActiveWorkspace(root)
  const entries = await listDirectory(root, segments)
  const fileEntries = entries.filter(
    (entry) => entry.kind === 'file' && (!filter || filter(entry)),
  )
  const results = await Promise.all(
    fileEntries.map(async (entry) => {
      const blob = await readBlob(root, [...segments, entry.name])
      if (!blob) return null
      return { name: entry.name, blob }
    }),
  )
  return results.filter((r): r is { name: string; blob: Blob } => r !== null)
}

export async function exists(root: WorkspaceRoot, segments: string[]): Promise<boolean> {
  await ensureActiveWorkspace(root)
  const stat = await requireWorkspaceHost().stat(joinSegments(segments))
  return stat.exists
}
