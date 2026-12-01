/**
 * Proxy Video Service (M8b)
 *
 * Delegates hardware 720p H.264 proxy generation and local disk cache lifecycle to
 * the native Rust engine (`window.editorHost.media`), replacing legacy WebCodecs/OPFS workers.
 * Export and `project.media` always continue to reference the original source files.
 */

import { createLogger } from '@/shared/logging/logger'
import { getSideWork } from '@/_legacy/side-work'
import { getWorkspaceRoot } from '@/_legacy/infrastructure/storage/workspace-fs/root'
import { mediaSourceByFileName } from '@/_legacy/infrastructure/storage/workspace-fs/paths'
import { usePlaybackStore } from '@/shared/state/playback'

const logger = createLogger('ProxyService')

type ProxyStatusListener = (
  mediaId: string,
  status: 'generating' | 'ready' | 'error' | 'idle',
  progress?: number,
) => void

interface ProxyPrewarmMedia {
  mimeType: string
  duration: number
  fileName?: string
  storageType?: string
  filePath?: string
  storagePath?: string
  opfsPath?: string
}

type ProxyMediaResolver = (mediaId: string) => ProxyPrewarmMedia | undefined
type ProxyFilmstripPrewarm = (
  mediaId: string,
  proxyFile: Blob,
  duration: number,
  window: { startTime: number; endTime: number },
) => void

type ProxySourceLoader = () => Promise<Blob | null>
interface ProxyOpfsSource {
  kind: 'opfs'
  path: string
  mimeType?: string
}
type ProxySourceInput = Blob | ProxySourceLoader | ProxyOpfsSource
type ProxyJobPriority = 'user' | 'background'

interface ProxyGenerationOptions {
  priority?: ProxyJobPriority
  onSettled?: (status: 'ready' | 'error') => void
}

function isUsableDiskPath(candidate: string | null | undefined): candidate is string {
  if (!candidate) return false
  if (candidate.startsWith('opfs:') || candidate.startsWith('blob:') || candidate.startsWith('http')) {
    return false
  }
  return candidate.includes('/') || candidate.includes('\\')
}

class ProxyService {
  private nativeProxyPathByKey = new Map<string, string>()
  private proxyStreamUrlByKey = new Map<string, string>()
  private proxyKeyByMediaId = new Map<string, string>()
  private mediaIdsByProxyKey = new Map<string, Set<string>>()
  private progressByProxyKey = new Map<string, number>()
  private generatingProxyKeys = new Set<string>()
  private activeTranscodingKeys = new Set<string>()
  private abortControllersByProxyKey = new Map<string, AbortController>()
  private generation = 0
  private statusListener: ProxyStatusListener | null = null
  private settleCallbacksByMediaId = new Map<string, Set<(status: 'ready' | 'error') => void>>()
  private mediaResolver: ProxyMediaResolver | null = null

  onStatusChange(listener: ProxyStatusListener): void {
    this.statusListener = listener
  }

  setMediaResolver(resolver: ProxyMediaResolver): void {
    this.mediaResolver = resolver
  }

  setFilmstripPrewarm(_prewarm: ProxyFilmstripPrewarm): void {
    // M8b: native Rust proxy pipeline no longer runs JS filmstrip prewarm here.
  }

  setProxyKey(mediaId: string, proxyKey: string): void {
    const previousKey = this.proxyKeyByMediaId.get(mediaId)
    if (previousKey && previousKey !== proxyKey) {
      this.mediaIdsByProxyKey.get(previousKey)?.delete(mediaId)
    }
    this.proxyKeyByMediaId.set(mediaId, proxyKey)
    let ids = this.mediaIdsByProxyKey.get(proxyKey)
    if (!ids) {
      ids = new Set()
      this.mediaIdsByProxyKey.set(proxyKey, ids)
    }
    ids.add(mediaId)
  }

  getProxyKey(mediaId: string): string | undefined {
    return this.proxyKeyByMediaId.get(mediaId)
  }

  clearProxyKey(mediaId: string): void {
    const proxyKey = this.proxyKeyByMediaId.get(mediaId)
    if (!proxyKey) return
    this.proxyKeyByMediaId.delete(mediaId)
    const ids = this.mediaIdsByProxyKey.get(proxyKey)
    ids?.delete(mediaId)
    if (ids && ids.size === 0) this.mediaIdsByProxyKey.delete(proxyKey)
  }

  private resolveProxyKey(mediaId: string, proxyKey?: string): string {
    return proxyKey ?? this.proxyKeyByMediaId.get(mediaId) ?? mediaId
  }

  private resolveDiskSourcePath(mediaId: string, source: ProxySourceInput): string | null {
    const media = this.mediaResolver?.(mediaId)
    if (isUsableDiskPath(media?.filePath)) return media.filePath
    if (isUsableDiskPath(media?.storagePath)) return media.storagePath
    if (media?.storageType === 'workspace' && media.fileName) {
      const workspaceRoot = getWorkspaceRoot()
      if (isUsableDiskPath(workspaceRoot)) {
        const cleanRoot = workspaceRoot.replace(/[/\\]+$/, '')
        return `${cleanRoot}/${mediaSourceByFileName(mediaId, media.fileName).join('/')}`
      }
    }
    if (
      typeof source === 'object' &&
      source !== null &&
      'kind' in source &&
      source.kind === 'opfs' &&
      isUsableDiskPath(source.path)
    ) {
      return source.path
    }
    if (source instanceof File && typeof window !== 'undefined') {
      const path = window.editorHost?.files?.getPathForFile(source)
      if (isUsableDiskPath(path)) return path
    }
    return null
  }

  private emitStatusForProxyKey(
    proxyKey: string,
    status: 'generating' | 'ready' | 'error' | 'idle',
    progress?: number,
  ): void {
    const ids = this.mediaIdsByProxyKey.get(proxyKey)
    const targets = ids && ids.size > 0 ? Array.from(ids) : [proxyKey]
    for (const id of targets) {
      this.statusListener?.(id, status, progress)
      if (status === 'ready' || status === 'error') {
        const cbs = this.settleCallbacksByMediaId.get(id)
        if (cbs) {
          this.settleCallbacksByMediaId.delete(id)
          for (const cb of cbs) cb(status)
        }
      }
    }
  }

  canGenerateProxy(mimeType: string): boolean {
    return mimeType.startsWith('video/')
  }

  generateProxy(
    mediaId: string,
    source: ProxySourceInput,
    _sourceWidth: number,
    _sourceHeight: number,
    proxyKey?: string,
    options?: ProxyGenerationOptions,
  ): void {
    if (options?.onSettled) {
      const callbacks = this.settleCallbacksByMediaId.get(mediaId) ?? new Set()
      callbacks.add(options.onSettled)
      this.settleCallbacksByMediaId.set(mediaId, callbacks)
    }
    this.setProxyKey(mediaId, proxyKey ?? mediaId)
    const resolvedProxyKey = this.resolveProxyKey(mediaId, proxyKey)

    if (this.nativeProxyPathByKey.has(resolvedProxyKey)) {
      this.emitStatusForProxyKey(resolvedProxyKey, 'ready')
      return
    }
    if (this.generatingProxyKeys.has(resolvedProxyKey)) {
      if (options?.priority === 'user' && !this.activeTranscodingKeys.has(resolvedProxyKey)) {
        // Promote a queued background job to interactive user priority.
        const existingController = this.abortControllersByProxyKey.get(resolvedProxyKey)
        this.abortControllersByProxyKey.delete(resolvedProxyKey)
        this.generatingProxyKeys.delete(resolvedProxyKey)
        existingController?.abort()
      } else {
        this.emitStatusForProxyKey(
          resolvedProxyKey,
          'generating',
          this.progressByProxyKey.get(resolvedProxyKey) ?? 0,
        )
        return
      }
    }

    const mediaBridge = typeof window !== 'undefined' ? window.editorHost?.media : undefined
    const filesBridge = typeof window !== 'undefined' ? window.editorHost?.files : undefined
    const diskSourcePath = this.resolveDiskSourcePath(mediaId, source)
    if (!mediaBridge || !diskSourcePath) {
      logger.error(`Cannot generate proxy for ${mediaId}: native disk path or bridge missing`)
      this.emitStatusForProxyKey(resolvedProxyKey, 'error')
      return
    }

    const generationAtStart = this.generation
    const controller = new AbortController()
    this.abortControllersByProxyKey.set(resolvedProxyKey, controller)
    this.generatingProxyKeys.add(resolvedProxyKey)
    this.progressByProxyKey.set(resolvedProxyKey, 0)
    this.emitStatusForProxyKey(resolvedProxyKey, 'generating', 0)

    const sideWorkPriority = options?.priority === 'user' ? 'interactive' : 'background'
    void getSideWork()
      .run(
        {
          lane: 'transcode',
          priority: sideWorkPriority,
          signal: controller.signal,
          label: `proxy:${resolvedProxyKey}`,
        },
        async ({ signal }) => {
          if (
            signal.aborted ||
            generationAtStart !== this.generation ||
            !this.generatingProxyKeys.has(resolvedProxyKey)
          ) {
            throw new DOMException('Aborted', 'AbortError')
          }
          this.activeTranscodingKeys.add(resolvedProxyKey)
          try {
            return await mediaBridge.generateProxy(resolvedProxyKey, diskSourcePath, (progress) => {
              if (
                generationAtStart !== this.generation ||
                signal.aborted ||
                !this.generatingProxyKeys.has(resolvedProxyKey)
              ) {
                return
              }
              const pct = Math.max(0, Math.min(100, Math.round(progress * 100)))
              this.progressByProxyKey.set(resolvedProxyKey, pct)
              this.emitStatusForProxyKey(resolvedProxyKey, 'generating', pct)
            })
          } finally {
            this.activeTranscodingKeys.delete(resolvedProxyKey)
          }
        },
      )
      .then(async (result) => {
        if (this.abortControllersByProxyKey.get(resolvedProxyKey) === controller) {
          this.abortControllersByProxyKey.delete(resolvedProxyKey)
        }
        if (
          generationAtStart !== this.generation ||
          controller.signal.aborted ||
          !this.generatingProxyKeys.has(resolvedProxyKey)
        ) {
          return
        }
        this.generatingProxyKeys.delete(resolvedProxyKey)
        this.progressByProxyKey.delete(resolvedProxyKey)
        this.nativeProxyPathByKey.set(resolvedProxyKey, result.path)
        if (filesBridge) {
          const url = await filesBridge.mediaUrl(result.path).catch(() => null)
          if (generationAtStart !== this.generation) return
          if (url) this.proxyStreamUrlByKey.set(resolvedProxyKey, url)
        }
        this.emitStatusForProxyKey(resolvedProxyKey, 'ready', 100)
      })
      .catch((error: unknown) => {
        if (this.abortControllersByProxyKey.get(resolvedProxyKey) === controller) {
          this.abortControllersByProxyKey.delete(resolvedProxyKey)
        }
        if (
          generationAtStart !== this.generation ||
          controller.signal.aborted ||
          !this.generatingProxyKeys.has(resolvedProxyKey)
        ) {
          return
        }
        this.generatingProxyKeys.delete(resolvedProxyKey)
        this.progressByProxyKey.delete(resolvedProxyKey)
        logger.error(`Native proxy generation failed for ${resolvedProxyKey}:`, error)
        this.emitStatusForProxyKey(resolvedProxyKey, 'error')
      })
  }

  cancelProxy(mediaId: string, proxyKey?: string): void {
    const resolvedProxyKey = this.resolveProxyKey(mediaId, proxyKey)
    const controller = this.abortControllersByProxyKey.get(resolvedProxyKey)
    const wasGenerating = this.generatingProxyKeys.has(resolvedProxyKey)
    this.generatingProxyKeys.delete(resolvedProxyKey)
    this.activeTranscodingKeys.delete(resolvedProxyKey)
    this.progressByProxyKey.delete(resolvedProxyKey)
    this.abortControllersByProxyKey.delete(resolvedProxyKey)
    this.settleCallbacksByMediaId.delete(mediaId)
    const mappedIds = this.mediaIdsByProxyKey.get(resolvedProxyKey)
    if (mappedIds) {
      for (const id of mappedIds) {
        this.settleCallbacksByMediaId.delete(id)
      }
    }
    controller?.abort()
    if (!wasGenerating && !controller) return
    this.emitStatusForProxyKey(resolvedProxyKey, 'idle')
    const mediaBridge = typeof window !== 'undefined' ? window.editorHost?.media : undefined
    void mediaBridge?.cancelProxy(resolvedProxyKey)
  }

  cancelBackgroundProxy(mediaId: string, proxyKey?: string): void {
    this.cancelProxy(mediaId, proxyKey)
  }

  getNativeProxyPath(mediaId: string, proxyKey?: string): string | null {
    const resolvedProxyKey = this.resolveProxyKey(mediaId, proxyKey)
    return this.nativeProxyPathByKey.get(resolvedProxyKey) ?? null
  }

  getProxyBlobUrl(mediaId: string, proxyKey?: string): string | null {
    const resolvedProxyKey = this.resolveProxyKey(mediaId, proxyKey)
    return this.proxyStreamUrlByKey.get(resolvedProxyKey) ?? null
  }

  getMediaIdByProxyUrl(url: string): string | null {
    for (const [proxyKey, streamUrl] of this.proxyStreamUrlByKey) {
      if (streamUrl !== url) continue
      return this.mediaIdsByProxyKey.get(proxyKey)?.values().next().value ?? null
    }
    return null
  }

  hasProxy(mediaId: string, proxyKey?: string): boolean {
    const resolvedProxyKey = this.resolveProxyKey(mediaId, proxyKey)
    return this.nativeProxyPathByKey.has(resolvedProxyKey)
  }

  async deleteProxy(mediaId: string, proxyKey?: string): Promise<void> {
    const resolvedProxyKey = this.resolveProxyKey(mediaId, proxyKey)
    this.cancelProxy(mediaId, resolvedProxyKey)
    this.nativeProxyPathByKey.delete(resolvedProxyKey)
    this.proxyStreamUrlByKey.delete(resolvedProxyKey)
    // Clear store proxyStatus & sync preview proxies BEFORE deleting the file on disk
    // so the native engine releases any open file handles (prevents Windows EBUSY).
    this.emitStatusForProxyKey(resolvedProxyKey, 'idle')
    const mediaBridge = typeof window !== 'undefined' ? window.editorHost?.media : undefined
    if (mediaBridge?.setPreviewProxies) {
      const remainingProxies: Record<string, string> = {}
      if (usePlaybackStore.getState().useProxy) {
        for (const [id, key] of this.proxyKeyByMediaId) {
          const proxyPath = this.nativeProxyPathByKey.get(key)
          if (proxyPath) {
            remainingProxies[id] = proxyPath
          }
        }
      }
      await mediaBridge.setPreviewProxies(remainingProxies).catch(() => undefined)
    }
    await mediaBridge?.deleteProxy(resolvedProxyKey)
  }

  async loadExistingProxies(mediaIds: string[]): Promise<string[]> {
    const mediaBridge = typeof window !== 'undefined' ? window.editorHost?.media : undefined
    const filesBridge = typeof window !== 'undefined' ? window.editorHost?.files : undefined
    if (!mediaBridge) return []
    const generationAtStart = this.generation
    const ready: string[] = []
    for (const mediaId of mediaIds) {
      if (generationAtStart !== this.generation) return ready
      const key = this.resolveProxyKey(mediaId)
      const proxyPath = await mediaBridge.hasProxy(key).catch(() => null)
      if (generationAtStart !== this.generation) return ready
      if (proxyPath) {
        this.nativeProxyPathByKey.set(key, proxyPath)
        if (filesBridge) {
          const url = await filesBridge.mediaUrl(proxyPath).catch(() => null)
          if (generationAtStart !== this.generation) return ready
          if (url) this.proxyStreamUrlByKey.set(key, url)
        }
        this.emitStatusForProxyKey(key, 'ready', 100)
        ready.push(mediaId)
      }
    }
    return ready
  }

  async refreshAllBlobUrls(): Promise<number> {
    const filesBridge = typeof window !== 'undefined' ? window.editorHost?.files : undefined
    if (!filesBridge) return 0
    const generationAtStart = this.generation
    let count = 0
    for (const [key, proxyPath] of this.nativeProxyPathByKey) {
      if (generationAtStart !== this.generation) return count
      const url = await filesBridge.mediaUrl(proxyPath).catch(() => null)
      if (generationAtStart !== this.generation) return count
      if (url) {
        this.proxyStreamUrlByKey.set(key, url)
        count += 1
      }
    }
    return count
  }

  dispose(): void {
    this.generation += 1
    const mediaBridge = typeof window !== 'undefined' ? window.editorHost?.media : undefined
    const keysToCancel = new Set<string>([
      ...this.generatingProxyKeys,
      ...this.abortControllersByProxyKey.keys(),
    ])
    for (const controller of this.abortControllersByProxyKey.values()) {
      controller.abort()
    }
    for (const key of keysToCancel) {
      void mediaBridge?.cancelProxy(key)
    }
    this.nativeProxyPathByKey.clear()
    this.proxyStreamUrlByKey.clear()
    this.proxyKeyByMediaId.clear()
    this.mediaIdsByProxyKey.clear()
    this.progressByProxyKey.clear()
    this.generatingProxyKeys.clear()
    this.activeTranscodingKeys.clear()
    this.abortControllersByProxyKey.clear()
    this.settleCallbacksByMediaId.clear()
  }
}

export const proxyService = new ProxyService()
