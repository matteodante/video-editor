import { describe, expect, it, vi } from 'vitest'
import type { TimelineItem } from '@/types/timeline'
import { mainPreviewFor, mainPreviewPlayback } from './main-preview'

function clip(id: string, compositionId: string, from: number, durationInFrames: number, sourceStart = 0, speed = 1): TimelineItem {
  return { id, type: 'composition', compositionId, from, durationInFrames, sourceStart, speed } as TimelineItem
}
const comp = (items: TimelineItem[] = [], fps = 60) => ({ items, fps, durationInFrames: 900, keyframes: [] })
const root = (items: TimelineItem[], currentFrame = 0) => ({ ...comp(items), currentFrame })

describe('pinned program monitor', () => {
  it('maps nested cuts and bounds playback to their overlap', () => {
    const view = mainPreviewFor('b', root([clip('parent','a',100,200,40)]), 60, {
      a: comp([clip('child','b',120,350,10)]), b: comp(),
    }, [])!
    expect([view.first, view.end]).toEqual([180,300])
    expect(view.toMain(0)).toEqual(180)
    expect(view.toMain(30)).toEqual(200)
    expect(view.toLocal(200)).toEqual(30)
    expect(view.toMain(200)).toEqual(299)
    const native = { play: vi.fn(), stop: vi.fn(), seek: vi.fn() }
    const playback = mainPreviewPlayback(native, view)
    playback.seek(44)
    playback.play(30, { end: 900 })
    expect(native.seek).toHaveBeenCalledWith(214)
    expect(native.play).toHaveBeenCalledWith(200, { end: 300 })
  })

  it('prefers the entered instance, then the instance under the parent playhead', () => {
    const main = root([clip('early','a',10,40), clip('late','a',100,40)], 110)
    expect(mainPreviewFor('a', main, 60, { a: comp() }, [])?.first).toBe(100)
    expect(mainPreviewFor('a', main, 60, { a: comp() }, ['early'])?.first).toBe(10)
  })

  it('converts source trims, speed and different frame rates in both directions', () => {
    const main = root([clip('take','a',300,50,24,1.5)])
    const view = mainPreviewFor('a', main, 60, { a: comp([], 24) }, [])!
    expect(view.toMain(36)).toBe(320)
    expect(view.toLocal(320)).toBe(36)
  })

  it('keeps unattached compositions, cycles and non-linear time maps local', () => {
    const item = clip('parent','a',0,50)
    expect(mainPreviewFor('b', root([item]), 60, { a: comp([item]) }, [])).toBeNull()
    const remapped = { ...item, timeRemap: {} } as TimelineItem
    expect(mainPreviewFor('a', root([remapped]), 60, { a: comp() }, [])).toBeNull()
  })
})
