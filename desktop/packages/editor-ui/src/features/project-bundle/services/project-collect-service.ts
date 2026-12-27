import type {
  ProjectCollectMode,
  ProjectCollectRequest,
  ProjectCollectSummary,
} from '@editor/host-bridge'
import { getHostBridge } from '@/studio/desktop/bridge'
import { getProject, getProjectMediaIds } from '@/infrastructure/storage'
import { importMediaLibraryService } from '@/features/project-bundle/deps/media-library'
import { isReadOnlySaveError } from './pure-utils'

export const COLLECT_HANDLE_PRESETS: readonly number[] = [0, 24, 48, 72]

export interface CollectProjectToFolderOptions {
  readonly projectId: string
  readonly destinationDir: string
  readonly mode: ProjectCollectMode
  readonly handleFrames: number
  readonly onBeforeCollect?: () => Promise<void>
}

async function resolveProjectMediaPaths(projectId: string): Promise<Record<string, string>> {
  const host = getHostBridge()
  const mediaIds = await getProjectMediaIds(projectId)
  const { mediaLibraryService } = await importMediaLibraryService()
  const resolved: Record<string, string> = {}

  for (const mediaId of mediaIds) {
    const media = await mediaLibraryService.getMedia(mediaId)
    if (!media) continue
    if (media.filePath) {
      resolved[mediaId] = media.filePath
    } else if (media.storageType === 'workspace' && media.opfsPath && host?.workspace) {
      try {
        resolved[mediaId] = await host.workspace.resolvePath(media.opfsPath)
      } catch {
        // Ignore unresolvable workspace entries; native collector validates required paths.
      }
    }
  }
  return resolved
}

export async function collectProjectToFolder(
  options: CollectProjectToFolderOptions,
): Promise<ProjectCollectSummary> {
  const host = getHostBridge()
  if (!host?.projectCollect) {
    throw new Error('Collect Project Files requires the native desktop runtime')
  }

  let preferPersisted = false
  if (options.onBeforeCollect) {
    try {
      await options.onBeforeCollect()
    } catch (err) {
      if (!isReadOnlySaveError(err)) throw err
      preferPersisted = true
    }
  }

  let projectJson = ''
  if (!preferPersisted && host.session) {
    try {
      projectJson = await host.session.projectJson()
    } catch {
      projectJson = ''
    }
  }

  if (!projectJson) {
    const stored = await getProject(options.projectId)
    if (stored) {
      projectJson = JSON.stringify(stored)
    } else if (preferPersisted && host.session) {
      try {
        projectJson = await host.session.projectJson()
      } catch {
        projectJson = ''
      }
    }
  }

  if (!projectJson) {
    throw new Error(`Project not found: ${options.projectId}`)
  }

  const mediaFiles = await resolveProjectMediaPaths(options.projectId)
  const request: ProjectCollectRequest = {
    projectJson,
    destinationDir: options.destinationDir,
    mode: options.mode,
    handleFrames: options.mode === 'trimmed' ? Math.max(0, Math.round(options.handleFrames)) : 0,
    mediaFiles,
  }
  return host.projectCollect.collect(request)
}
