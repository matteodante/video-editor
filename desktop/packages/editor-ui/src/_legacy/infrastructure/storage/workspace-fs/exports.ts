import { requireWorkspaceHost } from '@/studio/desktop/bridge'
import { getWorkspaceRoot, requireWorkspaceRoot, type WorkspaceRoot } from './root'
import { exists, listDirectory, readBlob, removeEntry, writeBlob } from './fs-primitives'
import {
  EXPORTS_DIR,
  PROJECTS_DIR,
  exportFilePath,
  projectExportFilePath,
  projectExportsDir,
  sanitizeWorkspaceFileName,
} from './paths'

export interface SavedExport {
  fileName: string
  relPath: string
}

export interface ExportFileEntry {
  name: string
  size: number
  lastModified: number
  path: string[]
}

function suffixFileName(fileName: string, n: number): string {
  const dot = fileName.lastIndexOf('.')
  const hasExt = dot > 0
  const stem = hasExt ? fileName.slice(0, dot) : fileName
  const ext = hasExt ? fileName.slice(dot) : ''
  return `${stem} (${n})${ext}`
}

async function uniqueFileName(
  root: WorkspaceRoot,
  pathOf: (name: string) => string[],
  fileName: string,
): Promise<string> {
  const safe = sanitizeWorkspaceFileName(fileName)
  if (!(await exists(root, pathOf(safe)))) return safe
  for (let n = 2; n < 1000; n++) {
    const candidate = suffixFileName(safe, n)
    if (!(await exists(root, pathOf(candidate)))) return candidate
  }
  return suffixFileName(safe, Date.now())
}

export async function saveExportFile(
  projectId: string | undefined,
  fileName: string,
  data: Blob,
): Promise<SavedExport> {
  const root = requireWorkspaceRoot()
  const pathOf = projectId
    ? (name: string) => projectExportFilePath(projectId, name)
    : (name: string) => exportFilePath(name)
  const relBase = projectId ? `${PROJECTS_DIR}/${projectId}/${EXPORTS_DIR}` : EXPORTS_DIR

  const name = await uniqueFileName(root, pathOf, fileName)
  await writeBlob(root, pathOf(name), data)
  return { fileName: name, relPath: `${relBase}/${name}` }
}

export async function listExportFiles(projectId: string): Promise<ExportFileEntry[]> {
  const root = requireWorkspaceRoot()
  const entries = await listDirectory(root, projectExportsDir(projectId))
  const workspace = requireWorkspaceHost()
  const files = await Promise.all(
    entries
      .filter((entry) => entry.kind === 'file')
      .map(async (entry) => {
        const segs = projectExportFilePath(projectId, entry.name)
        const stat = await workspace.stat(segs.join('/')).catch(() => null)
        return {
          name: entry.name,
          size: stat?.size ?? 0,
          lastModified: stat?.mtimeMs ?? 0,
          path: segs,
        }
      }),
  )
  return files.sort((a, b) => b.lastModified - a.lastModified)
}

export function readExportFile(path: string[]): Promise<Blob | null> {
  return readBlob(requireWorkspaceRoot(), path)
}

export function deleteExportFile(path: string[]): Promise<void> {
  return removeEntry(requireWorkspaceRoot(), path)
}

export function workspaceFolderName(): string | null {
  const root = getWorkspaceRoot()
  if (!root) return null
  const normalized = root.replace(/[/\\]+$/, '')
  const parts = normalized.split(/[/\\]/)
  return parts[parts.length - 1] || root
}
