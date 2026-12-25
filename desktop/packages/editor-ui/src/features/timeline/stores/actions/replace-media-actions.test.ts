import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { setEditorExtensions } from '@/extensions'
import { useMediaLibraryStore } from '@/features/media-library/stores/media-library-store'
import type { MediaMetadata } from '@/types/storage'
import type { TimelineItem } from '@/types/timeline'
import {
  installTestSessionBridge,
  makeTimelineAudioItem,
  makeTimelineTrack,
  makeTimelineVideoItem,
  resetTimelineItemsTestState,
} from '../../test-helpers'
import { useItemsStore } from '../items-store'
import { useSessionStore } from '../session-store'
import { computeReplacedClipMediaUpdates, replaceClipMedia } from './replace-media-actions'

function makeMedia(overrides: Partial<MediaMetadata>): MediaMetadata {
  return {
    id: 'media-1',
    storageType: 'workspace',
    fileName: 'clip.mp4',
    fileSize: 1024,
    mimeType: 'video/mp4',
    duration: 10,
    width: 1920,
    height: 1080,
    fps: 30,
    codec: 'h264',
    bitrate: 5_000_000,
    tags: [],
    createdAt: 1,
    updatedAt: 1,
    ...overrides,
  }
}

describe('replace-media-actions extension hooks', () => {
  beforeEach(() => {
    resetTimelineItemsTestState()
    setEditorExtensions({})
    useItemsStore.getState().setTracks([
      makeTimelineTrack({ id: 'v1', name: 'V1', kind: 'video', order: 0 }),
      makeTimelineTrack({ id: 'a1', name: 'A1', kind: 'audio', order: 1 }),
    ])
    const oldMedia = makeMedia({ id: 'old-m', fileName: 'old.mp4', duration: 10 })
    const newMedia = makeMedia({ id: 'new-m', fileName: 'new.mp4', duration: 10, width: 3840, height: 2160 })
    useMediaLibraryStore.setState({
      mediaItems: [oldMedia, newMedia],
      mediaById: { [oldMedia.id]: oldMedia, [newMedia.id]: newMedia },
    })
    useSessionStore.getState().clearHistory()
  })

  afterEach(() => {
    setEditorExtensions({})
  })

  it('merges clearMediaBoundItemFields into the PatchItems batch and notifies onClipMediaReplaced for anchor and linked partner', async () => {
    const clearSpy = vi.fn((item: Record<string, unknown>) => {
      if (item.type === 'video') {
        return { shadowRemoval: null, stabilization: null, inputColor: null }
      }
      return undefined
    })
    const replacedSpy = vi.fn()
    setEditorExtensions({
      clearMediaBoundItemFields: clearSpy,
      onClipMediaReplaced: replacedSpy,
    })

    const video = {
      ...makeTimelineVideoItem({
        id: 'vid-1',
        trackId: 'v1',
        mediaId: 'old-m',
        linkedGroupId: 'grp-1',
        from: 0,
        durationInFrames: 60,
      }),
      shadowRemoval: { pieces: [{ jobId: 'j1', path: 'p.mp4', startFrame: 0, frames: 30 }], ranges: [] },
      stabilization: { enabled: true, method: 'default' },
      inputColor: 'dlog-m',
    } as unknown as TimelineItem
    const audio = makeTimelineAudioItem({
      id: 'aud-1',
      trackId: 'a1',
      mediaId: 'old-m',
      linkedGroupId: 'grp-1',
      from: 0,
      durationInFrames: 60,
    })
    useItemsStore.getState().setItems([video, audio])
    installTestSessionBridge()

    const applied = replaceClipMedia('vid-1', 'new-m')
    expect(applied).toBe(true)
    await useSessionStore.getState().flush()

    const updatedVideo = useItemsStore.getState().itemById['vid-1'] as unknown as Record<string, unknown>
    expect(updatedVideo.mediaId).toBe('new-m')
    expect(updatedVideo.shadowRemoval).toBeUndefined()
    expect(updatedVideo.stabilization).toBeUndefined()
    expect(updatedVideo.inputColor).toBeUndefined()
    expect(useItemsStore.getState().itemById['aud-1']?.mediaId).toBe('new-m')
    expect(clearSpy).toHaveBeenCalledTimes(2)
    expect(replacedSpy).toHaveBeenCalledTimes(1)
    expect(replacedSpy.mock.calls[0]?.[0]).toHaveLength(2)

    // Undo restores the cleared media-bound fields in the same undo step.
    await useSessionStore.getState().undo()
    const restoredVideo = useItemsStore.getState().itemById['vid-1'] as unknown as Record<string, unknown>
    expect(restoredVideo.mediaId).toBe('old-m')
    expect(restoredVideo.inputColor).toBe('dlog-m')
  })

  it('normalizes null values from clearMediaBoundItemFields to undefined on computeReplacedClipMediaUpdates', () => {
    setEditorExtensions({
      clearMediaBoundItemFields: () => ({ inputColor: null }),
    })
    const video = {
      ...makeTimelineVideoItem({ id: 'v', mediaId: 'old-m', durationInFrames: 30 }),
      inputColor: 'dlog',
    } as unknown as TimelineItem
    const result = computeReplacedClipMediaUpdates(
      video,
      makeMedia({ id: 'new-m', duration: 10 }),
      30,
    )
    expect(result.ok).toBe(true)
    if (result.ok) {
      expect('inputColor' in result.updates).toBe(true)
      expect((result.updates as Record<string, unknown>).inputColor).toBeUndefined()
    }
  })
})
