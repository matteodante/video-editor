import { describe, expect, it } from 'vitest'
import {
  invalidateSkimSourceCacheOnBlobChange,
  invalidateSkimSourceCacheOnMediaChange,
  type CachedAudioSkimSource,
} from './use-timeline-audio-skim-preview'

describe('useTimelineAudioSkimPreview cache invalidation', () => {
  it('invalidates cached skim source on media relink and blob URL changes', () => {
    const mediaA1 = { id: 'a', filePath: '/old/a.mp4' }
    const mediaA2 = { id: 'a', filePath: '/new/a.mp4' }
    const mediaB1 = { id: 'b', filePath: '/b.mp4' }

    const cache = new Map<string, CachedAudioSkimSource>([
      [
        'a',
        {
          mediaUrl: 'blob:old-a',
          mediaKind: 'video',
          mediaRef: mediaA1,
          itemSrc: 'blob:old-a',
          blobUrl: 'blob:old-a',
        },
      ],
      [
        'b',
        {
          mediaUrl: 'blob:b',
          mediaKind: 'audio',
          mediaRef: mediaB1,
          itemSrc: 'blob:b',
          blobUrl: 'blob:b',
        },
      ],
    ])

    invalidateSkimSourceCacheOnMediaChange(
      cache,
      { a: mediaA2, b: mediaB1 },
      { a: mediaA1, b: mediaB1 },
    )
    expect(cache.has('a')).toBe(false)
    expect(cache.has('b')).toBe(true)

    invalidateSkimSourceCacheOnBlobChange(cache, (id) => (id === 'b' ? 'blob:b-new' : null))
    expect(cache.has('b')).toBe(false)
  })
})
