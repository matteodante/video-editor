import { sanitizeBundleDirectoryName, sanitizeBundleFileName } from './pure-utils'

interface FileSystemServiceError {
  type: 'permission_denied' | 'user_cancelled' | 'write_failed' | 'unknown'
  message: string
  originalError?: unknown
}

async function pickDirectory(options?: DirectoryPickerOptions): Promise<FileSystemDirectoryHandle> {
  try {
    return await window.showDirectoryPicker({
      mode: 'readwrite',
      startIn: 'documents',
      ...options,
    })
  } catch (error) {
    if (error instanceof DOMException) {
      if (error.name === 'AbortError') {
        throw createError('user_cancelled', 'User cancelled directory selection')
      }
      if (error.name === 'NotAllowedError') {
        throw createError('permission_denied', 'Permission denied to access directory')
      }
    }
    throw createError('unknown', 'Failed to pick directory', error)
  }
}

async function getOrCreateSubdirectory(
  parent: FileSystemDirectoryHandle,
  name: string,
): Promise<FileSystemDirectoryHandle> {
  try {
    return await parent.getDirectoryHandle(sanitizeBundleDirectoryName(name), {
      create: true,
    })
  } catch (error) {
    if (error instanceof DOMException && error.name === 'NotAllowedError') {
      throw createError('permission_denied', `Permission denied to create directory: ${name}`)
    }
    throw createError('unknown', `Failed to create directory: ${name}`, error)
  }
}

async function writeFile(
  directory: FileSystemDirectoryHandle,
  fileName: string,
  content: Blob | ArrayBuffer | Uint8Array,
): Promise<FileSystemFileHandle> {
  try {
    const fileHandle = await directory.getFileHandle(sanitizeBundleFileName(fileName), {
      create: true,
    })

    const writable = await fileHandle.createWritable()
    try {
      if (content instanceof Blob) {
        await writable.write(content)
      } else if (content instanceof Uint8Array) {
        await writable.write(content as unknown as BufferSource)
      } else {
        await writable.write(content as BufferSource)
      }
    } finally {
      await writable.close()
    }

    return fileHandle
  } catch (error) {
    if (error instanceof DOMException) {
      if (error.name === 'NotAllowedError') {
        throw createError('permission_denied', `Permission denied to write file: ${fileName}`)
      }
      if (error.name === 'QuotaExceededError') {
        throw createError('write_failed', `Not enough disk space to write: ${fileName}`)
      }
    }
    throw createError('write_failed', `Failed to write file: ${fileName}`, error)
  }
}

async function fileExists(
  directory: FileSystemDirectoryHandle,
  fileName: string,
): Promise<boolean> {
  try {
    await directory.getFileHandle(fileName)
    return true
  } catch {
    return false
  }
}

async function getUniqueFileName(
  directory: FileSystemDirectoryHandle,
  fileName: string,
): Promise<string> {
  if (!(await fileExists(directory, fileName))) {
    return fileName
  }

  const ext = fileName.lastIndexOf('.')
  const baseName = ext > 0 ? fileName.substring(0, ext) : fileName
  const extension = ext > 0 ? fileName.substring(ext) : ''

  let counter = 1
  let newName: string
  do {
    newName = `${baseName}_${counter}${extension}`
    counter++
  } while (await fileExists(directory, newName))

  return newName
}

function createError(
  type: FileSystemServiceError['type'],
  message: string,
  originalError?: unknown,
): FileSystemServiceError {
  return { type, message, originalError }
}

export const fileSystemService = {
  pickDirectory,
  getOrCreateSubdirectory,
  writeFile,
  fileExists,
  getUniqueFileName,
}
