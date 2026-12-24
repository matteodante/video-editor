import type { Project } from '@/types/project'
import { createLogger } from '@/shared/logging/logger'
import { requireWorkspaceOwnership } from '@/studio/agent/workspace-owner'

import { requireWorkspaceRoot, type WorkspaceRoot } from './root'
import {
  exists,
  listDirectory,
  readJson,
  removeEntry,
  writeJsonAtomic,
  writeProjectJsonAtomicChecked,
  WorkspaceFileCorruptError,
} from './fs-primitives'
import { PROJECTS_DIR, projectDir, projectJsonPath, projectTrashedMarkerPath } from './paths'
import {
  readWorkspaceIndex,
  sortIndexEntries,
  writeWorkspaceIndex,
  type WorkspaceIndexEntry,
} from './workspace-index'
import { withKeyLock } from './with-key-lock'

const INDEX_LOCK_KEY = 'projects:index'

const logger = createLogger('WorkspaceFS:Projects')

async function isTrashed(root: WorkspaceRoot, id: string): Promise<boolean> {
  return exists(root, projectTrashedMarkerPath(id))
}

async function rebuildIndex(root: WorkspaceRoot): Promise<WorkspaceIndexEntry[]> {
  const entries = await listDirectory(root, [PROJECTS_DIR])
  const indexEntries: WorkspaceIndexEntry[] = []
  for (const entry of entries) {
    if (entry.kind !== 'directory') continue
    if (await isTrashed(root, entry.name)) continue
    let project: Project | null = null
    try {
      project = await readJson<Project>(root, projectJsonPath(entry.name))
    } catch (error) {
      if (!(error instanceof WorkspaceFileCorruptError)) throw error
      logger.warn(`rebuildIndex: skipping corrupt project.json for ${entry.name}`, error)
      continue
    }
    if (!project) continue
    indexEntries.push({
      id: project.id,
      name: project.name,
      updatedAt: project.updatedAt,
    })
  }
  return indexEntries
}

async function refreshIndex(
  root: WorkspaceRoot,
  persist: 'required' | 'best-effort' = 'required',
): Promise<WorkspaceIndexEntry[]> {
  return withKeyLock(INDEX_LOCK_KEY, async () => {
    const entries = sortIndexEntries(await rebuildIndex(root))
    try {
      await writeWorkspaceIndex(root, entries)
    } catch (error) {
      if (persist === 'required') throw error
      logger.warn('refreshIndex: could not persist index.json — serving from scan', error)
    }
    return entries
  })
}

async function upsertIndexEntry(
  root: WorkspaceRoot,
  entry: WorkspaceIndexEntry,
): Promise<void> {
  await withKeyLock(INDEX_LOCK_KEY, async () => {
    const index = await readWorkspaceIndex(root)
    const baseEntries = index.projects.length > 0 ? index.projects : await rebuildIndex(root)
    const next = baseEntries.some((existing) => existing.id === entry.id)
      ? baseEntries.map((existing) => (existing.id === entry.id ? entry : existing))
      : [...baseEntries, entry]
    await writeWorkspaceIndex(root, next)
  })
}

async function readProjectIfValid(root: WorkspaceRoot, id: string): Promise<Project | null> {
  if (await isTrashed(root, id)) return null
  try {
    const project = await readJson<Project>(root, projectJsonPath(id))
    if (!project || typeof project.id !== 'string' || project.id.length === 0) return null
    return project
  } catch (error) {
    if (!(error instanceof WorkspaceFileCorruptError)) throw error
    logger.warn(`getAllProjects: skipping corrupt project.json for ${id}`, error)
    return null
  }
}

export async function getAllProjects(): Promise<Project[]> {
  const root = requireWorkspaceRoot()
  try {
    return await withKeyLock(INDEX_LOCK_KEY, async () => {
      const index = await readWorkspaceIndex(root)
      const dirEntries = await listDirectory(root, [PROJECTS_DIR])
      const diskDirIds = new Set(
        dirEntries.filter((entry) => entry.kind === 'directory').map((entry) => entry.name),
      )

      const seenDirIds = new Set<string>()
      const loaded: Array<{ dirId: string; project: Project }> = []
      let needsPersist = false

      for (const entry of index.projects) {
        if (seenDirIds.has(entry.id) || !diskDirIds.has(entry.id)) {
          needsPersist = true
          continue
        }
        const project = await readProjectIfValid(root, entry.id)
        if (!project) {
          needsPersist = true
          continue
        }
        seenDirIds.add(entry.id)
        loaded.push({ dirId: entry.id, project })
        if (project.name !== entry.name || project.updatedAt !== entry.updatedAt) {
          needsPersist = true
        }
      }

      for (const dirId of diskDirIds) {
        if (seenDirIds.has(dirId)) continue
        const project = await readProjectIfValid(root, dirId)
        if (!project) continue
        seenDirIds.add(dirId)
        loaded.push({ dirId, project })
        needsPersist = true
      }

      loaded.sort((a, b) => (b.project.updatedAt ?? 0) - (a.project.updatedAt ?? 0))

      if (needsPersist) {
        const reconciled: WorkspaceIndexEntry[] = loaded.map(({ dirId, project }) => ({
          id: dirId,
          name: project.name,
          updatedAt: project.updatedAt,
        }))
        try {
          await writeWorkspaceIndex(root, reconciled)
        } catch (error) {
          logger.warn('getAllProjects: could not persist reconciled index.json', error)
        }
      }

      return loaded.map(({ project }) => project)
    })
  } catch (error) {
    logger.error('getAllProjects failed', error)
    throw new Error('Failed to load projects from workspace', { cause: error })
  }
}

export async function getProject(id: string): Promise<Project | undefined> {
  const root = requireWorkspaceRoot()
  try {
    if (await isTrashed(root, id)) return undefined
    const project = await readJson<Project>(root, projectJsonPath(id))
    return project ?? undefined
  } catch (error) {
    logger.error(`getProject(${id}) failed`, error)
    throw new Error(`Failed to load project: ${id}`, { cause: error })
  }
}

export async function createProject(project: Project): Promise<Project> {
  const root = requireWorkspaceRoot()
  try {
    await requireWorkspaceOwnership()
    const existing = await readJson<Project>(root, projectJsonPath(project.id))
    if (existing) {
      throw new Error(`Project already exists: ${project.id}`)
    }
    await writeJsonAtomic(root, projectJsonPath(project.id), project)
    await upsertIndexEntry(root, {
      id: project.id,
      name: project.name,
      updatedAt: project.updatedAt,
    })
    return project
  } catch (error) {
    logger.error('createProject failed', error)
    throw error
  }
}

export async function updateProjectIndexOnly(
  id: string,
  name: string,
  updatedAt: number,
): Promise<void> {
  const root = requireWorkspaceRoot()
  try {
    await requireWorkspaceOwnership()
    await upsertIndexEntry(root, { id, name, updatedAt })
  } catch (error) {
    logger.error(`updateProjectIndexOnly(${id}) failed`, error)
    throw error
  }
}

export interface UpdateProjectOptions {
  readonly expectedBaseRevision?: number
}

export async function updateProject(
  id: string,
  updates: Partial<Project>,
  options?: UpdateProjectOptions,
): Promise<Project> {
  const root = requireWorkspaceRoot()
  try {
    await requireWorkspaceOwnership()
    const existing = await readJson<Project>(root, projectJsonPath(id))
    if (!existing) {
      throw new Error(`Project not found: ${id}`)
    }

    const updatedAt = Date.now()
    const nextProject: Project = {
      ...existing,
      ...updates,
      id,
      updatedAt,
    }

    await writeProjectJsonAtomicChecked(
      root,
      projectJsonPath(id),
      nextProject,
      options?.expectedBaseRevision,
    )
    await upsertIndexEntry(root, { id, name: nextProject.name, updatedAt })
    return nextProject
  } catch (error) {
    logger.error(`updateProject(${id}) failed`, error)
    throw error
  }
}

export async function deleteProject(id: string): Promise<void> {
  const root = requireWorkspaceRoot()
  try {
    await removeEntry(root, projectDir(id), { recursive: true })
    await refreshIndex(root)
  } catch (error) {
    logger.error(`deleteProject(${id}) failed`, error)
    throw new Error(`Failed to delete project: ${id}`, { cause: error })
  }
}

export async function getDBStats(): Promise<{
  projectCount: number
  storageUsed: number
  storageQuota: number
}> {
  try {
    const root = requireWorkspaceRoot()
    const index = await readWorkspaceIndex(root)
    return {
      projectCount: index.projects.length,
      storageUsed: 0,
      storageQuota: 0,
    }
  } catch (error) {
    logger.error('getDBStats failed', error)
    return { projectCount: 0, storageUsed: 0, storageQuota: 0 }
  }
}
