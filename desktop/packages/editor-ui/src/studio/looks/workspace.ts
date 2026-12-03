import {
  readBlob,
  readJson,
  removeEntry,
  writeBlob,
  writeJsonAtomic,
} from '@/_legacy/infrastructure/storage/workspace-fs/fs-primitives'
import { sanitizeWorkspaceFileName } from '@/_legacy/infrastructure/storage/workspace-fs/paths'
import { getWorkspaceRoot, requireWorkspaceRoot, type WorkspaceRoot } from '@/_legacy/infrastructure/storage/workspace-fs/root'
import { CUBE_MAX_SIZE, CUBE_MIN_SIZE, type CubeEntryOrder } from '@/studio/color/cube'
import type { LookEntry, LooksIndexFile } from './types'

const LOOKS_DIR = 'looks'
const LOOKS_INDEX_FILENAME = 'index.json'

function looksDir(): string[] {
  return [LOOKS_DIR]
}

function looksIndexPath(): string[] {
  return [...looksDir(), LOOKS_INDEX_FILENAME]
}

function lookDir(id: string): string[] {
  return [...looksDir(), id]
}

function lookFilePath(id: string, fileName: string): string[] {
  return [...lookDir(id), sanitizeWorkspaceFileName(fileName)]
}

export async function hashLookText(text: string): Promise<string> {
  const digest = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text))
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, '0')).join('')
}

function isEntryOrder(value: unknown): value is CubeEntryOrder {
  return value === 'red-fastest' || value === 'blue-fastest'
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === 'string' && value.length > 0
}

function hasEntryStrings(entry: Partial<LookEntry>): boolean {
  return (
    isNonEmptyString(entry.id) &&
    isNonEmptyString(entry.name) &&
    isNonEmptyString(entry.fileName) &&
    isNonEmptyString(entry.filePath) &&
    isNonEmptyString(entry.hash)
  )
}

function hasEntryFormat(entry: Partial<LookEntry>): boolean {
  return (
    isEntryOrder(entry.entryOrder) &&
    typeof entry.size === 'number' &&
    Number.isInteger(entry.size) &&
    entry.size >= CUBE_MIN_SIZE &&
    entry.size <= CUBE_MAX_SIZE &&
    typeof entry.hasShaper === 'boolean' &&
    typeof entry.addedAt === 'number' &&
    Number.isFinite(entry.addedAt)
  )
}

function isLookEntry(entry: Partial<LookEntry>): entry is LookEntry {
  return hasEntryStrings(entry) && hasEntryFormat(entry)
}

function sanitizeEntry(value: unknown): LookEntry | null {
  if (typeof value !== 'object' || value === null) return null
  const entry = value as Partial<LookEntry>
  return isLookEntry(entry) ? { ...entry } : null
}

async function rootForReading(): Promise<WorkspaceRoot> {
  const open = getWorkspaceRoot()
  if (open !== null) return open
  return requireWorkspaceRoot()
}

export async function readLooksIndex(): Promise<LookEntry[]> {
  const root = await rootForReading()
  const file = await readJson<LooksIndexFile>(root, looksIndexPath())
  if (file === null || !Array.isArray(file.looks)) return []
  return file.looks.flatMap((value) => {
    const entry = sanitizeEntry(value)
    return entry === null ? [] : [entry]
  })
}

export async function writeLooksIndex(looks: readonly LookEntry[]): Promise<void> {
  const root = requireWorkspaceRoot()
  await writeJsonAtomic(root, looksIndexPath(), { version: 1, looks })
}

export async function readLookText(entry: LookEntry): Promise<string> {
  const root = await rootForReading()
  const blob = await readBlob(root, lookFilePath(entry.id, entry.filePath))
  if (blob === null) {
    throw new Error(`The .cube file of the look "${entry.name}" is missing from the workspace`)
  }
  return blob.text()
}

export async function writeLookText(entry: LookEntry, text: string): Promise<void> {
  const root = requireWorkspaceRoot()
  await writeBlob(root, lookFilePath(entry.id, entry.filePath), text)
}

export async function removeLookFiles(id: string): Promise<void> {
  const root = requireWorkspaceRoot()
  await removeEntry(root, lookDir(id), { recursive: true })
}
