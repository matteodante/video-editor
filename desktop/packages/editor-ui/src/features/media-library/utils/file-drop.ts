import { i18n } from '@/i18n'
import { rememberHandleFilePath } from '../services/linked-media-source'
import { importProblem } from './import-feedback'
import { getMediaType, getMimeType, validateMediaFileContent } from './validation'

export interface ExtractedMediaFileEntry {
  handle: FileSystemFileHandle
  file: File
  sourcePath?: string
  mediaType: 'video' | 'audio' | 'image' | 'lottie' | 'gltf' | 'unknown'
}

export interface ExtractedMediaFileDropResult {
  supported: boolean
  entries: ExtractedMediaFileEntry[]
  errors: string[]
}

export async function extractValidMediaFileEntriesFromDataTransfer(
  dataTransfer: DataTransfer,
): Promise<ExtractedMediaFileDropResult> {
  const host = typeof window !== 'undefined' ? window.editorHost : undefined
  const items = Array.from(dataTransfer.items).filter((item) =>
    item.kind === 'file' && 'getAsFileSystemHandle' in item,
  )
  // Only the original drop File has a native path. Capture it and all handles before yielding.
  const handles = await Promise.all(items.map(async (item) => {
    const file = item.getAsFile()
    const sourcePath = file && host?.files?.getPathForFile(file) || undefined
    try {
      return { file, sourcePath, handle: await item.getAsFileSystemHandle() }
    } catch {
      return { file, sourcePath, handle: null }
    }
  }))
  const entries: ExtractedMediaFileEntry[] = []
  const errors: string[] = []
  for (const { file: original, sourcePath, handle } of handles) {
    if (!handle) {
      errors.push(importProblem(original?.name ?? i18n.t('media.info.source'), 'read'))
      continue
    }
    if (handle.kind !== 'file') {
      errors.push(`${handle.name} — ${i18n.t('media.grid.folderDropUnsupported')}`)
      continue
    }
    const fileHandle = handle as FileSystemFileHandle
    if (sourcePath) rememberHandleFilePath(fileHandle, sourcePath)
    try {
      const file = original ?? await fileHandle.getFile()
      const mediaType = getMediaType(getMimeType(file))
      const validation = await validateMediaFileContent(file, sourcePath)
      if (!validation.valid) {
        errors.push(importProblem(file.name, !file.size ? 'empty' : mediaType === 'unknown' ? 'unsupported' : 'read'))
        continue
      }
      entries.push({ handle: fileHandle, file, sourcePath, mediaType })
    } catch {
      errors.push(importProblem(handle.name, 'read'))
    }
  }
  return { supported: items.length > 0, entries, errors }
}
