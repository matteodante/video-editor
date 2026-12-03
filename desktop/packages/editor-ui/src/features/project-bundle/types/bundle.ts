import type { Project, ProjectTimeline } from '@/types/project'

export interface BundleShadowPieceEntry {
  originalMediaId: string
  path: string
  relativePath: string
  fileName: string
  fileSize: number
  sha256: string
}

type BundleTimelineItem = Omit<ProjectTimeline['items'][number], 'mediaId'> & {
  mediaRef?: string
  [key: string]: unknown
}

type BundleComposition = Omit<NonNullable<ProjectTimeline['compositions']>[number], 'items'> & {
  items: BundleTimelineItem[]
}

type BundleTimeline = Omit<ProjectTimeline, 'items' | 'compositions'> & {
  items: BundleTimelineItem[]
  compositions?: BundleComposition[]
}

export const BUNDLE_VERSION = '1.0'

export const BUNDLE_EXTENSION = '.freecut.zip'

export interface BundleManifest {
  version: string
  createdAt: number
  editorVersion: string
  projectId: string
  projectName: string
  media: BundleMediaEntry[]
  animationPresets?: BundleAnimationPresetsEntry
  shadowPieces?: BundleShadowPieceEntry[]
  checksum: string
}

export interface BundleAnimationPresetsEntry {
  relativePath: string
  count: number
}

export const BUNDLE_ANIMATION_PRESETS_PATH = 'animation-presets.json'

export interface BundleMediaEntry {
  originalId: string
  relativePath: string
  fileName: string
  fileSize: number
  sha256: string
  mimeType: string
  metadata: {
    duration: number
    width: number
    height: number
    fps: number
    codec: string
    bitrate: number
  }
}

export interface BundleProject extends Omit<Project, 'id' | 'timeline'> {
  id: string
  timeline?: BundleTimeline
}

export interface ExportProgress {
  percent: number
  stage: 'collecting' | 'hashing' | 'packaging' | 'complete'
  currentFile?: string
}

export interface ImportProgress {
  percent: number
  stage:
    | 'validating'
    | 'selecting_directory'
    | 'extracting'
    | 'importing_media'
    | 'linking'
    | 'complete'
  currentFile?: string
}

export interface ImportConflict {
  type: 'project_name' | 'media_duplicate'
  description: string
  resolution: 'rename' | 'skip' | 'replace'
  originalValue?: string
  suggestedValue?: string
}

export interface ImportOptions {
  newProjectName?: string
  skipDuplicateMedia?: boolean
  destinationDirectory?: FileSystemDirectoryHandle
}

export interface ExportResult {
  blob?: Blob
  filename: string
  size: number
  mediaCount: number
}

export interface ImportResult {
  project: Project
  mediaImported: number
  mediaSkipped: number
  conflicts: ImportConflict[]
}
