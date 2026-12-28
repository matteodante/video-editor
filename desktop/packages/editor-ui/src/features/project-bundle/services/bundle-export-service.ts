import { Zip, ZipPassThrough, ZipDeflate } from 'fflate'
import type { MediaMetadata } from '@/types/storage'
import {
  BundleManifest,
  BundleProject,
  ExportProgress,
  ExportResult,
  BUNDLE_VERSION,
  BUNDLE_ANIMATION_PRESETS_PATH,
  getBundleExtension,
} from '../types/bundle'
import {
  getProject,
  getProjectMediaIds,
  loadProjectThumbnail,
  readAnimationPresets,
} from '@/infrastructure/storage'
import {
  importMediaLibraryService,
  computeContentHashFromBuffer,
} from '@/features/project-bundle/deps/media-library'

import { createLogger } from '@/shared/logging/logger'
import { convertTimelineForBundle } from './bundle-timeline'
import { getEditorExtensions } from '@/extensions'
import {
  computeBundleManifestChecksum,
  getUniqueBundleFileName,
  sanitizeDownloadFilename,
} from './pure-utils'

const logger = createLogger('BundleExportService')

const APP_VERSION = '1.0.0'

async function addAnimationPresetsToBundle(
  projectId: string,
  manifest: BundleManifest,
  addFile: (relativePath: string, contents: Uint8Array) => void,
): Promise<number> {
  const presets = await readAnimationPresets(projectId)
  if (presets.length === 0) return 0

  const contents = new TextEncoder().encode(JSON.stringify({ version: 4, presets }, null, 2))
  addFile(BUNDLE_ANIMATION_PRESETS_PATH, contents)

  manifest.animationPresets = {
    relativePath: BUNDLE_ANIMATION_PRESETS_PATH,
    count: presets.length,
  }
  return presets.length
}

async function addShadowPiecesToZip(
  project: Awaited<ReturnType<typeof getProject>> & object,
  manifest: BundleManifest,
  zip: Zip,
): Promise<void> {
  const addBundleExtras = getEditorExtensions().mediaLifecycle?.addBundleExtras
  if (!addBundleExtras) return
  const entries = await addBundleExtras(project.timeline, (relativePath, contents) => {
    const pieceFile = new ZipPassThrough(relativePath)
    zip.add(pieceFile)
    pieceFile.push(contents, true)
  })
  if (entries.length > 0) manifest.shadowPieces = entries as BundleManifest['shadowPieces']
}

export async function exportProjectBundle(
  projectId: string,
  onProgress?: (progress: ExportProgress) => void,
): Promise<ExportResult> {
  onProgress?.({ percent: 0, stage: 'collecting' })

  const project = await getProject(projectId)
  if (!project) {
    throw new Error(`Project not found: ${projectId}`)
  }

  const mediaIds = await getProjectMediaIds(projectId)
  const { mediaLibraryService } = await importMediaLibraryService()
  onProgress?.({ percent: 10, stage: 'collecting' })

  const mediaItems: MediaMetadata[] = []
  for (const mediaId of mediaIds) {
    const media = await mediaLibraryService.getMedia(mediaId)
    if (media) {
      mediaItems.push(media)
    }
  }

  const totalItems = mediaItems.length
  onProgress?.({ percent: 15, stage: 'hashing' })

  const chunks: Uint8Array[] = []
  let zipError: Error | null = null
  const zip = new Zip((err, chunk) => {
    if (err) {
      zipError = err
      return
    }
    if (chunk) chunks.push(chunk)
  })

  const manifest: BundleManifest = {
    version: BUNDLE_VERSION,
    createdAt: Date.now(),
    editorVersion: APP_VERSION,
    projectId: project.id,
    projectName: project.name,
    media: [],
    checksum: '',
  }

  const usedFilenames = new Set<string>()

  onProgress?.({ percent: 20, stage: 'packaging' })

  for (let i = 0; i < mediaItems.length; i++) {
    if (zipError) break

    const media = mediaItems[i]
    if (!media) continue

    const progress = 20 + ((i + 1) / totalItems) * 60

    onProgress?.({
      percent: progress,
      stage: 'packaging',
      currentFile: media.fileName,
    })

    const blob = await mediaLibraryService.getMediaFile(media.id)
    if (!blob) {
      logger.warn(`Could not get file for media: ${media.id}`)
      continue
    }

    const buffer = await blob.arrayBuffer()

    const hash = media.contentHash || (await computeContentHashFromBuffer(buffer))

    const bundleFileName = getUniqueBundleFileName(usedFilenames, hash, media.fileName)
    usedFilenames.add(`${hash}/${bundleFileName}`)

    const relativePath = `media/${hash}/${bundleFileName}`

    manifest.media.push({
      originalId: media.id,
      relativePath,
      fileName: media.fileName,
      fileSize: media.fileSize,
      sha256: hash,
      mimeType: media.mimeType,
      metadata: {
        duration: media.duration,
        width: media.width,
        height: media.height,
        fps: media.fps,
        codec: media.codec,
        bitrate: media.bitrate,
      },
    })

    const mediaFile = new ZipPassThrough(relativePath)
    zip.add(mediaFile)
    mediaFile.push(new Uint8Array(buffer), true)
  }

  if (zipError) throw zipError

  onProgress?.({ percent: 85, stage: 'packaging' })

  const bundleProject: BundleProject = {
    ...project,
    timeline: project.timeline
      ? (getEditorExtensions().mediaLifecycle?.stripTimelineForBundle?.(
          convertTimelineForBundle(project.timeline),
        ) ?? convertTimelineForBundle(project.timeline))
      : undefined,
  }

  const projectFile = new ZipDeflate('project.json')
  zip.add(projectFile)
  projectFile.push(new TextEncoder().encode(JSON.stringify(bundleProject, null, 2)), true)

  if (project.thumbnailId) {
    try {
      const thumbnailBlob = await loadProjectThumbnail(project.id)
      if (thumbnailBlob) {
        const thumbnailBuffer = await thumbnailBlob.arrayBuffer()
        const thumbnailFile = new ZipPassThrough('cover.jpg')
        zip.add(thumbnailFile)
        thumbnailFile.push(new Uint8Array(thumbnailBuffer), true)
      }
    } catch (err) {
      logger.warn('Could not export project thumbnail:', err)
    }
  }

  await addAnimationPresetsToBundle(project.id, manifest, (relativePath, contents) => {
    const presetsFile = new ZipDeflate(relativePath)
    zip.add(presetsFile)
    presetsFile.push(contents, true)
  })

  await addShadowPiecesToZip(project, manifest, zip)

  manifest.checksum = await computeBundleManifestChecksum(manifest)

  const manifestFile = new ZipDeflate('manifest.json')
  zip.add(manifestFile)
  manifestFile.push(new TextEncoder().encode(JSON.stringify(manifest, null, 2)), true)

  zip.end()

  if (zipError) throw zipError

  onProgress?.({ percent: 100, stage: 'complete' })

  const totalSize = chunks.reduce((acc, chunk) => acc + chunk.length, 0)
  const result = new Uint8Array(totalSize)
  let offset = 0
  for (const chunk of chunks) {
    result.set(chunk, offset)
    offset += chunk.length
  }

  const blob = new Blob([result], { type: 'application/zip' })
  const filename =
    sanitizeDownloadFilename(project.name, { fallback: 'untitled' }) + getBundleExtension()

  return {
    blob,
    filename,
    size: blob.size,
    mediaCount: manifest.media.length,
  }
}

export async function exportProjectBundleStreaming(
  projectId: string,
  fileHandle: FileSystemFileHandle,
  onProgress?: (progress: ExportProgress) => void,
): Promise<ExportResult> {
  const writable = await fileHandle.createWritable()
  let totalSize = 0
  const writePromises: Promise<void>[] = []
  let zipError: Error | null = null

  try {
    onProgress?.({ percent: 0, stage: 'collecting' })

    const project = await getProject(projectId)
    if (!project) {
      throw new Error(`Project not found: ${projectId}`)
    }

    const mediaIds = await getProjectMediaIds(projectId)
    const { mediaLibraryService } = await importMediaLibraryService()
    onProgress?.({ percent: 10, stage: 'collecting' })

    const mediaItems: MediaMetadata[] = []
    for (const mediaId of mediaIds) {
      const media = await mediaLibraryService.getMedia(mediaId)
      if (media) {
        mediaItems.push(media)
      }
    }

    const totalItems = mediaItems.length
    onProgress?.({ percent: 15, stage: 'hashing' })

    const zip = new Zip((err, chunk) => {
      if (err) {
        zipError = err
        return
      }
      if (chunk) {
        totalSize += chunk.length
        writePromises.push(writable.write(chunk as Uint8Array<ArrayBuffer>))
      }
    })

    const manifest: BundleManifest = {
      version: BUNDLE_VERSION,
      createdAt: Date.now(),
      editorVersion: APP_VERSION,
      projectId: project.id,
      projectName: project.name,
      media: [],
      checksum: '',
    }

    const usedFilenames = new Set<string>()

    onProgress?.({ percent: 20, stage: 'packaging' })

    for (let i = 0; i < mediaItems.length; i++) {
      const media = mediaItems[i]
      if (!media) continue

      const progress = 20 + ((i + 1) / totalItems) * 60
      onProgress?.({
        percent: progress,
        stage: 'packaging',
        currentFile: media.fileName,
      })

      const blob = await mediaLibraryService.getMediaFile(media.id)
      if (!blob) {
        logger.warn(`Could not get file for media: ${media.id}`)
        continue
      }

      const buffer = await blob.arrayBuffer()
      const hash = media.contentHash || (await computeContentHashFromBuffer(buffer))

      const bundleFileName = getUniqueBundleFileName(usedFilenames, hash, media.fileName)
      usedFilenames.add(`${hash}/${bundleFileName}`)

      const relativePath = `media/${hash}/${bundleFileName}`

      manifest.media.push({
        originalId: media.id,
        relativePath,
        fileName: media.fileName,
        fileSize: media.fileSize,
        sha256: hash,
        mimeType: media.mimeType,
        metadata: {
          duration: media.duration,
          width: media.width,
          height: media.height,
          fps: media.fps,
          codec: media.codec,
          bitrate: media.bitrate,
        },
      })

      const mediaFile = new ZipPassThrough(relativePath)
      zip.add(mediaFile)
      mediaFile.push(new Uint8Array(buffer), true)

      if (zipError) break
    }

    if (zipError) throw zipError

    onProgress?.({ percent: 85, stage: 'packaging' })

    const bundleProject: BundleProject = {
      ...project,
      timeline: project.timeline
        ? (getEditorExtensions().mediaLifecycle?.stripTimelineForBundle?.(
          convertTimelineForBundle(project.timeline),
        ) ?? convertTimelineForBundle(project.timeline))
        : undefined,
    }

    const projectFile = new ZipDeflate('project.json')
    zip.add(projectFile)
    projectFile.push(new TextEncoder().encode(JSON.stringify(bundleProject, null, 2)), true)

    if (project.thumbnailId) {
      try {
        const thumbnailBlob = await loadProjectThumbnail(project.id)
        if (thumbnailBlob) {
          const thumbnailBuffer = await thumbnailBlob.arrayBuffer()
          const thumbnailFile = new ZipPassThrough('cover.jpg')
          zip.add(thumbnailFile)
          thumbnailFile.push(new Uint8Array(thumbnailBuffer), true)
        }
      } catch (err) {
        logger.warn('Could not export project thumbnail:', err)
      }
    }

    await addAnimationPresetsToBundle(project.id, manifest, (relativePath, contents) => {
      const presetsFile = new ZipDeflate(relativePath)
      zip.add(presetsFile)
      presetsFile.push(contents, true)
    })

    await addShadowPiecesToZip(project, manifest, zip)

    manifest.checksum = await computeBundleManifestChecksum(manifest)

    const manifestFile = new ZipDeflate('manifest.json')
    zip.add(manifestFile)
    manifestFile.push(new TextEncoder().encode(JSON.stringify(manifest, null, 2)), true)

    zip.end()

    if (zipError) throw zipError

    await Promise.all(writePromises)
    await writable.close()

    onProgress?.({ percent: 100, stage: 'complete' })

    const filename =
      sanitizeDownloadFilename(project.name, { fallback: 'untitled' }) + getBundleExtension()

    return {
      filename,
      size: totalSize,
      mediaCount: manifest.media.length,
    }
  } catch (err) {
    if (writePromises.length > 0) {
      await Promise.allSettled(writePromises)
    }
    try {
      await writable.abort()
    } catch {
      // Ignore abort errors
    }
    throw err
  }
}

export function downloadBundle(result: ExportResult): void {
  if (!result.blob) return

  const url = URL.createObjectURL(result.blob)
  const a = document.createElement('a')
  a.href = url
  a.download = result.filename
  document.body.appendChild(a)
  a.click()
  document.body.removeChild(a)
  URL.revokeObjectURL(url)
}
