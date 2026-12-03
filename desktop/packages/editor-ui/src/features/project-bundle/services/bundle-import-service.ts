import { unzip } from 'fflate'
import type { Project } from '@/types/project'
import type { MediaMetadata, ThumbnailData } from '@/types/storage'
import type {
  BundleManifest,
  BundleProject,
  ImportProgress,
  ImportResult,
  ImportOptions,
  ImportConflict,
} from '../types/bundle'
import {
  createProject,
  createMedia,
  saveThumbnail,
  saveProjectThumbnail,
  associateMediaWithProject,
  updateProject,
  saveAnimationPresets,
  sanitizeAnimationPresets,
} from '@/_legacy/infrastructure/storage'
import { generateThumbnail } from '@/features/project-bundle/deps/media-library'
import { createLogger } from '@/shared/logging/logger'
import { fileSystemService } from './file-system-service'
import { restoreTimelineFromBundle } from './bundle-timeline'
import { getEditorExtensions } from '@/extensions'

const logger = createLogger('BundleImportService')

export async function importProjectBundle(
  file: File,
  destinationDirectory: FileSystemDirectoryHandle,
  options: Omit<ImportOptions, 'destinationDirectory'> = {},
  onProgress?: (progress: ImportProgress) => void,
): Promise<ImportResult> {
  const conflicts: ImportConflict[] = []

  onProgress?.({ percent: 0, stage: 'validating' })
  const validation = await validateBundle(file)
  if (!validation.valid || !validation.manifest) {
    throw new Error(`Invalid bundle: ${validation.errors.join(', ')}`)
  }

  const manifest = validation.manifest
  onProgress?.({ percent: 10, stage: 'validating' })

  const files = await unzipBundle(file)
  const bundleProject = JSON.parse(new TextDecoder().decode(files['project.json'])) as BundleProject

  const projectName = options.newProjectName ?? bundleProject.name
  const projectDir = await fileSystemService.getOrCreateSubdirectory(
    destinationDirectory,
    projectName,
  )

  onProgress?.({ percent: 20, stage: 'extracting' })
  const mediaIdMap = new Map<string, string>()
  const totalMedia = manifest.media.length
  let imported = 0
  let skipped = 0

  for (const entry of manifest.media) {
    const percent = 20 + ((manifest.media.indexOf(entry) + 1) / totalMedia) * 50

    onProgress?.({
      percent,
      stage: 'extracting',
      currentFile: entry.fileName,
    })

    try {
      const fileData = files[entry.relativePath]
      if (!fileData) {
        logger.warn(`Missing file in bundle: ${entry.relativePath}`)
        skipped++
        continue
      }

      const uniqueFileName = await fileSystemService.getUniqueFileName(projectDir, entry.fileName)

      const fileHandle = await fileSystemService.writeFile(projectDir, uniqueFileName, fileData)

      const newMediaId = crypto.randomUUID()
      mediaIdMap.set(entry.originalId, newMediaId)

      onProgress?.({
        percent,
        stage: 'importing_media',
        currentFile: entry.fileName,
      })

      let thumbnailId: string | undefined
      try {
        const extractedFile = await fileHandle.getFile()
        const thumbnailBlob = await generateThumbnail(extractedFile)
        thumbnailId = crypto.randomUUID()

        const thumbnailData: ThumbnailData = {
          id: thumbnailId,
          mediaId: newMediaId,
          blob: thumbnailBlob,
          timestamp: 1,
          width: 320,
          height: 180,
        }
        await saveThumbnail(thumbnailData)
      } catch (thumbnailError) {
        logger.warn(`Failed to generate thumbnail for ${entry.fileName}:`, thumbnailError)
      }

      const mediaMetadata: MediaMetadata = {
        id: newMediaId,
        storageType: 'handle',
        fileHandle,
        fileName: uniqueFileName,
        fileSize: entry.fileSize,
        mimeType: entry.mimeType,
        contentHash: entry.sha256,
        duration: entry.metadata.duration,
        width: entry.metadata.width,
        height: entry.metadata.height,
        fps: entry.metadata.fps,
        codec: entry.metadata.codec,
        bitrate: entry.metadata.bitrate,
        thumbnailId,
        tags: [],
        createdAt: Date.now(),
        updatedAt: Date.now(),
      }

      await createMedia(mediaMetadata)
      imported++
    } catch (error) {
      logger.error(`Failed to import media ${entry.fileName}:`, error)
      conflicts.push({
        type: 'media_duplicate',
        description: `Failed to import: ${entry.fileName}`,
        resolution: 'skip',
        originalValue: entry.fileName,
      })
      skipped++
    }
  }

  await getEditorExtensions().mediaLifecycle?.restoreBundleExtras?.(
    manifest.shadowPieces,
    files,
    mediaIdMap,
  )

  onProgress?.({ percent: 85, stage: 'linking' })

  const newProjectId = crypto.randomUUID()
  const importNote = `Imported from Project ${bundleProject.name}`
  const project: Project = {
    id: newProjectId,
    name: projectName,
    description: bundleProject.description
      ? `${bundleProject.description}\n\n${importNote}`
      : importNote,
    createdAt: Date.now(),
    updatedAt: Date.now(),
    duration: bundleProject.duration,
    thumbnail: bundleProject.thumbnail,
    metadata: bundleProject.metadata,
    rootFolderName: projectName,
    timeline: restoreShadowTimeline(
      restoreTimelineFromBundle(bundleProject.timeline, mediaIdMap),
      mediaIdMap,
    ),
  }

  await createProject(project)

  const coverData = files['cover.jpg']
  if (coverData) {
    try {
      const blob = new Blob([new Uint8Array(coverData)], { type: 'image/jpeg' })
      const thumbnailId = `project:${newProjectId}:cover`
      await saveProjectThumbnail(newProjectId, blob)
      project.thumbnailId = thumbnailId
      await updateProject(newProjectId, { thumbnailId })
    } catch (err) {
      logger.warn('Could not restore project thumbnail:', err)
    }
  }

  const presetsPath = manifest.animationPresets?.relativePath
  const presetsData = presetsPath ? files[presetsPath] : undefined
  if (presetsData) {
    try {
      const parsed: unknown = JSON.parse(new TextDecoder().decode(presetsData))
      const presets = sanitizeAnimationPresets(parsed)
      if (presets.length > 0) {
        await saveAnimationPresets(newProjectId, presets)
      }
    } catch (err) {
      logger.warn('Could not restore animation presets:', err)
    }
  }

  onProgress?.({ percent: 95, stage: 'linking' })

  for (const [, newMediaId] of mediaIdMap) {
    await associateMediaWithProject(newProjectId, newMediaId)
  }

  onProgress?.({ percent: 100, stage: 'complete' })

  return {
    project,
    mediaImported: imported,
    mediaSkipped: skipped,
    conflicts,
  }
}

function restoreShadowTimeline(
  timeline: Project['timeline'],
  mediaIdMap: Map<string, string>,
): Project['timeline'] {
  if (!timeline) return timeline
  const remap = getEditorExtensions().mediaLifecycle?.remapTimelineAfterImport
  return remap ? remap(timeline, mediaIdMap) : timeline
}

async function unzipBundle(file: File): Promise<Record<string, Uint8Array>> {
  const buffer = await file.arrayBuffer()
  return new Promise((resolve, reject) => {
    unzip(new Uint8Array(buffer), (err, result) => {
      if (err) reject(err)
      else resolve(result)
    })
  })
}

async function validateBundle(file: File): Promise<{
  valid: boolean
  manifest?: BundleManifest
  errors: string[]
}> {
  const errors: string[] = []

  try {
    const files = await unzipBundle(file)

    if (!files['manifest.json']) {
      errors.push('Missing manifest.json')
      return { valid: false, errors }
    }

    const manifest: BundleManifest = JSON.parse(new TextDecoder().decode(files['manifest.json']))

    if (!files['project.json']) {
      errors.push('Missing project.json')
      return { valid: false, manifest, errors }
    }

    const manifestForHash = { ...manifest, checksum: '' }
    const computedHashBuffer = await crypto.subtle.digest(
      'SHA-256',
      new TextEncoder().encode(JSON.stringify(manifestForHash)),
    )
    const computedChecksum = Array.from(new Uint8Array(computedHashBuffer))
      .map((b) => b.toString(16).padStart(2, '0'))
      .join('')

    if (computedChecksum !== manifest.checksum) {
      errors.push('Checksum mismatch - file may be corrupted')
      return { valid: false, manifest, errors }
    }

    for (const media of manifest.media) {
      if (!files[media.relativePath]) {
        errors.push(`Missing media file: ${media.fileName}`)
      }
    }

    if (manifest.animationPresets && !files[manifest.animationPresets.relativePath]) {
      errors.push('Missing animation presets file')
    }

    for (const piece of manifest.shadowPieces ?? []) {
      if (!files[piece.relativePath]) {
        errors.push(`Missing shadow piece file: ${piece.fileName}`)
      }
    }

    return {
      valid: errors.length === 0,
      manifest,
      errors,
    }
  } catch (error) {
    errors.push(error instanceof Error ? error.message : 'Unknown error')
    return { valid: false, errors }
  }
}
