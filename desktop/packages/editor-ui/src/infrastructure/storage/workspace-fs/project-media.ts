import type { Project } from '@/types/project'
import type { MediaMetadata } from '@/types/storage'
import { createLogger } from '@/shared/logging/logger'

import { requireWorkspaceRoot, type WorkspaceRoot } from './root'
import { readJson, writeJsonAtomic } from './fs-primitives'
import { projectMediaLinksPath, PROJECTS_DIR } from './paths'
import { listDirectory } from './fs-primitives'
import { getProject } from './projects'
import { getMedia } from './media'
import { withKeyLock } from './with-key-lock'
import { mapWithConcurrency } from '@/shared/utils/async-utils'

function linksLockKey(projectId: string): string {
  return `project-media-links:${projectId}`
}

const logger = createLogger('WorkspaceFS:ProjectMedia')

const METADATA_READ_CONCURRENCY = 8

const mediaForProjectInFlight = new Map<string, Promise<MediaMetadata[]>>()

type ProjectMediaReadResult =
  | { kind: 'ok'; media: MediaMetadata }
  | { kind: 'missing'; mediaId: string }
  | { kind: 'error'; error: unknown }

const PROJECT_MEDIA_ITEM_TYPES = new Set(['video', 'audio', 'image', 'lottie', 'gltf', 'gltfModel'])

const LINKS_VERSION = '1.0'

interface LinkEntry {
  id: string
  addedAt: number
}

interface ProjectMediaLinks {
  version: string
  mediaIds: LinkEntry[]
}

async function readLinks(
  root: WorkspaceRoot,
  projectId: string,
): Promise<ProjectMediaLinks> {
  const existing = await readJson<ProjectMediaLinks>(root, projectMediaLinksPath(projectId))
  if (existing && Array.isArray(existing.mediaIds)) return existing
  return { version: LINKS_VERSION, mediaIds: [] }
}

async function writeLinks(
  root: WorkspaceRoot,
  projectId: string,
  links: ProjectMediaLinks,
): Promise<void> {
  await writeJsonAtomic(root, projectMediaLinksPath(projectId), links)
}

function collectMediaIdsFromItems(
  items: Array<{ type: string; mediaId?: string }> | undefined,
  mediaIds: Set<string>,
): void {
  if (!items) return
  for (const item of items) {
    if (item.mediaId && PROJECT_MEDIA_ITEM_TYPES.has(item.type)) {
      mediaIds.add(item.mediaId)
    }
  }
}

/** The panorama of a 3D scene's sky is a reference to a library file, like a layer's media. */
function collectSkyMediaId(timeline: object, mediaIds: Set<string>): void {
  const { scene3d } = timeline as { scene3d?: { sky?: { mediaId?: unknown } | null } }
  const mediaId = scene3d?.sky?.mediaId
  if (typeof mediaId === 'string' && mediaId) mediaIds.add(mediaId)
}

function collectProjectTimelineMediaIds(
  project: Pick<Project, 'timeline'> | null | undefined,
): string[] {
  if (!project?.timeline) return []
  const mediaIds = new Set<string>()
  collectMediaIdsFromItems(project.timeline.items, mediaIds)
  collectSkyMediaId(project.timeline, mediaIds)
  for (const composition of project.timeline.compositions ?? []) {
    collectMediaIdsFromItems(composition.items, mediaIds)
    collectSkyMediaId(composition, mediaIds)
  }
  return [...mediaIds]
}

export async function associateMediaWithProject(projectId: string, mediaId: string): Promise<void> {
  const root = requireWorkspaceRoot()
  try {
    await withKeyLock(linksLockKey(projectId), async () => {
      const links = await readLinks(root, projectId)
      if (!links.mediaIds.some((entry) => entry.id === mediaId)) {
        links.mediaIds.push({ id: mediaId, addedAt: Date.now() })
        await writeLinks(root, projectId, links)
      }
    })
  } catch (error) {
    logger.error(`associateMediaWithProject(${projectId}, ${mediaId}) failed`, error)
    throw error
  }
}

export async function removeMediaFromProject(projectId: string, mediaId: string): Promise<void> {
  const root = requireWorkspaceRoot()
  try {
    await withKeyLock(linksLockKey(projectId), async () => {
      const links = await readLinks(root, projectId)
      const next = links.mediaIds.filter((entry) => entry.id !== mediaId)
      if (next.length !== links.mediaIds.length) {
        await writeLinks(root, projectId, { version: LINKS_VERSION, mediaIds: next })
      }
    })
  } catch (error) {
    logger.error(`removeMediaFromProject(${projectId}, ${mediaId}) failed`, error)
    throw error
  }
}

export async function removeMediaBatchFromProject(
  projectId: string,
  mediaIds: string[],
): Promise<void> {
  const root = requireWorkspaceRoot()
  const targetIds = new Set(mediaIds.filter(Boolean))
  if (targetIds.size === 0) {
    return
  }

  try {
    await withKeyLock(linksLockKey(projectId), async () => {
      const links = await readLinks(root, projectId)
      const next = links.mediaIds.filter((entry) => !targetIds.has(entry.id))
      if (next.length !== links.mediaIds.length) {
        await writeLinks(root, projectId, { version: LINKS_VERSION, mediaIds: next })
      }
    })
  } catch (error) {
    logger.error(`removeMediaBatchFromProject(${projectId}) failed`, error)
    throw error
  }
}

export async function getProjectMediaIds(projectId: string): Promise<string[]> {
  const root = requireWorkspaceRoot()
  try {
    const links = await readLinks(root, projectId)
    return links.mediaIds.map((entry) => entry.id)
  } catch (error) {
    logger.error(`getProjectMediaIds(${projectId}) failed`, error)
    throw new Error(`Failed to get project media: ${projectId}`)
  }
}

export async function getProjectsUsingMedia(mediaId: string): Promise<string[]> {
  const root = requireWorkspaceRoot()
  try {
    const projectDirs = await listDirectory(root, [PROJECTS_DIR])
    const result: string[] = []
    for (const entry of projectDirs) {
      if (entry.kind !== 'directory') continue
      const links = await readLinks(root, entry.name)
      if (links.mediaIds.some((link) => link.id === mediaId)) {
        result.push(entry.name)
      }
    }
    return result
  } catch (error) {
    logger.error(`getProjectsUsingMedia(${mediaId}) failed`, error)
    throw new Error(`Failed to get projects for media: ${mediaId}`)
  }
}

async function loadMediaForProject(projectId: string): Promise<MediaMetadata[]> {
  requireWorkspaceRoot()
  try {
    const existingIds = await getProjectMediaIds(projectId)
    const project = await getProject(projectId)
    const referenced = collectProjectTimelineMediaIds(project)

    const associated = new Set(existingIds)
    const missing = referenced.filter((id) => !associated.has(id))

    for (const mediaId of missing) {
      const media = await getMedia(mediaId)
      if (!media) continue
      await associateMediaWithProject(projectId, mediaId)
      associated.add(mediaId)
    }

    if (missing.length > 0) {
      logger.info(
        `Recovered ${missing.length} missing media association(s) for project ${projectId}`,
      )
    }

    const finalIds = [...associated]
    const loaded = await mapWithConcurrency(
      finalIds,
      METADATA_READ_CONCURRENCY,
      async (mediaId): Promise<ProjectMediaReadResult> => {
        try {
          const media = await getMedia(mediaId)
          return media ? { kind: 'ok', media } : { kind: 'missing', mediaId }
        } catch (error) {
          return { kind: 'error', error }
        }
      },
    )
    const media: MediaMetadata[] = []
    const orphans: string[] = []
    for (const result of loaded) {
      if (!result) throw new Error(`Metadata read produced no result for project ${projectId}`)
      if (result.kind === 'error') throw result.error
      if (result.kind === 'ok') media.push(result.media)
      else orphans.push(result.mediaId)
    }

    if (orphans.length > 0) {
      logger.warn(`Cleaning up ${orphans.length} orphaned associations for project ${projectId}`)
      for (const orphanId of orphans) {
        await removeMediaFromProject(projectId, orphanId)
      }
    }

    return media
  } catch (error) {
    logger.error(`getMediaForProject(${projectId}) failed`, error)
    throw new Error(`Failed to load project media: ${projectId}`)
  }
}

export function getMediaForProject(projectId: string): Promise<MediaMetadata[]> {
  const existing = mediaForProjectInFlight.get(projectId)
  if (existing) return existing

  const load = loadMediaForProject(projectId)
  mediaForProjectInFlight.set(projectId, load)
  const clear = () => {
    if (mediaForProjectInFlight.get(projectId) === load) {
      mediaForProjectInFlight.delete(projectId)
    }
  }
  void load.then(clear, clear)
  return load
}
