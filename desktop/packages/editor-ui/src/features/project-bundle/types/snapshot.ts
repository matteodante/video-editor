import type { Project } from '@/types/project'
import type { MediaMetadata } from '@/types/storage'

export const SNAPSHOT_VERSION = '1.0'

export interface SnapshotMediaReference {
  id: string
  fileName: string
  fileSize: number
  mimeType: string
  duration: number
  width: number
  height: number
  fps: number
  codec: string
  bitrate: number
  contentHash?: string
}

export interface ProjectSnapshot {
  version: string
  exportedAt: string
  editorVersion: string
  project: Project
  mediaReferences: SnapshotMediaReference[]
  checksum?: string
}

export interface SnapshotValidationResult {
  valid: boolean
  errors: SnapshotValidationError[]
  warnings: SnapshotValidationWarning[]
}

export interface SnapshotValidationError {
  path: string
  message: string
  code: 'invalid_type' | 'missing_field' | 'invalid_value' | 'schema_mismatch'
}

export interface SnapshotValidationWarning {
  path: string
  message: string
  code: 'deprecated_field' | 'unknown_field' | 'version_mismatch' | 'missing_media'
}

export interface SnapshotImportOptions {
  generateNewIds?: boolean
  newProjectName?: string
  skipValidation?: boolean
  matchMediaByHash?: boolean
  matchMediaByName?: boolean
}

export interface SnapshotImportResult {
  project: Project
  matchedMedia: Array<{
    snapshotMediaId: string
    localMediaId: string
    matchType: 'hash' | 'name' | 'exact'
  }>
  unmatchedMedia: string[]
  warnings: string[]
}

export interface SnapshotExportOptions {
  includeMediaReferences?: boolean
  prettyPrint?: boolean
  includeChecksum?: boolean
  stripVolatileFields?: boolean
}

export function mediaToSnapshotReference(media: MediaMetadata): SnapshotMediaReference {
  return {
    id: media.id,
    fileName: media.fileName,
    fileSize: media.fileSize,
    mimeType: media.mimeType,
    duration: media.duration,
    width: media.width,
    height: media.height,
    fps: media.fps,
    codec: media.codec,
    bitrate: media.bitrate,
    contentHash: media.contentHash,
  }
}
