import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const {
  mockWorkspaceRoot,
  mockFilmstripClearMedia,
  mockWaveformClearMedia,
  mockGifClearMedia,
  mockReverseConformClearMedia,
  mockGetAllMediaDB,
  mockGetMediaDB,
  mockGetProjectsUsingMedia,
  mockRelinkMediaPath,
  mockSideWorkScheduler,
} = vi.hoisted(() => {
  return {
    mockWorkspaceRoot: vi.fn<() => string | null>(() => '/workspace-root'),
    mockFilmstripClearMedia: vi.fn(async () => undefined),
    mockWaveformClearMedia: vi.fn(async () => undefined),
    mockGifClearMedia: vi.fn(async () => undefined),
    mockReverseConformClearMedia: vi.fn(async () => undefined),
    mockGetAllMediaDB: vi.fn(async () => [] as Array<Record<string, unknown>>),
    mockGetMediaDB: vi.fn(async () => null as Record<string, unknown> | null),
    mockGetProjectsUsingMedia: vi.fn(async () => [] as string[]),
    mockRelinkMediaPath: vi.fn(),
    mockSideWorkScheduler: { current: null as unknown },
  }
})

vi.mock('@/_legacy/infrastructure/storage/workspace-fs/root', () => ({
  getWorkspaceRoot: () => mockWorkspaceRoot(),
  requireWorkspaceRoot: () => mockWorkspaceRoot() ?? '/workspace-root',
}))

vi.mock('@/_legacy/side-work', async () => {
  const { SideWorkScheduler } = await import('@/_legacy/side-work/scheduler')
  const scheduler = new SideWorkScheduler({ transcode: 1 })
  mockSideWorkScheduler.current = scheduler
  return {
    getSideWork: () => scheduler,
  }
})

vi.mock('@/features/timeline/services/filmstrip-cache', () => ({
  filmstripCache: {
    clearMedia: mockFilmstripClearMedia,
    setMediaPathResolver: vi.fn(),
    prewarmPriorityWindow: vi.fn(),
  },
}))

vi.mock('@/features/timeline/services/waveform-cache', () => ({
  waveformCache: {
    clearMedia: mockWaveformClearMedia,
    setMediaPathResolver: vi.fn(),
  },
}))

vi.mock('@/features/timeline/services/gif-frame-cache', () => ({
  gifFrameCache: {
    clearMedia: mockGifClearMedia,
  },
}))

vi.mock('@/features/timeline/services/reverse-conform-service', () => ({
  reverseConformService: {
    clearMedia: mockReverseConformClearMedia,
  },
}))

vi.mock('@/_legacy/infrastructure/browser/blob-url-manager', () => ({
  blobUrlManager: {
    invalidate: vi.fn(),
  },
}))

vi.mock('../stores/media-library-service-access', () => ({
  loadMediaLibraryService: async () => ({
    mediaLibraryService: {
      relinkMediaPath: mockRelinkMediaPath,
      getMediaForProject: async () => [],
      prefetchThumbnails: async () => undefined,
      mirrorOpfsMediaToWorkspace: async () => undefined,
    },
  }),
}))

vi.mock('@/_legacy/infrastructure/storage', async () => {
  const actual = await vi.importActual<Record<string, unknown>>('@/_legacy/infrastructure/storage')
  return {
    ...actual,
    getAllMedia: mockGetAllMediaDB,
    getMedia: mockGetMediaDB,
    getProjectsUsingMedia: mockGetProjectsUsingMedia,
    deleteMedia: vi.fn(async () => undefined),
    removeMediaFromProject: vi.fn(async () => undefined),
    deleteThumbnailsByMediaId: vi.fn(async () => undefined),
    deleteTranscript: vi.fn(async () => undefined),
    deleteCaptions: vi.fn(async () => undefined),
    deleteScenes: vi.fn(async () => undefined),
    getTranscriptMediaIds: vi.fn(async () => new Set<string>()),
  }
})

import { proxyService } from './proxy-service'
import { mediaProcessorService } from './media-processor-service'
import { mediaLibraryService } from './media-library-service'
import { useMediaLibraryStore } from '../stores/media-library-store'
import { getSharedProxyKey } from '../utils/proxy-key'
import { usePlaybackStore } from '@/shared/state/playback'

describe('ProxyService, MediaProcessorService & Relinking/Deletion', () => {
  const originalWindow = (globalThis as { window?: unknown }).window
  const originalFetch = globalThis.fetch

  beforeEach(() => {
    proxyService.dispose()
    useMediaLibraryStore.setState({
      currentProjectId: 'proj-1',
      mediaItems: [],
      mediaById: {},
      proxyStatus: new Map(),
      proxyProgress: new Map(),
    })
    usePlaybackStore.setState({ useProxy: true })
    vi.clearAllMocks()
  })

  afterEach(() => {
    proxyService.dispose()
    ;(globalThis as { window?: unknown }).window = originalWindow
    globalThis.fetch = originalFetch
    vi.restoreAllMocks()
  })

  it('cancels active proxy jobs on project switch and ignores stale completions', async () => {
    let resolveProxy!: (val: {
      path: string
      width: number
      height: number
      frames: number
      bytes: number
      codec: string
    }) => void
    const generateProxy = vi.fn(
      () =>
        new Promise<{
          path: string
          width: number
          height: number
          frames: number
          bytes: number
          codec: string
        }>((resolve) => {
          resolveProxy = resolve
        }),
    )
    const cancelProxy = vi.fn(async () => undefined)
    ;(globalThis as { window?: unknown }).window = {
      editorHost: {
        media: { generateProxy, cancelProxy, hasProxy: vi.fn(async () => null) },
        files: { mediaUrl: vi.fn(async (p: string) => `droneclean://${p}`) },
      },
    }

    useMediaLibraryStore.setState({
      currentProjectId: 'proj-1',
      mediaItems: [
        {
          id: 'm1',
          storageType: 'path',
          filePath: '/clips/a.mp4',
          fileName: 'a.mp4',
          fileSize: 100,
          mimeType: 'video/mp4',
          duration: 5,
          width: 1920,
          height: 1080,
          fps: 30,
          codec: 'h264',
          bitrate: 1000,
          tags: [],
          createdAt: 1,
          updatedAt: 1,
        },
      ],
    })

    proxyService.generateProxy('m1', new Blob(), 1920, 1080, 'old-key-1')
    await Promise.resolve()
    await Promise.resolve()
    expect(generateProxy).toHaveBeenCalledTimes(1)
    expect(useMediaLibraryStore.getState().proxyStatus.get('m1')).toBe('generating')

    // Switch project before old job finishes.
    useMediaLibraryStore.getState().setCurrentProject('proj-2')
    expect(cancelProxy).toHaveBeenCalledWith('old-key-1')
    expect(useMediaLibraryStore.getState().proxyStatus.size).toBe(0)

    // Old job resolves late — must NOT pollute new project's proxyStatus.
    resolveProxy({
      path: '/proxies/old-key-1.mp4',
      width: 1280,
      height: 720,
      frames: 150,
      bytes: 5000,
      codec: 'h264',
    })
    await Promise.resolve()
    await Promise.resolve()

    expect(useMediaLibraryStore.getState().proxyStatus.size).toBe(0)
    expect(proxyService.hasProxy('m1', 'old-key-1')).toBe(false)
  })

  it('clears proxyStatus and syncs setPreviewProxies BEFORE deleting the proxy file', async () => {
    const events: string[] = []
    const setPreviewProxies = vi.fn(async (proxies: Record<string, string>) => {
      events.push(`setPreviewProxies:${JSON.stringify(proxies)}`)
    })
    const deleteProxyIpc = vi.fn(async (key: string) => {
      expect(useMediaLibraryStore.getState().proxyStatus.has('m1')).toBe(false)
      events.push(`deleteProxy:${key}`)
    })
    const cancelProxy = vi.fn(async () => undefined)
    ;(globalThis as { window?: unknown }).window = {
      editorHost: {
        media: {
          generateProxy: vi.fn(async () => ({
            path: '/proxies/pk1.mp4',
            width: 1280,
            height: 720,
            frames: 30,
            bytes: 1000,
            codec: 'h264',
          })),
          cancelProxy,
          setPreviewProxies,
          deleteProxy: deleteProxyIpc,
        },
        files: { mediaUrl: vi.fn(async () => 'droneclean://pk1') },
      },
    }

    useMediaLibraryStore.setState({
      mediaItems: [
        {
          id: 'm1',
          storageType: 'workspace',
          fileName: 'ws-clip.mp4',
          fileSize: 100,
          mimeType: 'video/mp4',
          duration: 5,
          width: 1920,
          height: 1080,
          fps: 30,
          codec: 'h264',
          bitrate: 1000,
          tags: [],
          createdAt: 1,
          updatedAt: 1,
        },
      ],
    })

    // Also verifies storageType: 'workspace' disk path resolution.
    proxyService.generateProxy('m1', new Blob(), 1920, 1080, 'pk1')
    await vi.waitFor(() => {
      expect(useMediaLibraryStore.getState().proxyStatus.get('m1')).toBe('ready')
    })
    expect(proxyService.getNativeProxyPath('m1', 'pk1')).toBe('/proxies/pk1.mp4')

    await proxyService.deleteProxy('m1', 'pk1')

    expect(events).toEqual(['setPreviewProxies:{}', 'deleteProxy:pk1'])
    expect(useMediaLibraryStore.getState().proxyStatus.has('m1')).toBe(false)
  })

  it('bounds concurrency via transcode lane and runs user priority ahead of queued background jobs', async () => {
    const order: string[] = []
    const resolvers = new Map<string, () => void>()
    const generateProxy = vi.fn((key: string) => {
      order.push(key)
      return new Promise<{
        path: string
        width: number
        height: number
        frames: number
        bytes: number
        codec: string
      }>((resolve) => {
        resolvers.set(key, () =>
          resolve({
            path: `/proxies/${key}.mp4`,
            width: 1280,
            height: 720,
            frames: 10,
            bytes: 100,
            codec: 'h264',
          }),
        )
      })
    })
    ;(globalThis as { window?: unknown }).window = {
      editorHost: {
        media: { generateProxy, cancelProxy: vi.fn(async () => undefined) },
        files: { mediaUrl: vi.fn(async (p: string) => `droneclean://${p}`) },
      },
    }

    useMediaLibraryStore.setState({
      mediaItems: [
        { id: 'm1', storageType: 'path', filePath: '/1.mp4', fileName: '1.mp4', fileSize: 1, mimeType: 'video/mp4', duration: 1, width: 100, height: 100, fps: 30, codec: 'h264', bitrate: 1, tags: [], createdAt: 1, updatedAt: 1 },
        { id: 'm2', storageType: 'path', filePath: '/2.mp4', fileName: '2.mp4', fileSize: 2, mimeType: 'video/mp4', duration: 1, width: 100, height: 100, fps: 30, codec: 'h264', bitrate: 1, tags: [], createdAt: 1, updatedAt: 1 },
        { id: 'm3', storageType: 'path', filePath: '/3.mp4', fileName: '3.mp4', fileSize: 3, mimeType: 'video/mp4', duration: 1, width: 100, height: 100, fps: 30, codec: 'h264', bitrate: 1, tags: [], createdAt: 1, updatedAt: 1 },
        { id: 'm4', storageType: 'path', filePath: '/4.mp4', fileName: '4.mp4', fileSize: 4, mimeType: 'video/mp4', duration: 1, width: 100, height: 100, fps: 30, codec: 'h264', bitrate: 1, tags: [], createdAt: 1, updatedAt: 1 },
      ],
    })

    proxyService.generateProxy('m1', new Blob(), 100, 100, 'k1', { priority: 'background' })
    proxyService.generateProxy('m2', new Blob(), 100, 100, 'k2', { priority: 'background' })
    proxyService.generateProxy('m3', new Blob(), 100, 100, 'k3', { priority: 'background' })
    proxyService.generateProxy('m4', new Blob(), 100, 100, 'k4', { priority: 'user' })

    await Promise.resolve()
    // Concurrency = 1 per tier: background k2 & k3 wait behind k1 while user k4 runs immediately.
    expect(order).toEqual(['k1', 'k4'])

    resolvers.get('k1')!()
    resolvers.get('k4')!()
    await vi.waitFor(() => {
      expect(order).toEqual(['k1', 'k4', 'k2'])
    })

    resolvers.get('k2')!()
    await vi.waitFor(() => {
      expect(order).toEqual(['k1', 'k4', 'k2', 'k3'])
    })
    resolvers.get('k3')!()
  })

  it('passes a mediaId rather than absPath to mediaBridge.extractThumbnail', async () => {
    const extractThumbnail = vi.fn(
      async (_mediaId: string, _absPath: string, _ts: number, _w?: number, _h?: number) =>
        'droneclean://thumb.png',
    )
    const probe = vi.fn(async () => ({
      mediaType: 'video',
      duration: 10,
      width: 1920,
      height: 1080,
      fps: 30,
      minFps: 30,
      maxFps: 30,
      frameRateIsConstant: true,
      keyframeTimestamps: [0],
      gopInterval: 1,
      codec: 'h264',
      bitrate: 1000,
      audioCodec: 'aac',
      audioCodecSupported: true,
      audioSampleRate: 48000,
      audioChannels: 2,
      droneModel: null,
      rotationDegrees: 0,
      isVfr: false,
    }))
    globalThis.fetch = vi.fn(async () => new Response(new Blob([new Uint8Array(8)])))
    ;(globalThis as { window?: unknown }).window = {
      editorHost: {
        media: { probe, extractThumbnail },
        files: { getPathForFile: () => '/Users/test/very/long/source.mp4' },
      },
    }

    await mediaProcessorService.processMedia(
      new File([new Uint8Array(4)], 'source.mp4', { type: 'video/mp4' }),
      'video/mp4',
      { mediaId: 'media-123' },
    )

    expect(extractThumbnail).toHaveBeenCalledTimes(1)
    expect(extractThumbnail.mock.calls[0]?.[0]).toBe('media-123')
    expect(extractThumbnail.mock.calls[0]?.[1]).toBe('/Users/test/very/long/source.mp4')
  })

  it('updates proxyKey and clears filmstrip/waveform/gif caches on applySuccessfulRelink', async () => {
    ;(globalThis as { window?: unknown }).window = {
      editorHost: {
        media: { hasProxy: vi.fn(async () => null), cancelProxy: vi.fn(async () => undefined) },
        files: { mediaUrl: vi.fn(async () => null) },
      },
    }
    const updated = {
      id: 'm-relink',
      storageType: 'path' as const,
      filePath: '/new/location/video.mp4',
      fileName: 'video.mp4',
      fileSize: 9999,
      mimeType: 'video/mp4',
      duration: 12,
      width: 1920,
      height: 1080,
      fps: 30,
      codec: 'h264',
      bitrate: 5000,
      contentHash: 'newhash999',
      tags: [],
      createdAt: 1,
      updatedAt: 2,
    }
    mockRelinkMediaPath.mockResolvedValueOnce(updated)

    const ok = await useMediaLibraryStore.getState().relinkMediaPath('m-relink', {
      path: updated.filePath,
      name: updated.fileName,
      size: updated.fileSize,
      mtimeMs: 2,
    })

    expect(ok).toBe(true)
    expect(proxyService.getProxyKey('m-relink')).toBe(getSharedProxyKey(updated))
    await vi.waitFor(() => {
      expect(mockFilmstripClearMedia).toHaveBeenCalledWith('m-relink')
      expect(mockWaveformClearMedia).toHaveBeenCalledWith('m-relink')
      expect(mockGifClearMedia).toHaveBeenCalledWith('m-relink')
      expect(mockReverseConformClearMedia).toHaveBeenCalledWith('m-relink')
    })
  })

  it('preserves shared proxy aliases when deleting media with another alias in DB', async () => {
    const deleteProxyIpc = vi.fn(async () => undefined)
    ;(globalThis as { window?: unknown }).window = {
      editorHost: {
        media: { deleteProxy: deleteProxyIpc, cancelProxy: vi.fn(async () => undefined) },
      },
    }

    const mediaA = {
      id: 'm-a',
      storageType: 'path',
      filePath: '/shared/clip.mp4',
      fileName: 'clip.mp4',
      fileSize: 500,
      mimeType: 'video/mp4',
      contentHash: 'shared-hash',
      duration: 5,
      width: 1920,
      height: 1080,
      fps: 30,
      codec: 'h264',
      bitrate: 1000,
      tags: [],
      createdAt: 1,
      updatedAt: 1,
    }
    const mediaB = { ...mediaA, id: 'm-b' }
    mockGetMediaDB.mockResolvedValueOnce(mediaA)
    mockGetProjectsUsingMedia.mockResolvedValueOnce([])
    mockGetAllMediaDB.mockResolvedValueOnce([mediaA, mediaB])

    await mediaLibraryService.deleteMedia('m-a')

    expect(deleteProxyIpc).not.toHaveBeenCalled()
  })
})
