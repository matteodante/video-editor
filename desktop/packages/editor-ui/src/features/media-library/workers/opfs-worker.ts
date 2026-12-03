import { createLogger } from '@/shared/logging/logger'

const logger = createLogger('OPFSWorker')

export interface OPFSWorkerMessage {
  type: 'save' | 'get' | 'delete' | 'list' | 'processUpload' | 'saveUpload'
  payload: {
    path?: string
    data?: ArrayBuffer
    directory?: string
    file?: File
    fileSize?: number
    targetPath?: string
  }
}

export interface OPFSWorkerResponse {
  success: boolean
  data?: ArrayBuffer | string[]
  hash?: string
  opfsPath?: string
  bytesWritten?: number
  error?: string
}

export interface UploadProgress {
  type: 'progress'
  bytesWritten: number
  percent: number
}

let opfsRoot: FileSystemDirectoryHandle | null = null

async function initOPFS(): Promise<FileSystemDirectoryHandle> {
  if (!opfsRoot) {
    opfsRoot = await navigator.storage.getDirectory()
  }
  return opfsRoot
}

async function navigateToDirectory(
  path: string,
): Promise<{ dir: FileSystemDirectoryHandle; fileName: string }> {
  const root = await initOPFS()
  const parts = path.split('/').filter((p) => p)

  if (parts.length === 0) {
    throw new Error('Invalid path')
  }

  let dir = root

  for (let i = 0; i < parts.length - 1; i++) {
    const part = parts[i]
    if (part) {
      dir = await dir.getDirectoryHandle(part, { create: true })
    }
  }

  const fileName = parts[parts.length - 1]
  if (!fileName) {
    throw new Error('Invalid path: missing filename')
  }

  return { dir, fileName }
}

async function saveFile(path: string, data: ArrayBuffer): Promise<void> {
  const { dir, fileName } = await navigateToDirectory(path)

  const fileHandle = await dir.getFileHandle(fileName, { create: true })

  const syncHandle = await fileHandle.createSyncAccessHandle()

  try {
    const buffer = new Uint8Array(data)

    syncHandle.truncate(0)

    syncHandle.write(buffer, { at: 0 })

    syncHandle.flush()
  } finally {
    syncHandle.close()
  }
}

async function getFile(path: string): Promise<ArrayBuffer> {
  const { dir, fileName } = await navigateToDirectory(path)

  try {
    const fileHandle = await dir.getFileHandle(fileName)
    const syncHandle = await fileHandle.createSyncAccessHandle()

    try {
      const size = syncHandle.getSize()
      const buffer = new ArrayBuffer(size)
      syncHandle.read(buffer, { at: 0 })
      return buffer
    } finally {
      syncHandle.close()
    }
  } catch (error) {
    if (error instanceof Error && error.name === 'NotFoundError') {
      throw new Error(`File not found: ${path}`)
    }
    throw error
  }
}

async function deleteFile(path: string): Promise<void> {
  const { dir, fileName } = await navigateToDirectory(path)

  try {
    await dir.removeEntry(fileName)
  } catch (error) {
    if (error instanceof Error && error.name === 'NotFoundError') {
      return
    }
    throw error
  }
}

async function listFiles(directory: string): Promise<string[]> {
  const root = await initOPFS()
  const parts = directory.split('/').filter((p) => p)

  let dir = root

  for (const part of parts) {
    try {
      dir = await dir.getDirectoryHandle(part)
    } catch (error) {
      if (error instanceof Error && error.name === 'NotFoundError') {
        return []
      }
      throw error
    }
  }

  const files: string[] = []

  for await (const [name, handle] of dir.entries()) {
    if (handle.kind === 'file') {
      files.push(name)
    }
  }

  return files
}

function getContentPath(contentHash: string): string {
  const shard1 = contentHash.substring(0, 2)
  const shard2 = contentHash.substring(2, 4)
  return `content/${shard1}/${shard2}/${contentHash}/data`
}

function bufferToHex(buffer: ArrayBuffer): string {
  const hashArray = Array.from(new Uint8Array(buffer))
  return hashArray.map((b) => b.toString(16).padStart(2, '0')).join('')
}

async function processUploadStreaming(
  file: File,
  onProgress?: (progress: { bytesWritten: number; percent: number }) => void,
): Promise<{ hash: string; bytesWritten: number; opfsPath: string }> {
  const tempId = `temp-${Date.now()}-${Math.random().toString(36).substring(2, 9)}`
  const tempPath = `content/temp/${tempId}/data`

  const { dir, fileName } = await navigateToDirectory(tempPath)
  const fileHandle = await dir.getFileHandle(fileName, { create: true })
  const syncHandle = await fileHandle.createSyncAccessHandle()

  const stream = file.stream()
  const reader = stream.getReader()
  const chunks: Uint8Array[] = []
  let bytesWritten = 0

  try {
    syncHandle.truncate(0)

    while (true) {
      const { done, value } = await reader.read()
      if (done) break

      syncHandle.write(value, { at: bytesWritten })
      bytesWritten += value.byteLength

      chunks.push(value)

      onProgress?.({
        bytesWritten,
        percent: (bytesWritten / file.size) * 100,
      })
    }

    syncHandle.flush()
  } finally {
    syncHandle.close()
  }

  const totalLength = chunks.reduce((sum, chunk) => sum + chunk.byteLength, 0)
  const combined = new Uint8Array(totalLength)
  let offset = 0
  for (const chunk of chunks) {
    combined.set(chunk, offset)
    offset += chunk.byteLength
  }

  const hashBuffer = await crypto.subtle.digest('SHA-256', combined)
  const hash = bufferToHex(hashBuffer)

  const finalPath = getContentPath(hash)

  const { dir: finalDir, fileName: finalFileName } = await navigateToDirectory(finalPath)
  const finalFileHandle = await finalDir.getFileHandle(finalFileName, {
    create: true,
  })
  const finalSyncHandle = await finalFileHandle.createSyncAccessHandle()

  try {
    finalSyncHandle.truncate(0)
    finalSyncHandle.write(combined, { at: 0 })
    finalSyncHandle.flush()
  } finally {
    finalSyncHandle.close()
  }

  try {
    const { dir: tempDir, fileName: tempFileName } = await navigateToDirectory(tempPath)
    await tempDir.removeEntry(tempFileName)
  } catch {
    // Ignore cleanup errors
  }

  return { hash, bytesWritten, opfsPath: finalPath }
}

async function saveUploadStreaming(
  file: File,
  targetPath: string,
  onProgress?: (progress: { bytesWritten: number; percent: number }) => void,
): Promise<{ bytesWritten: number; opfsPath: string }> {
  const { dir, fileName } = await navigateToDirectory(targetPath)
  const fileHandle = await dir.getFileHandle(fileName, { create: true })
  const syncHandle = await fileHandle.createSyncAccessHandle()

  const stream = file.stream()
  const reader = stream.getReader()
  let bytesWritten = 0

  try {
    syncHandle.truncate(0)

    while (true) {
      const { done, value } = await reader.read()
      if (done) break

      syncHandle.write(value, { at: bytesWritten })
      bytesWritten += value.byteLength

      onProgress?.({
        bytesWritten,
        percent: (bytesWritten / file.size) * 100,
      })
    }

    syncHandle.flush()
  } finally {
    syncHandle.close()
  }

  return { bytesWritten, opfsPath: targetPath }
}

self.onmessage = async (event: MessageEvent<OPFSWorkerMessage>) => {
  const { type, payload } = event.data
  const port = event.ports[0]

  if (!port) {
    logger.error('No message port provided')
    return
  }

  let response: OPFSWorkerResponse

  try {
    switch (type) {
      case 'save':
        if (!payload.path || !payload.data) {
          throw new Error('Missing path or data for save operation')
        }
        await saveFile(payload.path, payload.data)
        response = { success: true }
        break

      case 'get': {
        if (!payload.path) {
          throw new Error('Missing path for get operation')
        }
        const data = await getFile(payload.path)
        response = { success: true, data }
        break
      }

      case 'delete':
        if (!payload.path) {
          throw new Error('Missing path for delete operation')
        }
        await deleteFile(payload.path)
        response = { success: true }
        break

      case 'list': {
        if (!payload.directory) {
          throw new Error('Missing directory for list operation')
        }
        const files = await listFiles(payload.directory)
        response = { success: true, data: files }
        break
      }

      case 'processUpload': {
        if (!payload.file) {
          throw new Error('Missing file for processUpload operation')
        }
        const uploadResult = await processUploadStreaming(payload.file, (progress) => {
          port.postMessage({ type: 'progress', ...progress } as UploadProgress)
        })
        response = {
          success: true,
          hash: uploadResult.hash,
          bytesWritten: uploadResult.bytesWritten,
          opfsPath: uploadResult.opfsPath,
        }
        break
      }

      case 'saveUpload': {
        if (!payload.file || !payload.targetPath) {
          throw new Error('Missing file or targetPath for saveUpload operation')
        }
        const saveResult = await saveUploadStreaming(
          payload.file,
          payload.targetPath,
          (progress) => {
            port.postMessage({ type: 'progress', ...progress } as UploadProgress)
          },
        )
        response = {
          success: true,
          bytesWritten: saveResult.bytesWritten,
          opfsPath: saveResult.opfsPath,
        }
        break
      }

      default:
        throw new Error(`Unknown action: ${type}`)
    }
  } catch (error) {
    response = {
      success: false,
      error: error instanceof Error ? error.message : String(error),
    }
  }

  port.postMessage(response)
}

export {}
