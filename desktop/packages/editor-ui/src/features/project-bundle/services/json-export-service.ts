import type { Project } from '@/types/project'
import type { MediaMetadata } from '@/types/storage'
import {
  ProjectSnapshot,
  SnapshotExportOptions,
  SnapshotMediaReference,
  SNAPSHOT_VERSION,
  mediaToSnapshotReference,
} from '../types/snapshot'
import { getProject, getProjectMediaIds } from '@/infrastructure/storage'
import { importMediaLibraryService } from '@/features/project-bundle/deps/media-library'
import { computeSnapshotChecksum, sanitizeDownloadFilename } from './pure-utils'
import { getSnapshotJsonExtension } from '../types/bundle'

const APP_VERSION = '1.0.0'

export async function exportProjectJson(
  projectId: string,
  options: SnapshotExportOptions = {},
): Promise<ProjectSnapshot> {
  const {
    includeMediaReferences = true,
    stripVolatileFields = false,
    includeChecksum = true,
  } = options

  const project = await getProject(projectId)
  if (!project) {
    throw new Error(`Project not found: ${projectId}`)
  }

  let projectData: Project = { ...project }

  if (stripVolatileFields && projectData.timeline) {
    projectData = {
      ...projectData,
      timeline: {
        ...projectData.timeline,
        currentFrame: undefined,
        zoomLevel: undefined,
        scrollPosition: undefined,
      },
    }
  }

  const mediaReferences: SnapshotMediaReference[] = []
  if (includeMediaReferences) {
    const { mediaLibraryService } = await importMediaLibraryService()
    const mediaIds = await getProjectMediaIds(projectId)
    for (const mediaId of mediaIds) {
      const media = await mediaLibraryService.getMedia(mediaId)
      if (media) {
        mediaReferences.push(mediaToSnapshotReference(media))
      }
    }
  }

  const snapshot: ProjectSnapshot = {
    version: SNAPSHOT_VERSION,
    exportedAt: new Date().toISOString(),
    editorVersion: APP_VERSION,
    project: projectData,
    mediaReferences,
  }

  if (includeChecksum) {
    snapshot.checksum = await computeSnapshotChecksum(snapshot)
  }

  return snapshot
}

export async function exportProjectJsonString(
  projectId: string,
  options: SnapshotExportOptions = {},
): Promise<string> {
  const { prettyPrint = true, ...restOptions } = options
  const snapshot = await exportProjectJson(projectId, restOptions)
  return JSON.stringify(snapshot, null, prettyPrint ? 2 : 0)
}

export function createSnapshotFromProject(
  project: Project,
  mediaMetadata: MediaMetadata[] = [],
  options: SnapshotExportOptions = {},
): ProjectSnapshot {
  const { stripVolatileFields = false } = options

  let projectData: Project = { ...project }

  if (stripVolatileFields && projectData.timeline) {
    projectData = {
      ...projectData,
      timeline: {
        ...projectData.timeline,
        currentFrame: undefined,
        zoomLevel: undefined,
        scrollPosition: undefined,
      },
    }
  }

  return {
    version: SNAPSHOT_VERSION,
    exportedAt: new Date().toISOString(),
    editorVersion: APP_VERSION,
    project: projectData,
    mediaReferences: mediaMetadata.map(mediaToSnapshotReference),
  }
}

export function downloadSnapshotJson(snapshot: ProjectSnapshot, filename?: string): void {
  const json = JSON.stringify(snapshot, null, 2)
  const blob = new Blob([json], { type: 'application/json' })
  const url = URL.createObjectURL(blob)

  const safeName = sanitizeDownloadFilename(filename || snapshot.project.name)
  const a = document.createElement('a')
  a.href = url
  a.download = `${safeName}${getSnapshotJsonExtension()}`
  document.body.appendChild(a)
  a.click()
  document.body.removeChild(a)
  URL.revokeObjectURL(url)
}

export async function downloadProjectJson(
  projectId: string,
  options: SnapshotExportOptions = {},
): Promise<void> {
  const snapshot = await exportProjectJson(projectId, options)
  downloadSnapshotJson(snapshot)
}

async function copySnapshotToClipboard(snapshot: ProjectSnapshot): Promise<void> {
  const json = JSON.stringify(snapshot, null, 2)
  await navigator.clipboard.writeText(json)
}

export async function copyProjectToClipboard(
  projectId: string,
  options: SnapshotExportOptions = {},
): Promise<void> {
  const snapshot = await exportProjectJson(projectId, options)
  await copySnapshotToClipboard(snapshot)
}

export async function verifySnapshotChecksum(snapshot: ProjectSnapshot): Promise<boolean> {
  if (!snapshot.checksum) {
    return true
  }

  const expectedChecksum = snapshot.checksum
  const actualChecksum = await computeSnapshotChecksum(snapshot)
  return expectedChecksum === actualChecksum
}

export function getSnapshotStats(snapshot: ProjectSnapshot): {
  trackCount: number
  itemCount: number
  mediaCount: number
  markerCount: number
  transitionCount: number
  keyframeCount: number
  totalDuration: number
} {
  const timeline = snapshot.project.timeline
  return {
    trackCount: timeline?.tracks.length ?? 0,
    itemCount: timeline?.items.length ?? 0,
    mediaCount: snapshot.mediaReferences.length,
    markerCount: timeline?.markers?.length ?? 0,
    transitionCount: timeline?.transitions?.length ?? 0,
    keyframeCount:
      timeline?.keyframes?.reduce(
        (sum, item) =>
          sum + item.properties.reduce((pSum, prop) => pSum + prop.keyframes.length, 0),
        0,
      ) ?? 0,
    totalDuration: snapshot.project.duration,
  }
}
