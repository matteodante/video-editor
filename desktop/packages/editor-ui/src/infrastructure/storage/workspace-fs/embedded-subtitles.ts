import { createLogger } from '@/shared/logging/logger'
import type { EmbeddedSubtitleTrack } from '@/shared/utils/matroska-subtitles'

import { mediaCacheDir } from './paths'
import { requireWorkspaceRoot } from './root'
import { readJson, writeJsonAtomic } from './fs-primitives'

const logger = createLogger('WorkspaceFS:EmbeddedSubtitles')

const SIDECAR_FILENAME = 'embedded-subtitles.json'
const CURRENT_SIDECAR_VERSION = 1 as const

export interface EmbeddedSubtitleSidecar {
  schemaVersion: typeof CURRENT_SIDECAR_VERSION
  mediaId: string
  scannedAt: number
  fileSize: number
  fileLastModified?: number
  tracks: EmbeddedSubtitleTrack[]
}

function sidecarPath(mediaId: string): string[] {
  return [...mediaCacheDir(mediaId), SIDECAR_FILENAME]
}

export async function getEmbeddedSubtitleSidecar(
  mediaId: string,
  fingerprint: { fileSize: number; fileLastModified?: number },
): Promise<EmbeddedSubtitleSidecar | null> {
  try {
    const root = requireWorkspaceRoot()
    const saved = await readJson<EmbeddedSubtitleSidecar>(root, sidecarPath(mediaId))
    if (!saved) return null
    if (saved.schemaVersion !== CURRENT_SIDECAR_VERSION) return null
    if (saved.fileSize !== fingerprint.fileSize) return null
    if (
      saved.fileLastModified !== undefined &&
      fingerprint.fileLastModified !== undefined &&
      saved.fileLastModified !== fingerprint.fileLastModified
    ) {
      return null
    }
    return saved
  } catch (error) {
    logger.warn(`getEmbeddedSubtitleSidecar(${mediaId}) failed`, error)
    return null
  }
}

export async function saveEmbeddedSubtitleSidecar(
  mediaId: string,
  fingerprint: { fileSize: number; fileLastModified?: number },
  tracks: readonly EmbeddedSubtitleTrack[],
): Promise<EmbeddedSubtitleSidecar> {
  const sidecar: EmbeddedSubtitleSidecar = {
    schemaVersion: CURRENT_SIDECAR_VERSION,
    mediaId,
    scannedAt: Date.now(),
    fileSize: fingerprint.fileSize,
    fileLastModified: fingerprint.fileLastModified,
    tracks: [...tracks],
  }
  try {
    const root = requireWorkspaceRoot()
    await writeJsonAtomic(root, sidecarPath(mediaId), sidecar)
    return sidecar
  } catch (error) {
    logger.warn(`saveEmbeddedSubtitleSidecar(${mediaId}) failed`, error)
    throw new Error(`Failed to cache embedded subtitle tracks for ${mediaId}`)
  }
}
