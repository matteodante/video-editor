import {
  associateMediaWithProject,
  createProject,
  deleteProject,
  getProject,
  getProjectMediaIds,
  loadProjectThumbnail,
  removeMediaFromProject,
  saveProjectThumbnail,
  updateProject,
} from '@/infrastructure/storage'
import { createLogger } from '@/shared/logging/logger'
import type { Project } from '@/types/project'
import { duplicateProject, formatProjectUpgradeBackupName } from '../utils/project-helpers'

const logger = createLogger('ProjectUpgradeService')

interface CreateProjectUpgradeBackupOptions {
  backupName?: string
  fromVersion: number | string
  toVersion: number | string
}

export async function createProjectUpgradeBackup(
  projectId: string,
  options: CreateProjectUpgradeBackupOptions,
): Promise<Project> {
  const project = await getProject(projectId)
  if (!project) {
    throw new Error(`Project not found: ${projectId}`)
  }

  const backup = duplicateProject(project)
  backup.name =
    options.backupName ??
    formatProjectUpgradeBackupName(project.name, options.fromVersion, options.toVersion)
  backup.thumbnailId = undefined

  await createProject(backup)

  const associatedMediaIds: string[] = []
  try {
    const mediaIds = await getProjectMediaIds(projectId)
    for (const mediaId of mediaIds) {
      await associateMediaWithProject(backup.id, mediaId)
      associatedMediaIds.push(mediaId)
    }
  } catch (error) {
    for (const mediaId of associatedMediaIds) {
      try {
        await removeMediaFromProject(backup.id, mediaId)
      } catch (cleanupError) {
        logger.warn(
          `Failed to remove backup media association ${mediaId} during rollback`,
          cleanupError,
        )
      }
    }

    try {
      await deleteProject(backup.id)
    } catch (cleanupError) {
      logger.warn(`Failed to roll back backup project ${backup.id}`, cleanupError)
    }

    throw error
  }

  try {
    const thumbnailBlob = await loadProjectThumbnail(project.id)
    if (!thumbnailBlob) {
      return backup
    }

    const backupThumbnailId = `project:${backup.id}:cover`
    await saveProjectThumbnail(backup.id, thumbnailBlob)

    await updateProject(backup.id, {
      thumbnailId: backupThumbnailId,
      thumbnail: undefined,
    })

    return {
      ...backup,
      thumbnailId: backupThumbnailId,
      thumbnail: undefined,
    }
  } catch (error) {
    logger.warn(`Failed to copy thumbnail for backup project ${backup.id}`, error)
    return backup
  }
}

/**
 * Creates a standalone copy project populated from recovered canonical schema 2.1 JSON (for
 * example, from a preserved divergent crash-recovery journal) and copies media associations
 * without mutating the source project.
 */
export async function createRecoveredProjectCopy(
  sourceProjectId: string,
  recoveredProjectJson: string,
  suffixLabel = 'Recovered',
): Promise<Project> {
  const sourceProject = await getProject(sourceProjectId)
  if (!sourceProject) {
    throw new Error(`Project not found: ${sourceProjectId}`)
  }
  const parsed = JSON.parse(recoveredProjectJson) as {
    schemaVersion?: Project['schemaVersion']
    description?: string
    metadata?: Partial<Project['metadata']>
    timeline?: Partial<NonNullable<Project['timeline']>>
    media?: Record<string, string>
  }

  const copy = duplicateProject(sourceProject)
  copy.name = `${sourceProject.name} (${suffixLabel})`
  copy.thumbnailId = undefined
  copy.revision = 1
  if (typeof parsed.schemaVersion === 'string') {
    copy.schemaVersion = parsed.schemaVersion
  }
  if (typeof parsed.description === 'string') {
    copy.description = parsed.description
  }
  // Replace metadata, timeline, and media strictly from the recovered canonical snapshot so
  // optional fields added by the newer external revision (workingFormat, colorManagement,
  // masterBusDb, busAudioEq, audioBuses, compositions, media) never leak into the recovered copy.
  if (parsed.metadata && typeof parsed.metadata === 'object') {
    copy.metadata = {
      width: sourceProject.metadata.width,
      height: sourceProject.metadata.height,
      fps: sourceProject.metadata.fps,
      ...parsed.metadata,
    }
  }
  if (parsed.timeline && typeof parsed.timeline === 'object') {
    copy.timeline = {
      tracks: [],
      items: [],
      transitions: [],
      keyframes: [],
      markers: [],
      scrollPosition: 0,
      zoomLevel: 1,
      currentFrame: 0,
      ...parsed.timeline,
    }
  } else {
    copy.timeline = undefined
  }
  if (parsed.media && typeof parsed.media === 'object' && !Array.isArray(parsed.media)) {
    copy.media = { ...parsed.media }
  } else {
    delete copy.media
  }

  await createProject(copy)

  const associatedMediaIds: string[] = []
  try {
    const mediaIds = await getProjectMediaIds(sourceProjectId)
    for (const mediaId of mediaIds) {
      await associateMediaWithProject(copy.id, mediaId)
      associatedMediaIds.push(mediaId)
    }
  } catch (error) {
    for (const mediaId of associatedMediaIds) {
      try {
        await removeMediaFromProject(copy.id, mediaId)
      } catch (cleanupError) {
        logger.warn(
          `Failed to remove recovered copy media association ${mediaId} during rollback`,
          cleanupError,
        )
      }
    }
    try {
      await deleteProject(copy.id)
    } catch (cleanupError) {
      logger.warn(`Failed to roll back recovered copy project ${copy.id}`, cleanupError)
    }
    throw error
  }

  return copy
}
