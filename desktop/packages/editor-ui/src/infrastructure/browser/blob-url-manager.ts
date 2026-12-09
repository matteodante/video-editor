import { useSyncExternalStore } from 'react'
import { createLogger } from '@/shared/logging/logger'
import {
  registerObjectUrl,
  unregisterObjectUrl,
  type ObjectUrlSourceMetadata,
} from './object-url-registry'

const logger = createLogger('BlobUrlManager')

interface BlobUrlEntry {
  url: string
  refCount: number
  blob?: Blob
  metadata?: ObjectUrlSourceMetadata
  external?: boolean
}

class BlobUrlManager {
  private entries = new Map<string, BlobUrlEntry>()
  private mediaIdByUrl = new Map<string, string>()
  private version = 0
  private listeners = new Set<() => void>()
  private revokeListeners = new Set<(url: string) => void>()

  private notify(): void {
    this.version++
    for (const listener of this.listeners) {
      listener()
    }
  }

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  onRevoke = (listener: (url: string) => void): (() => void) => {
    this.revokeListeners.add(listener)
    return () => this.revokeListeners.delete(listener)
  }

  getSnapshot = (): number => this.version

  acquire(mediaId: string, blob: Blob, metadata?: ObjectUrlSourceMetadata): string {
    const existing = this.entries.get(mediaId)
    if (existing) {
      existing.refCount++
      if (metadata && existing.blob) {
        existing.metadata = metadata
        registerObjectUrl(existing.url, existing.blob, metadata)
      }
      return existing.url
    }

    const url = URL.createObjectURL(blob)
    registerObjectUrl(url, blob, metadata)
    this.entries.set(mediaId, { url, refCount: 1, blob, metadata })
    this.mediaIdByUrl.set(url, mediaId)
    this.notify()
    return url
  }

  registerUrl(mediaId: string, url: string): string {
    const existing = this.entries.get(mediaId)
    if (existing) {
      existing.refCount++
      return existing.url
    }
    this.entries.set(mediaId, { url, refCount: 1, external: true })
    this.mediaIdByUrl.set(url, mediaId)
    this.notify()
    return url
  }

  get(mediaId: string): string | null {
    return this.entries.get(mediaId)?.url ?? null
  }

  has(mediaId: string): boolean {
    return this.entries.has(mediaId)
  }

  getMediaIdByUrl(url: string): string | null {
    return this.mediaIdByUrl.get(url) ?? null
  }

  invalidate(mediaId: string): void {
    const entry = this.entries.get(mediaId)
    if (!entry) return
    this.revokeEntry(entry)
    this.entries.delete(mediaId)
    this.mediaIdByUrl.delete(entry.url)
    this.notify()
  }

  private revokeEntry(entry: BlobUrlEntry): void {
    if (entry.external) return
    unregisterObjectUrl(entry.url)
    URL.revokeObjectURL(entry.url)
    for (const listener of this.revokeListeners) {
      listener(entry.url)
    }
  }

  release(mediaId: string): void {
    const entry = this.entries.get(mediaId)
    if (!entry) return

    entry.refCount--
    if (entry.refCount <= 0) {
      this.revokeEntry(entry)
      this.entries.delete(mediaId)
      this.mediaIdByUrl.delete(entry.url)
      this.notify()
      logger.debug(`Revoked blob URL for media ${mediaId}`)
    }
  }

  invalidateAll(): void {
    for (const entry of this.entries.values()) {
      this.revokeEntry(entry)
    }
    this.entries.clear()
    this.mediaIdByUrl.clear()
    this.notify()
  }

  releaseAll(): void {
    for (const [mediaId, entry] of this.entries) {
      this.revokeEntry(entry)
      logger.debug(`Revoked blob URL for media ${mediaId}`)
    }
    this.entries.clear()
    this.mediaIdByUrl.clear()
    this.notify()
  }

  get size(): number {
    return this.entries.size
  }
}

export const blobUrlManager = new BlobUrlManager()

export function useBlobUrlVersion(): number {
  return useSyncExternalStore(blobUrlManager.subscribe, blobUrlManager.getSnapshot)
}
