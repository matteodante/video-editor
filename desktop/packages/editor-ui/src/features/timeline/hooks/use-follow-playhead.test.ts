import { beforeEach, describe, expect, it } from 'vitest'
import { mainTimelineScrubActiveRef } from '@/shared/timeline/main-timeline-scrub'
import { useTimelineSettingsStore } from '../stores/timeline-settings-store'
import { useTimelineViewportStore } from '../stores/timeline-viewport-store'
import { pixelsToFrameNow } from '../utils/zoom-conversions'
import { followPlayhead } from './use-follow-playhead'

describe('followPlayhead', () => {
  const viewportWidth = 500
  const inside = () => pixelsToFrameNow(viewportWidth / 2)
  const outside = () => pixelsToFrameNow(viewportWidth * 2)
  const asked = () => useTimelineViewportStore.getState().pendingScrollToFrame

  beforeEach(() => {
    mainTimelineScrubActiveRef.current = false
    useTimelineSettingsStore.setState({ isTimelineLoading: false })
    useTimelineViewportStore.setState({ scrollLeft: 0, viewportWidth, pendingScrollToFrame: null })
  })

  it('scrolls when the playhead leaves the view', () => {
    followPlayhead(inside(), 0, true)
    expect(asked()).toBeNull()
    followPlayhead(outside(), inside(), true)
    expect(asked()).toBe(outside())
  })

  it('leaves a person who scrolled away during playback, but follows a jump', () => {
    followPlayhead(outside() + 1, outside(), true)
    expect(asked()).toBeNull()
    followPlayhead(outside() + 1, outside(), false)
    expect(asked()).toBe(outside() + 1)
  })

  it('stays out of a playhead drag and of a project that is opening', () => {
    mainTimelineScrubActiveRef.current = true
    followPlayhead(outside(), inside(), false)
    mainTimelineScrubActiveRef.current = false
    useTimelineSettingsStore.setState({ isTimelineLoading: true })
    followPlayhead(outside(), inside(), false)
    expect(asked()).toBeNull()
  })
})
