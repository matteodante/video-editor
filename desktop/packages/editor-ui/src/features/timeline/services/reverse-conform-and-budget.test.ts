import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const { mockOpfsListFiles, mockOpfsDeleteFile, mockRemoveWorkspaceCacheEntry } = vi.hoisted(() => ({
  mockOpfsListFiles: vi.fn(async () => ['v2__full__k1.mp4']),
  mockOpfsDeleteFile: vi.fn(async () => undefined),
  mockRemoveWorkspaceCacheEntry: vi.fn(async () => undefined),
}))

vi.mock('../deps/media-library-service', () => ({
  opfsService: {
    saveFile: vi.fn(async () => undefined),
    getFileBlob: vi.fn(async () => null),
    listFiles: mockOpfsListFiles,
    deleteFile: mockOpfsDeleteFile,
  },
}))

vi.mock('@/_legacy/infrastructure/storage/workspace-fs/cache-mirror', () => ({
  mirrorBlobToWorkspace: vi.fn(async () => undefined),
  readWorkspaceBlob: vi.fn(async () => null),
  removeWorkspaceCacheEntry: mockRemoveWorkspaceCacheEntry,
}))

import { useMediaLibraryStore } from '@/features/media-library/stores/media-library-store'
import { usePlaybackStore } from '@/shared/state/playback'
import { SideWorkScheduler } from '@/_legacy/side-work/scheduler'
import { startActivityHolds } from '@/_legacy/side-work/activity-holds'
import {
  _resetPreviewWorkBudgetForTest,
  isPreviewWorkDeferred,
  subscribePreviewWorkBudget,
} from '../hooks/preview-work-budget'
import {
  getSegmentReverseConformKey,
  reverseConformService,
} from './reverse-conform-service'
import type { VideoItem } from '@/types/timeline'

describe('reverseConformService & scrub holds', () => {
  beforeEach(() => {
    _resetPreviewWorkBudgetForTest()
    usePlaybackStore.getState().setPreviewFrame(null)
    usePlaybackStore.getState().pause()
    reverseConformService.dispose()
  })

  afterEach(() => {
    _resetPreviewWorkBudgetForTest()
    usePlaybackStore.getState().setPreviewFrame(null)
    usePlaybackStore.getState().pause()
    reverseConformService.dispose()
    vi.restoreAllMocks()
  })

  it('includes media fingerprint in getSegmentReverseConformKey so relinking changes the key', () => {
    const baseItem: VideoItem = {
      id: 'item-1',
      type: 'video',
      trackId: 'track-1',
      from: 0,
      durationInFrames: 90,
      label: 'clip.mp4',
      mediaId: 'media-1',
      src: 'blob:old',
      sourceStart: 0,
      sourceEnd: 90,
      sourceDuration: 120,
      sourceFps: 30,
      speed: 1,
      isReversed: true,
    }

    useMediaLibraryStore.setState({
      mediaById: {
        'media-1': {
          id: 'media-1',
          storageType: 'path',
          fileName: 'clip.mp4',
          fileSize: 1000,
          mimeType: 'video/mp4',
          duration: 4,
          width: 1920,
          height: 1080,
          fps: 30,
          codec: 'h264',
          bitrate: 10_000_000,
          contentHash: 'aaaa1111bbbb2222',
          tags: [],
          createdAt: 1,
          updatedAt: 1,
        },
      },
    })
    const keyBefore = getSegmentReverseConformKey(baseItem, 30, 'full', false)

    useMediaLibraryStore.setState({
      mediaById: {
        'media-1': {
          id: 'media-1',
          storageType: 'path',
          fileName: 'clip-relinked.mp4',
          fileSize: 2000,
          mimeType: 'video/mp4',
          duration: 4,
          width: 1920,
          height: 1080,
          fps: 30,
          codec: 'h264',
          bitrate: 10_000_000,
          contentHash: 'cccc3333dddd4444',
          tags: [],
          createdAt: 1,
          updatedAt: 2,
        },
      },
    })
    const keyAfter = getSegmentReverseConformKey(baseItem, 30, 'full', false)

    expect(keyBefore).not.toBe(keyAfter)
  })

  it('clearMedia revokes object URLs and deletes reverse-conform OPFS/workspace entries', async () => {
    const revokeSpy = vi.spyOn(URL, 'revokeObjectURL').mockImplementation(() => undefined)
    const createSpy = vi.spyOn(URL, 'createObjectURL').mockReturnValue('blob:rev-1')

    const { readWorkspaceBlob } = await import(
      '@/_legacy/infrastructure/storage/workspace-fs/cache-mirror'
    )
    vi.mocked(readWorkspaceBlob).mockResolvedValueOnce(new Blob([new Uint8Array(16)]))

    const hydrated = await reverseConformService.hydrateItem({
      id: 'item-1',
      type: 'video',
      trackId: 'track-1',
      from: 0,
      durationInFrames: 30,
      label: 'clip.mp4',
      mediaId: 'media-rev',
      src: 'blob:src',
      isReversed: true,
      reverseConformStatus: 'ready',
      reverseConformPath: 'media/media-rev/cache/reverse-conform/v2__full__k1.mp4',
    })
    expect(hydrated.type === 'video' ? hydrated.reverseConformSrc : undefined).toBe('blob:rev-1')
    expect(createSpy).toHaveBeenCalledTimes(1)

    await reverseConformService.clearMedia('media-rev')

    expect(revokeSpy).toHaveBeenCalledWith('blob:rev-1')
    expect(mockOpfsListFiles).toHaveBeenCalledWith('media/media-rev/cache/reverse-conform')
    expect(mockOpfsDeleteFile).toHaveBeenCalledWith(
      'media/media-rev/cache/reverse-conform/v2__full__k1.mp4',
    )
    expect(mockRemoveWorkspaceCacheEntry).toHaveBeenCalledWith(
      ['media', 'media-rev', 'cache', 'reverse-conform'],
      { recursive: true },
    )
  })

  it('defers preview work and holds side-work scheduler while previewFrame !== null (scrubbing)', async () => {
    expect(isPreviewWorkDeferred()).toBe(false)

    const budgetListener = vi.fn()
    const unsub = subscribePreviewWorkBudget(budgetListener)
    const scheduler = new SideWorkScheduler({ transcode: 1 })
    startActivityHolds(scheduler)
    await vi.dynamicImportSettled()

    usePlaybackStore.getState().setPreviewFrame(42)
    await Promise.resolve()
    expect(isPreviewWorkDeferred()).toBe(true)
    expect(scheduler.isHeld()).toBe(true)
    expect(budgetListener).toHaveBeenCalled()

    usePlaybackStore.getState().setPreviewFrame(null)
    await Promise.resolve()
    expect(isPreviewWorkDeferred()).toBe(false)
    expect(scheduler.isHeld()).toBe(false)

    unsub()
  })
})
