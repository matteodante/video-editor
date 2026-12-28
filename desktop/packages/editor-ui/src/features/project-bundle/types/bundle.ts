import type { Project, ProjectTimeline } from '@/types/project'
import { getBrandExtension } from '@/extensions'

interface BundleShadowPieceEntry {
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

export const DEFAULT_BRAND_FILE_SLUG = 'veproj'
export const LEGACY_BUNDLE_EXTENSION = '.freecut.zip'
export const BUNDLE_EXTENSION = `.${DEFAULT_BRAND_FILE_SLUG}.zip`

function escapeRegex(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
}

export function getBrandFileSlug(): string {
  const raw = getBrandExtension().mcpServerName?.trim()
  if (raw) {
    const slug = raw
      .toLowerCase()
      .replace(/[^a-z0-9-]+/g, '-')
      .replace(/^-+|-+$/g, '')
    if (slug) return slug
  }
  return DEFAULT_BRAND_FILE_SLUG
}

export function getBundleExtension(): string {
  return `.${getBrandFileSlug()}.zip`
}

export function getSnapshotJsonExtension(): string {
  return `.${getBrandFileSlug()}.json`
}

export function isSupportedBundleFilename(fileName: string): boolean {
  const slug = escapeRegex(getBrandFileSlug())
  return new RegExp(`\\.(?:${slug}|${DEFAULT_BRAND_FILE_SLUG}|freecut)(\\s*\\(\\d+\\))?\\.zip$`, 'i').test(
    fileName,
  )
}

export function stripBundleExtension(fileName: string): string {
  const slug = escapeRegex(getBrandFileSlug())
  return fileName
    .replace(/\.zip$/i, '')
    .replace(/\s*\(\d+\)$/, '')
    .replace(new RegExp(`\\.(?:${slug}|${DEFAULT_BRAND_FILE_SLUG}|freecut)$`, 'i'), '')
}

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

interface BundleAnimationPresetsEntry {
  relativePath: string
  count: number
}

export const BUNDLE_ANIMATION_PRESETS_PATH = 'animation-presets.json'

interface BundleMediaEntry {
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
