import { create, type StoreApi, type UseBoundStore } from 'zustand'
import { devtools } from 'zustand/middleware'
import type {
  MediaLibraryState,
  MediaLibraryActions,
  MediaLibraryNotification,
  BrokenMediaInfo,
  UnsupportedCodecFile,
} from '../types'
import type { MediaMetadata } from '@/types/storage'
import { loadMediaLibraryService } from './media-library-service-access'
import { getMediaType } from '../utils/validation'
import { createLogger, createOperationId } from '@/shared/logging/logger'
import { proxyService } from '../services/proxy-service'
import { frameInterpolationService } from '../services/frame-interpolation-service'
import { upscaleService } from '../services/upscale-service'
import { getSharedProxyKey } from '../utils/proxy-key'
import { createImportActions } from './media-import-actions'
import { createDeleteActions } from './media-delete-actions'
import { createRelinkingActions } from './media-relinking-actions'
import { useMediaPreparationStore } from './media-preparation-store'
import {
  getTranscriptMediaIds,
  hasMediaSource,
  validateMediaHandle,
} from '@/infrastructure/storage'
import { getWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import { mediaSourceByFileName } from '@/infrastructure/storage/workspace-fs/paths'
import { scanWorkspaceMediaHealth } from '../utils/workspace-health'
import { mergeTranscriptionProgress } from '@/shared/utils/transcription-progress'

const logger = createLogger('MediaLibraryStore')

let notificationTimeoutId: ReturnType<typeof setTimeout> | null = null

function sameStringList(a: readonly string[], b: readonly string[]): boolean {
  if (a === b) return true
  if (a.length !== b.length) return false
  for (let i = 0; i < a.length; i += 1) {
    if (a[i] !== b[i]) return false
  }
  return true
}

function buildMediaById(mediaItems: MediaMetadata[]): Record<string, MediaMetadata> {
  const mediaById: Record<string, MediaMetadata> = {}
  for (const item of mediaItems) {
    mediaById[item.id] = item
  }
  return mediaById
}

function buildTranscriptStatusMap(
  mediaItems: MediaMetadata[],
  transcriptIds?: Set<string>,
): Map<string, 'idle' | 'ready'> {
  const nextTranscriptStatus = new Map<string, 'idle' | 'ready'>()
  for (const item of mediaItems) {
    nextTranscriptStatus.set(item.id, transcriptIds?.has(item.id) ? 'ready' : 'idle')
  }
  return nextTranscriptStatus
}

async function loadTranscriptStatusMap(
  mediaItems: MediaMetadata[],
): Promise<Map<string, 'idle' | 'ready'>> {
  try {
    const transcriptIds = await getTranscriptMediaIds(mediaItems.map((item) => item.id))
    return buildTranscriptStatusMap(mediaItems, transcriptIds)
  } catch (error) {
    logger.warn('[MediaLibraryStore] Failed to load transcript availability:', error)
    return buildTranscriptStatusMap(mediaItems)
  }
}

function getProxyCapableVideoItems(mediaItems: MediaMetadata[]): MediaMetadata[] {
  return mediaItems.filter((item) => proxyService.canGenerateProxy(item.mimeType))
}

async function initializeProxyState(mediaItems: MediaMetadata[]): Promise<void> {
  const videoItems = getProxyCapableVideoItems(mediaItems)

  if (videoItems.length === 0) {
    return
  }

  for (const item of videoItems) {
    proxyService.setProxyKey(item.id, getSharedProxyKey(item))
  }

  await proxyService.loadExistingProxies(videoItems.map((item) => item.id))
}

type MediaLibraryStoreApi = UseBoundStore<StoreApi<MediaLibraryState & MediaLibraryActions>>

declare global {
  var __FREECUT_MEDIA_LIBRARY_STORE__: MediaLibraryStoreApi | undefined
}

const hotStore = import.meta.env.DEV ? globalThis.__FREECUT_MEDIA_LIBRARY_STORE__ : undefined

const newStore: MediaLibraryStoreApi =
  hotStore ??
  create<MediaLibraryState & MediaLibraryActions>()(
    devtools(
      (set, get) => ({
        currentProjectId: null,
        mediaItems: [],
        mediaById: {},
        isLoading: false,
        importingIds: [],
        error: null,
        errorLink: null,
        notification: null,
        selectedMediaIds: [],
        selectedCompositionIds: [],
        searchQuery: '',
        filterByType: null,
        sortBy: 'date',
        viewMode: 'grid',
        mediaItemSize: 1,

        brokenMediaIds: [],
        brokenMediaInfo: new Map<string, BrokenMediaInfo>(),
        dismissedMissingMediaIds: [],
        showMissingMediaDialog: false,
        isScanningMediaHealth: false,

        orphanedClips: [],
        showOrphanedClipsDialog: false,

        unsupportedCodecFiles: [],
        showUnsupportedCodecDialog: false,
        unsupportedCodecResolver: null,

        proxyStatus: new Map(),
        proxyProgress: new Map(),

        interpolationStatus: new Map(),
        interpolationProgress: new Map(),
        interpolationStage: new Map(),
        interpolationEtaSeconds: new Map(),

        upscaleStatus: new Map(),
        upscaleProgress: new Map(),
        upscaleStage: new Map(),
        upscaleEtaSeconds: new Map(),

        transcriptStatus: new Map(),
        transcriptProgress: new Map(),

        taggingMediaIds: new Set(),
        analysisProgress: null,

        setCurrentProject: (projectId: string | null) => {
          const previousProjectId = get().currentProjectId
          if (previousProjectId !== projectId) {
            frameInterpolationService.cancelAll()
            upscaleService.cancelAll()
            proxyService.dispose()
          } else {
            const previousMediaIds = get().mediaItems.map((item) => item.id)
            for (const mediaId of previousMediaIds) {
              proxyService.clearProxyKey(mediaId)
            }
          }

          set({
            currentProjectId: projectId,
            mediaItems: [],
            mediaById: {},
            selectedMediaIds: [],
            selectedCompositionIds: [],
            isLoading: !!projectId,
            proxyStatus: new Map(),
            proxyProgress: new Map(),
            interpolationStatus: new Map(),
            interpolationProgress: new Map(),
            interpolationStage: new Map(),
            interpolationEtaSeconds: new Map(),
            upscaleStatus: new Map(),
            upscaleProgress: new Map(),
            upscaleStage: new Map(),
            upscaleEtaSeconds: new Map(),
            transcriptStatus: new Map(),
            transcriptProgress: new Map(),
            taggingMediaIds: new Set(),
            analysisProgress: null,
            dismissedMissingMediaIds: [],
            isScanningMediaHealth: false,
          })
          useMediaPreparationStore.getState().clearAll()
        },

        loadMediaItems: async () => {
          const { currentProjectId } = get()

          if (!currentProjectId) {
            set({ isLoading: false })
            return
          }

          set({ isLoading: true, error: null })

          const opId = createOperationId()
          const event = logger.startEvent('loadMediaItems', opId)
          event.set('projectId', currentProjectId)

          try {
            const { mediaLibraryService } = await loadMediaLibraryService()
            const mediaItems = await mediaLibraryService.getMediaForProject(currentProjectId)
            if (get().currentProjectId !== currentProjectId) {
              return
            }

            set({
              mediaItems,
              mediaById: buildMediaById(mediaItems),
              isLoading: false,
            })

            event.set('mediaCount', mediaItems.length)

            void mediaLibraryService
              .prefetchThumbnails(mediaItems.map((m) => ({ id: m.id, thumbnailId: m.thumbnailId })))
              .catch((error) =>
                logger.warn('[MediaLibraryStore] Thumbnail prefetch failed:', error),
              )

            void get().scanMediaHealth()

            void mediaLibraryService
              .mirrorOpfsMediaToWorkspace(mediaItems)
              .catch((error) =>
                logger.warn('[MediaLibraryStore] OPFS→workspace mirror sweep failed:', error),
              )

            const transcriptStatus = await loadTranscriptStatusMap(mediaItems)
            if (get().currentProjectId !== currentProjectId) {
              return
            }
            set({
              transcriptStatus,
              transcriptProgress: new Map(),
            })

            event.set(
              'transcriptsReady',
              [...transcriptStatus.values()].filter((s) => s === 'ready').length,
            )

            try {
              if (get().currentProjectId !== currentProjectId) {
                return
              }
              await initializeProxyState(mediaItems)
            } catch (error) {
              logger.warn('[MediaLibraryStore] Proxy initialization failed:', error)
            }

            event.success({ mediaCount: mediaItems.length })
          } catch (error) {
            event.failure(error instanceof Error ? error : new Error(String(error)))
            const errorMessage = error instanceof Error ? error.message : 'Failed to load media'
            set({ error: errorMessage, isLoading: false })
            throw error
          }
        },

        ...createImportActions(set, get),
        ...createDeleteActions(set, get),
        ...createRelinkingActions(set, get),

        scanMediaHealth: async () => {
          const { currentProjectId, mediaItems } = get()
          if (!currentProjectId || mediaItems.length === 0) {
            set({ isScanningMediaHealth: false })
            return
          }

          set({ isScanningMediaHealth: true })
          try {
            const summary = await scanWorkspaceMediaHealth(
              mediaItems,
              validateMediaHandle,
              hasMediaSource,
            )
            if (get().currentProjectId !== currentProjectId) {
              return
            }

            for (const mediaId of summary.healthyIds) {
              get().markMediaHealthy(mediaId)
            }
            for (const brokenInfo of summary.broken) {
              get().markMediaBroken(brokenInfo.mediaId, brokenInfo)
            }
          } catch (error) {
            logger.warn('[MediaLibraryStore] Workspace health scan failed:', error)
          } finally {
            if (get().currentProjectId === currentProjectId) {
              set({ isScanningMediaHealth: false })
            }
          }
        },

        prependMediaItem: (media) => {
          set((state) => ({ mediaItems: [media, ...state.mediaItems] }))
        },

        setSelection: ({ mediaIds, compositionIds }) => {
          const state = get()
          const mediaUnchanged = sameStringList(state.selectedMediaIds, mediaIds)
          const compUnchanged = sameStringList(state.selectedCompositionIds, compositionIds)
          if (mediaUnchanged && compUnchanged) return
          set({
            selectedMediaIds: mediaUnchanged ? state.selectedMediaIds : mediaIds,
            selectedCompositionIds: compUnchanged ? state.selectedCompositionIds : compositionIds,
          })
        },

        selectMedia: (ids) => {
          const state = get()
          if (sameStringList(state.selectedMediaIds, ids)) return
          set({ selectedMediaIds: ids })
        },

        selectCompositions: (ids) => {
          const state = get()
          if (sameStringList(state.selectedCompositionIds, ids)) return
          set({ selectedCompositionIds: ids })
        },

        toggleMediaSelection: (id) =>
          set((state) => ({
            selectedMediaIds: state.selectedMediaIds.includes(id)
              ? state.selectedMediaIds.filter((selectedId) => selectedId !== id)
              : [...state.selectedMediaIds, id],
          })),

        toggleCompositionSelection: (id) =>
          set((state) => ({
            selectedCompositionIds: state.selectedCompositionIds.includes(id)
              ? state.selectedCompositionIds.filter((selectedId) => selectedId !== id)
              : [...state.selectedCompositionIds, id],
          })),

        clearSelection: () => {
          const state = get()
          if (state.selectedMediaIds.length === 0 && state.selectedCompositionIds.length === 0)
            return
          set({ selectedMediaIds: [], selectedCompositionIds: [] })
        },

        setSearchQuery: (query) => set({ searchQuery: query }),
        setFilterByType: (type) => set({ filterByType: type }),
        setSortBy: (sortBy) => set({ sortBy }),
        setViewMode: (viewMode) => set({ viewMode }),
        setMediaItemSize: (size) => set({ mediaItemSize: Math.max(1, Math.min(5, size)) }),

        clearError: () => set({ error: null, errorLink: null }),

        showNotification: (notification: MediaLibraryNotification) => {
          set({ notification })
          if (notificationTimeoutId !== null) {
            clearTimeout(notificationTimeoutId)
          }
          notificationTimeoutId = setTimeout(() => {
            notificationTimeoutId = null
            set((state) => (state.notification === notification ? { notification: null } : state))
          }, 4000)
        },

        clearNotification: () => {
          if (notificationTimeoutId !== null) {
            clearTimeout(notificationTimeoutId)
            notificationTimeoutId = null
          }
          set({ notification: null })
        },

        confirmUnsupportedCodecs: (files: UnsupportedCodecFile[]) => {
          return new Promise<boolean>((resolve) => {
            set({
              unsupportedCodecFiles: files,
              showUnsupportedCodecDialog: true,
              unsupportedCodecResolver: resolve,
            })
          })
        },

        resolveUnsupportedCodecDialog: (confirmed: boolean) => {
          const { unsupportedCodecResolver } = get()
          if (unsupportedCodecResolver) {
            unsupportedCodecResolver(confirmed)
          }
          set({
            unsupportedCodecFiles: [],
            showUnsupportedCodecDialog: false,
            unsupportedCodecResolver: null,
          })
        },

        setProxyStatus: (mediaId: string, status: 'generating' | 'ready' | 'error') => {
          set((state) => {
            if (state.proxyStatus.get(mediaId) === status) {
              return state
            }
            const newStatus = new Map(state.proxyStatus)
            newStatus.set(mediaId, status)
            return { proxyStatus: newStatus }
          })
        },

        clearProxyStatus: (mediaId: string) => {
          set((state) => {
            const newStatus = new Map(state.proxyStatus)
            newStatus.delete(mediaId)
            const newProgress = new Map(state.proxyProgress)
            newProgress.delete(mediaId)
            return { proxyStatus: newStatus, proxyProgress: newProgress }
          })
        },

        setProxyProgress: (mediaId: string, progress: number) => {
          set((state) => {
            const newProgress = new Map(state.proxyProgress)
            newProgress.set(mediaId, progress)
            return { proxyProgress: newProgress }
          })
        },

        setInterpolationStatus: (mediaId: string, status: 'generating' | 'ready' | 'error') => {
          set((state) => {
            const interpolationStatus = new Map(state.interpolationStatus)
            interpolationStatus.set(mediaId, status)
            return { interpolationStatus }
          })
        },

        clearInterpolationStatus: (mediaId: string) => {
          set((state) => {
            const interpolationStatus = new Map(state.interpolationStatus)
            interpolationStatus.delete(mediaId)
            const interpolationProgress = new Map(state.interpolationProgress)
            interpolationProgress.delete(mediaId)
            const interpolationStage = new Map(state.interpolationStage)
            interpolationStage.delete(mediaId)
            const interpolationEtaSeconds = new Map(state.interpolationEtaSeconds)
            interpolationEtaSeconds.delete(mediaId)
            return {
              interpolationStatus,
              interpolationProgress,
              interpolationStage,
              interpolationEtaSeconds,
            }
          })
        },

        setInterpolationProgress: (mediaId: string, progress: number, stage, etaSeconds) => {
          set((state) => {
            const interpolationProgress = new Map(state.interpolationProgress)
            interpolationProgress.set(mediaId, progress)
            const interpolationStage = new Map(state.interpolationStage)
            interpolationStage.set(mediaId, stage)

            const interpolationEtaSeconds = new Map(state.interpolationEtaSeconds)
            if (typeof etaSeconds === 'number') {
              interpolationEtaSeconds.set(mediaId, etaSeconds)
            }
            return { interpolationProgress, interpolationStage, interpolationEtaSeconds }
          })
        },

        setUpscaleStatus: (mediaId: string, status: 'generating' | 'ready' | 'error') => {
          set((state) => {
            const upscaleStatus = new Map(state.upscaleStatus)
            upscaleStatus.set(mediaId, status)
            return { upscaleStatus }
          })
        },

        clearUpscaleStatus: (mediaId: string) => {
          set((state) => {
            const upscaleStatus = new Map(state.upscaleStatus)
            upscaleStatus.delete(mediaId)
            const upscaleProgress = new Map(state.upscaleProgress)
            upscaleProgress.delete(mediaId)
            const upscaleStage = new Map(state.upscaleStage)
            upscaleStage.delete(mediaId)
            const upscaleEtaSeconds = new Map(state.upscaleEtaSeconds)
            upscaleEtaSeconds.delete(mediaId)
            return { upscaleStatus, upscaleProgress, upscaleStage, upscaleEtaSeconds }
          })
        },

        setUpscaleProgress: (mediaId: string, progress: number, stage, etaSeconds) => {
          set((state) => {
            const upscaleProgress = new Map(state.upscaleProgress)
            upscaleProgress.set(mediaId, progress)
            const upscaleStage = new Map(state.upscaleStage)
            upscaleStage.set(mediaId, stage)

            const upscaleEtaSeconds = new Map(state.upscaleEtaSeconds)
            if (typeof etaSeconds === 'number') {
              upscaleEtaSeconds.set(mediaId, etaSeconds)
            }
            return { upscaleProgress, upscaleStage, upscaleEtaSeconds }
          })
        },

        setTranscriptStatus: (mediaId, status) => {
          set((state) => {
            const transcriptStatus = new Map(state.transcriptStatus)
            transcriptStatus.set(mediaId, status)
            return { transcriptStatus }
          })
        },

        setTranscriptProgress: (mediaId, progress) => {
          set((state) => {
            const transcriptProgress = new Map(state.transcriptProgress)
            transcriptProgress.set(
              mediaId,
              mergeTranscriptionProgress(transcriptProgress.get(mediaId), progress),
            )
            return { transcriptProgress }
          })
        },

        clearTranscriptProgress: (mediaId) => {
          set((state) => {
            const transcriptProgress = new Map(state.transcriptProgress)
            transcriptProgress.delete(mediaId)
            return { transcriptProgress }
          })
        },

        setTaggingMedia: (mediaId, active) => {
          set((state) => {
            const taggingMediaIds = new Set(state.taggingMediaIds)
            if (active) {
              taggingMediaIds.add(mediaId)
            } else {
              taggingMediaIds.delete(mediaId)
            }
            return { taggingMediaIds }
          })
        },

        updateMediaCaptions: (mediaId, captions) => {
          set((state) => {
            const mediaItems = state.mediaItems.map((item) =>
              item.id === mediaId ? { ...item, aiCaptions: captions, updatedAt: Date.now() } : item,
            )
            return { mediaItems }
          })
        },

        beginAnalysisRun: (count) => {
          if (count <= 0) return
          set((state) => {
            const current = state.analysisProgress
            if (!current) {
              return { analysisProgress: { total: count, completed: 0, cancelRequested: false } }
            }
            return {
              analysisProgress: {
                total: current.total + count,
                completed: current.completed,
                cancelRequested: current.cancelRequested,
              },
            }
          })
        },

        incrementAnalysisCompleted: (n = 1) => {
          set((state) => {
            if (!state.analysisProgress) return state
            return {
              analysisProgress: {
                ...state.analysisProgress,
                completed: Math.min(
                  state.analysisProgress.total,
                  state.analysisProgress.completed + n,
                ),
              },
            }
          })
        },

        requestAnalysisCancel: () => {
          set((state) => {
            if (!state.analysisProgress) return state
            return {
              analysisProgress: { ...state.analysisProgress, cancelRequested: true },
            }
          })
        },

        endAnalysisRun: () => {
          set({ analysisProgress: null })
        },
      }),
      {
        name: 'MediaLibraryStore',
        enabled: import.meta.env.DEV,
      },
    ),
  )

if (import.meta.env.DEV) {
  globalThis.__FREECUT_MEDIA_LIBRARY_STORE__ = newStore
}

export const useMediaLibraryStore = newStore

if (!hotStore) {
  let prevMediaItemsRef = useMediaLibraryStore.getState().mediaItems
  useMediaLibraryStore.subscribe((state) => {
    if (state.mediaItems === prevMediaItemsRef) {
      return
    }
    prevMediaItemsRef = state.mediaItems
    useMediaLibraryStore.setState({ mediaById: buildMediaById(state.mediaItems) })
  })

  proxyService.onStatusChange((mediaId, status, progress) => {
    const store = useMediaLibraryStore.getState()
    if (status === 'idle') {
      store.clearProxyStatus(mediaId)
      return
    }
    store.setProxyStatus(mediaId, status)
    if (progress !== undefined) {
      store.setProxyProgress(mediaId, progress)
    }
  })

  frameInterpolationService.onStatusChange((mediaId, status, progress, stage, etaSeconds) => {
    const store = useMediaLibraryStore.getState()
    if (status === 'idle' || status === 'ready') {
      store.clearInterpolationStatus(mediaId)
      return
    }
    store.setInterpolationStatus(mediaId, status)
    if (progress !== undefined && stage) {
      store.setInterpolationProgress(mediaId, progress, stage, etaSeconds)
    }
  })

  frameInterpolationService.onMediaCreated((media, projectId) => {
    const store = useMediaLibraryStore.getState()
    if (store.currentProjectId === projectId) store.prependMediaItem(media)
  })

  upscaleService.onStatusChange((mediaId, status, progress, stage, etaSeconds) => {
    const store = useMediaLibraryStore.getState()
    if (status === 'idle' || status === 'ready') {
      store.clearUpscaleStatus(mediaId)
      return
    }
    store.setUpscaleStatus(mediaId, status)
    if (progress !== undefined && stage) {
      store.setUpscaleProgress(mediaId, progress, stage, etaSeconds)
    }
  })

  upscaleService.onMediaCreated((media, projectId) => {
    const store = useMediaLibraryStore.getState()
    if (store.currentProjectId === projectId) store.prependMediaItem(media)
  })

  const resolveMediaDiskPath = (id: string): string | undefined => {
    const m = useMediaLibraryStore.getState().mediaById[id]
    if (!m) return undefined
    if (m.filePath) return m.filePath
    if (m.storageType === 'workspace' && m.fileName) {
      const root = getWorkspaceRoot()
      if (root) {
        const cleanRoot = root.replace(/[/\\]+$/, '')
        return `${cleanRoot}/${mediaSourceByFileName(id, m.fileName).join('/')}`
      }
    }
    return undefined
  }

  proxyService.setMediaResolver((mediaId) => useMediaLibraryStore.getState().mediaById[mediaId])
  proxyService.setFilmstripPrewarm(async (mediaId, proxyFile, duration, window) => {
    const { importFilmstripCache } = await import('../deps/timeline-services')
    const { filmstripCache } = await importFilmstripCache()
    filmstripCache.setMediaPathResolver(resolveMediaDiskPath)
    await filmstripCache.prewarmPriorityWindow(mediaId, proxyFile, duration, window)
  })
  void import('../deps/timeline-services')
    .then(async ({ importFilmstripCache, importWaveformCache }) => {
      const [{ filmstripCache }, { waveformCache }] = await Promise.all([
        importFilmstripCache(),
        importWaveformCache(),
      ])
      filmstripCache.setMediaPathResolver(resolveMediaDiskPath)
      waveformCache.setMediaPathResolver(resolveMediaDiskPath)
    })
    .catch((error) => {
      logger.warn('[MediaLibraryStore] Failed to wire filmstrip/waveform media path resolvers:', error)
    })
}

export const useFilteredMediaItems = () => {
  const mediaItems = useMediaLibraryStore((s) => s.mediaItems)
  const searchQuery = useMediaLibraryStore((s) => s.searchQuery)
  const filterByType = useMediaLibraryStore((s) => s.filterByType)
  const sortBy = useMediaLibraryStore((s) => s.sortBy)

  let filtered = mediaItems
  if (searchQuery) {
    const query = searchQuery.toLowerCase()
    filtered = filtered.filter(
      (item) =>
        item.fileName.toLowerCase().includes(query) ||
        item.aiCaptions?.some((c) => c.text.toLowerCase().includes(query)),
    )
  }

  if (filterByType) {
    filtered = filtered.filter((item) => getMediaType(item.mimeType) === filterByType)
  }

  const sorted = [...filtered].sort((a, b) => {
    switch (sortBy) {
      case 'name':
        return a.fileName.localeCompare(b.fileName)
      case 'date':
        return b.createdAt - a.createdAt
      case 'size':
        return b.fileSize - a.fileSize
      default:
        return 0
    }
  })

  return sorted
}
