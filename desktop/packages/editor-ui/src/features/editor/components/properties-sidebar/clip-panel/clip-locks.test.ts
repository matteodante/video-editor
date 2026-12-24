import { describe, expect, it } from 'vitest'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import { getClipLocks } from './clip-locks'

const track = (id: string, extra: Partial<TimelineTrack> = {}) =>
  ({ id, name: id, locked: false, ...extra }) as TimelineTrack
const clip = (trackId: string) => ({ id: `clip-${trackId}`, trackId }) as TimelineItem

describe('getClipLocks', () => {
  it('names each locked track once', () => {
    const tracks = [track('v1', { locked: true }), track('v2'), track('a1', { locked: true })]
    const locks = getClipLocks([clip('v1'), clip('v1'), clip('v2')], tracks)
    expect(locks.map((lock) => lock.id)).toEqual(['v1'])
  })

  it('names the locked group around a track', () => {
    const tracks = [
      track('group', { isGroup: true, locked: true }),
      track('v1', { parentTrackId: 'group' }),
    ]
    expect(getClipLocks([clip('v1')], tracks).map((lock) => lock.id)).toEqual(['group'])
  })
})
