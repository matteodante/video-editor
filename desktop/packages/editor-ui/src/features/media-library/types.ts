import type { MediaAttribution, MediaMetadata } from '@/types/storage'
import type { TranscriptionProgressSnapshot } from '@/shared/utils/transcription-progress'
import type { InterpolationStage } from './frame-interpolation-constants'
import type { UpscaleStage } from './upscale-constants'

export interface MediaLibraryNotification {
  type: 'info' | 'success' | 'warning' | 'error'
  message: string
}

interface MediaLibrarySelection {
  mediaIds: string[]
  compositionIds: string[]
}

export type MediaTranscriptStatus = 'idle' | 'queued' | 'transcribing' | 'ready' | 'error'

type MediaTranscriptProgress = TranscriptionProgressSnapshot

export interface UnsupportedCodecFile {
  fileName: string
  audioCodec: string
  handle?: FileSystemFileHandle
}

type MediaErrorType =
  | 'permission_denied'
  | 'file_missing'
  | 'metadata_deleted'

export interface BrokenMediaInfo {
  mediaId: string
  fileName: string
  errorType: MediaErrorType
}

export interface OrphanedClipInfo {
  itemId: string
  mediaId: string
  itemType: 'video' | 'audio' | 'image'
  fileName: string
  trackId: string
}

export interface MediaLibraryState {
  currentProjectId: string | null
  mediaItems: MediaMetadata[]
  mediaById: Record<string, MediaMetadata>
  isLoading: boolean
  importingIds: string[]
  error: string | null
  errorLink: string | null
  notification: MediaLibraryNotification | null
  selectedMediaIds: string[]
  selectedCompositionIds: string[]
  searchQuery: string
  filterByType: 'video' | 'audio' | 'image' | 'lottie' | 'gltf' | null
  sortBy: 'name' | 'date' | 'size'
  viewMode: 'grid' | 'list'
  mediaItemSize: number

  brokenMediaIds: string[]
  brokenMediaInfo: Map<string, BrokenMediaInfo>
  dismissedMissingMediaIds: string[]
  showMissingMediaDialog: boolean
  isScanningMediaHealth: boolean

  orphanedClips: OrphanedClipInfo[]
  showOrphanedClipsDialog: boolean

  unsupportedCodecFiles: UnsupportedCodecFile[]
  showUnsupportedCodecDialog: boolean
  unsupportedCodecResolver: ((confirmed: boolean) => void) | null

  proxyStatus: Map<string, 'generating' | 'ready' | 'error'>
  proxyProgress: Map<string, number>

  interpolationStatus: Map<string, 'generating' | 'ready' | 'error'>
  interpolationProgress: Map<string, number>
  interpolationStage: Map<string, InterpolationStage>
  interpolationEtaSeconds: Map<string, number>

  upscaleStatus: Map<string, 'generating' | 'ready' | 'error'>
  upscaleProgress: Map<string, number>
  upscaleStage: Map<string, UpscaleStage>
  upscaleEtaSeconds: Map<string, number>

  transcriptStatus: Map<string, MediaTranscriptStatus>
  transcriptProgress: Map<string, MediaTranscriptProgress>

  taggingMediaIds: Set<string>
  analysisProgress: {
    total: number
    completed: number
    cancelRequested: boolean
  } | null
}

export interface MediaLibraryActions {
  setCurrentProject: (projectId: string | null) => void

  loadMediaItems: () => Promise<void>
  importMedia: (options?: { storageMode?: 'copy' | 'link' }) => Promise<MediaMetadata[]>
  importMediaFromUrl: (url: string) => Promise<MediaMetadata[]>
  importRemoteLottie: (params: {
    url: string
    fileName?: string
    attribution?: MediaAttribution
  }) => Promise<MediaMetadata | null>
  importHandles: (
    handles: FileSystemFileHandle[],
    options?: { storageMode?: 'copy' | 'link'; errors?: string[] },
  ) => Promise<MediaMetadata[]>
  importHandlesForPlacement: (handles: FileSystemFileHandle[], errors?: string[]) => Promise<MediaMetadata[]>
  deleteMedia: (id: string) => Promise<void>
  deleteMediaBatch: (ids: string[]) => Promise<void>
  prependMediaItem: (media: MediaMetadata) => void

  setSelection: (selection: MediaLibrarySelection) => void
  selectMedia: (ids: string[]) => void
  selectCompositions: (ids: string[]) => void
  toggleMediaSelection: (id: string) => void
  toggleCompositionSelection: (id: string) => void
  clearSelection: () => void

  setSearchQuery: (query: string) => void
  setFilterByType: (type: 'video' | 'audio' | 'image' | 'lottie' | 'gltf' | null) => void
  setSortBy: (sortBy: 'name' | 'date' | 'size') => void
  setViewMode: (viewMode: 'grid' | 'list') => void
  setMediaItemSize: (size: number) => void

  clearError: () => void
  showNotification: (notification: MediaLibraryNotification) => void
  clearNotification: () => void

  markMediaBroken: (id: string, info: BrokenMediaInfo) => void
  markMediaHealthy: (id: string) => void
  dismissMissingMediaWarnings: (ids: string[]) => void
  scanMediaHealth: () => Promise<void>
  relinkMedia: (mediaId: string, newHandle: FileSystemFileHandle) => Promise<boolean>
  relinkMediaBatch: (
    relinks: Array<{ mediaId: string; handle: FileSystemFileHandle }>,
  ) => Promise<{ success: string[]; failed: string[] }>
  relinkMediaPath: (
    mediaId: string,
    info: { path: string; name: string; size: number; mtimeMs: number },
  ) => Promise<boolean>
  relinkMediaPathBatch: (
    relinks: Array<{
      mediaId: string
      info: { path: string; name: string; size: number; mtimeMs: number }
    }>,
  ) => Promise<{ success: string[]; failed: string[] }>
  relinkMissingMediaFromFolder: (
    dirPath: string,
    targets?: ReadonlyArray<{ mediaId: string; fileName: string }>,
  ) => Promise<{ matched: number; success: string[]; failed: string[] }>
  openMissingMediaDialog: () => void
  closeMissingMediaDialog: () => void

  setOrphanedClips: (clips: OrphanedClipInfo[]) => void
  clearOrphanedClips: () => void
  openOrphanedClipsDialog: () => void
  closeOrphanedClipsDialog: () => void
  relinkOrphanedClip: (itemId: string, newMediaId: string) => Promise<boolean>
  removeOrphanedClips: (itemIds: string[]) => void

  confirmUnsupportedCodecs: (files: UnsupportedCodecFile[]) => Promise<boolean>
  resolveUnsupportedCodecDialog: (confirmed: boolean) => void

  setProxyStatus: (mediaId: string, status: 'generating' | 'ready' | 'error') => void
  clearProxyStatus: (mediaId: string) => void
  setProxyProgress: (mediaId: string, progress: number) => void

  setInterpolationStatus: (mediaId: string, status: 'generating' | 'ready' | 'error') => void
  clearInterpolationStatus: (mediaId: string) => void
  setInterpolationProgress: (
    mediaId: string,
    progress: number,
    stage: InterpolationStage,
    etaSeconds?: number | null,
  ) => void

  setUpscaleStatus: (mediaId: string, status: 'generating' | 'ready' | 'error') => void
  clearUpscaleStatus: (mediaId: string) => void
  setUpscaleProgress: (
    mediaId: string,
    progress: number,
    stage: UpscaleStage,
    etaSeconds?: number | null,
  ) => void

  setTranscriptStatus: (mediaId: string, status: MediaTranscriptStatus) => void
  setTranscriptProgress: (mediaId: string, progress: MediaTranscriptProgress) => void
  clearTranscriptProgress: (mediaId: string) => void

  setTaggingMedia: (mediaId: string, active: boolean) => void
  updateMediaCaptions: (mediaId: string, captions: NonNullable<MediaMetadata['aiCaptions']>) => void

  beginAnalysisRun: (count: number) => void
  incrementAnalysisCompleted: (n?: number) => void
  requestAnalysisCancel: () => void
  endAnalysisRun: () => void
}
