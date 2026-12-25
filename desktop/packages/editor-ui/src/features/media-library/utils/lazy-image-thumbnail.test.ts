import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { MediaMetadata } from '@/types/storage'

const saveThumbnailMock = vi.fn(async (..._args: unknown[]) => undefined)
const updateMediaMock = vi.fn(async (..._args: unknown[]) => undefined)
const extractNativeMock = vi.fn<(...args: unknown[]) => Promise<Blob | null>>()
const getThumbnailBlobUrlMock = vi.fn(async () => 'blob:lazy-thumb-1')
const clearThumbnailCacheMock = vi.fn()

vi.mock('@/infrastructure/storage', () => ({
  saveThumbnail: (...args: unknown[]) => saveThumbnailMock(...args),
  updateMedia: (...args: unknown[]) => updateMediaMock(...args),
}))

vi.mock('../services/media-processor-service', () => ({
  extractNativeImageThumbnailBlob: (...args: unknown[]) => extractNativeMock(...args),
}))

vi.mock('../services/media-library-service-loader', () => ({
  importMediaLibraryService: async () => ({
    mediaLibraryService: {
      getMediaFile: vi.fn(async () => null),
      clearThumbnailCache: clearThumbnailCacheMock,
      getThumbnailBlobUrl: getThumbnailBlobUrlMock,
    },
  }),
}))

import { useMediaLibraryStore } from '../stores/media-library-store'
import {
  ensureLazyImageThumbnail,
  resetLazyImageThumbnailState,
} from './lazy-image-thumbnail'

const IMAGE_MEDIA: MediaMetadata = {
  id: 'img-agent-1',
  storageType: 'path',
  filePath: '/tmp/overlay.png',
  fileName: 'overlay.png',
  fileSize: 1024,
  mimeType: 'image/png',
  duration: 0,
  width: 640,
  height: 360,
  fps: 0,
  codec: 'png',
  bitrate: 0,
  tags: [],
  createdAt: 1,
  updatedAt: 1,
}

describe('lazy image thumbnail generation (#2)', () => {
  beforeEach(() => {
    resetLazyImageThumbnailState()
    saveThumbnailMock.mockClear()
    updateMediaMock.mockClear()
    extractNativeMock.mockReset()
    getThumbnailBlobUrlMock.mockClear()
    clearThumbnailCacheMock.mockClear()
    useMediaLibraryStore.setState({
      mediaItems: [IMAGE_MEDIA],
      mediaById: { [IMAGE_MEDIA.id]: IMAGE_MEDIA },
    })
  })

  it('extracts, persists, and caches a thumbnail for an agent-added image missing one', async () => {
    extractNativeMock.mockResolvedValue(new Blob(['png'], { type: 'image/png' }))
    const url = await ensureLazyImageThumbnail(IMAGE_MEDIA)
    expect(url).toBe('blob:lazy-thumb-1')
    expect(saveThumbnailMock).toHaveBeenCalledTimes(1)
    expect(updateMediaMock).toHaveBeenCalledWith(
      IMAGE_MEDIA.id,
      expect.objectContaining({ thumbnailId: expect.any(String) }),
    )
    expect(useMediaLibraryStore.getState().mediaById[IMAGE_MEDIA.id]?.thumbnailId).toBeTruthy()
  })

  it('deduplicates concurrent calls and does not retry repeatedly on failure', async () => {
    extractNativeMock.mockResolvedValue(null)
    const [a, b] = await Promise.all([
      ensureLazyImageThumbnail(IMAGE_MEDIA),
      ensureLazyImageThumbnail(IMAGE_MEDIA),
    ])
    expect(a).toBeNull()
    expect(b).toBeNull()
    expect(extractNativeMock).toHaveBeenCalledTimes(1)

    const c = await ensureLazyImageThumbnail(IMAGE_MEDIA)
    expect(c).toBeNull()
    expect(extractNativeMock).toHaveBeenCalledTimes(1)
  })
})
