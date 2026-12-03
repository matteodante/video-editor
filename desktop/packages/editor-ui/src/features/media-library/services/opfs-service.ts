import type { OPFSWorkerMessage, OPFSWorkerResponse, UploadProgress } from '../workers/opfs-worker'
import { getOpfsFileBlob } from '@/_legacy/infrastructure/browser/opfs-file-access'
import { createManagedWorker } from '@/shared/utils/managed-worker'
import { formatBytes } from '@/shared/utils/format-utils'

class OPFSService {
  private readonly workerManager = createManagedWorker({
    createWorker: () =>
      new Worker(new URL('../workers/opfs-worker.ts', import.meta.url), { type: 'module' }),
  })

  private pendingReads = new Map<string, Promise<ArrayBuffer>>()

  private getWorker(): Worker {
    return this.workerManager.getWorker()
  }

  private async sendMessage<T = unknown>(message: OPFSWorkerMessage): Promise<T> {
    return new Promise((resolve, reject) => {
      const channel = new MessageChannel()

      channel.port1.onmessage = (event: MessageEvent<OPFSWorkerResponse>) => {
        if (event.data.success) {
          resolve(event.data.data as T)
        } else {
          reject(new Error(event.data.error || 'OPFS operation failed'))
        }
      }

      this.getWorker().postMessage(message, [channel.port2])
    })
  }

  async saveFile(path: string, data: ArrayBuffer): Promise<void> {
    await this.sendMessage({
      type: 'save',
      payload: { path, data },
    })
  }

  async getFile(path: string): Promise<ArrayBuffer> {
    const pending = this.pendingReads.get(path)
    if (pending) {
      return pending
    }

    const readPromise = this.sendMessage<ArrayBuffer>({
      type: 'get',
      payload: { path },
    }).finally(() => {
      this.pendingReads.delete(path)
    })

    this.pendingReads.set(path, readPromise)

    return readPromise
  }

  async getFileBlob(path: string): Promise<Blob> {
    return getOpfsFileBlob(path, {
      invalidPath: 'Invalid path',
      missingFileName: 'Invalid path: missing filename',
    })
  }

  async deleteFile(path: string): Promise<void> {
    await this.sendMessage({
      type: 'delete',
      payload: { path },
    })
  }

  async listFiles(directory: string): Promise<string[]> {
    const files = await this.sendMessage<string[]>({
      type: 'list',
      payload: { directory },
    })

    return files
  }

  async processUpload(
    file: File,
    onProgress?: (progress: { bytesWritten: number; percent: number }) => void,
  ): Promise<{ hash: string; bytesWritten: number; opfsPath: string }> {
    return new Promise((resolve, reject) => {
      const channel = new MessageChannel()

      channel.port1.onmessage = (event: MessageEvent<OPFSWorkerResponse | UploadProgress>) => {
        if ('type' in event.data && event.data.type === 'progress') {
          const progress = event.data as UploadProgress
          onProgress?.({
            bytesWritten: progress.bytesWritten,
            percent: progress.percent,
          })
          return
        }

        const response = event.data as OPFSWorkerResponse
        if (response.success) {
          if (!response.opfsPath) {
            reject(new Error('Upload processing failed: missing OPFS path'))
            return
          }
          resolve({
            hash: response.hash!,
            bytesWritten: response.bytesWritten!,
            opfsPath: response.opfsPath,
          })
        } else {
          reject(new Error(response.error || 'Upload processing failed'))
        }
      }

      this.getWorker().postMessage(
        {
          type: 'processUpload',
          payload: { file, fileSize: file.size },
        } as OPFSWorkerMessage,
        [channel.port2],
      )
    })
  }

  async saveUpload(
    file: File,
    targetPath: string,
    onProgress?: (progress: { bytesWritten: number; percent: number }) => void,
  ): Promise<{ bytesWritten: number; opfsPath: string }> {
    return new Promise((resolve, reject) => {
      const channel = new MessageChannel()

      channel.port1.onmessage = (event: MessageEvent<OPFSWorkerResponse | UploadProgress>) => {
        if ('type' in event.data && event.data.type === 'progress') {
          const progress = event.data as UploadProgress
          onProgress?.({
            bytesWritten: progress.bytesWritten,
            percent: progress.percent,
          })
          return
        }

        const response = event.data as OPFSWorkerResponse
        if (response.success) {
          if (!response.opfsPath) {
            reject(new Error('Save upload failed: missing OPFS path'))
            return
          }
          resolve({
            bytesWritten: response.bytesWritten!,
            opfsPath: response.opfsPath,
          })
        } else {
          reject(new Error(response.error || 'Save upload failed'))
        }
      }

      this.getWorker().postMessage(
        {
          type: 'saveUpload',
          payload: { file, targetPath },
        } as OPFSWorkerMessage,
        [channel.port2],
      )
    })
  }

  async getStorageEstimate(): Promise<{ usage: number; quota: number }> {
    if (!navigator.storage || !navigator.storage.estimate) {
      return { usage: 0, quota: 0 }
    }

    const estimate = await navigator.storage.estimate()
    return {
      usage: estimate.usage || 0,
      quota: estimate.quota || 0,
    }
  }

  async checkQuota(requiredBytes: number): Promise<{
    canUpload: boolean
    availableBytes: number
    usagePercent: number
    message?: string
  }> {
    const { usage, quota } = await this.getStorageEstimate()
    const availableBytes = quota - usage
    const usagePercent = quota > 0 ? (usage / quota) * 100 : 0

    const requiredWithBuffer = requiredBytes * 1.1

    if (requiredWithBuffer > availableBytes) {
      return {
        canUpload: false,
        availableBytes,
        usagePercent,
        message: `Insufficient storage. Need ${formatBytes(requiredBytes)}, only ${formatBytes(availableBytes)} available.`,
      }
    }

    if (usagePercent > 80 || (usage + requiredBytes) / quota > 0.8) {
      return {
        canUpload: true,
        availableBytes,
        usagePercent,
        message: `Warning: Storage is ${usagePercent.toFixed(1)}% full.`,
      }
    }

    return {
      canUpload: true,
      availableBytes,
      usagePercent,
    }
  }

  async requestPersistentStorage(): Promise<boolean> {
    if (!navigator.storage?.persist) {
      return false
    }
    return navigator.storage.persist()
  }

  terminate(): void {
    this.workerManager.terminate()
  }
}

export const opfsService = new OPFSService()
