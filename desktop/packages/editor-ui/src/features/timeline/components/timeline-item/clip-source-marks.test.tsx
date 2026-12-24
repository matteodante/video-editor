import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it } from 'vitest'
import { setEditorExtensions } from '@/extensions'
import { makeTimelineVideoItem } from '@/features/timeline/test-helpers'
import type { VideoItem } from '@/types/timeline'
import { ClipSourceMarks, projectSourceMarksToTimeline } from './clip-source-marks'

describe('ClipSourceMarks timeline source-range projection', () => {
  afterEach(() => {
    setEditorExtensions({})
  })

  it('maps untrimmed, trimmed, and completely clipped source ranges accurately', () => {
    const clip = makeTimelineVideoItem({
      id: 'v1',
      from: 0,
      durationInFrames: 90,
      sourceStart: 0,
      sourceEnd: 90,
      sourceFps: 30,
    })
    const untrimmed = projectSourceMarksToTimeline(
      clip,
      [{ startFrame: 0, endFrame: 45, label: 'Cleaned' }],
      30,
    )
    expect(untrimmed).toHaveLength(1)
    expect(untrimmed[0]!.leftRatio).toBeCloseTo(0, 6)
    expect(untrimmed[0]!.rightRatio).toBeCloseTo(0.5, 6)

    // Trimmed head (sourceStart = 30, duration = 60 -> plays source 30..89)
    const trimmed: VideoItem = { ...clip, sourceStart: 30, durationInFrames: 60 }
    const partial = projectSourceMarksToTimeline(
      trimmed,
      [{ startFrame: 0, endFrame: 60, label: 'Cleaned' }],
      30,
    )
    expect(partial).toHaveLength(1)
    expect(partial[0]!.leftRatio).toBeCloseTo(0, 6)
    expect(partial[0]!.rightRatio).toBeCloseTo(0.5, 6)

    // Mark completely before trimmed head -> omitted
    const clippedOut = projectSourceMarksToTimeline(
      trimmed,
      [{ startFrame: 0, endFrame: 30, label: 'Cleaned' }],
      30,
    )
    expect(clippedOut).toEqual([])
  })

  it('maps source ranges through constant speed, differing sourceFps, speed curves, and reverse', () => {
    // 2x speed: clip frames 0..44 play source frames 0..88 -> mark [30, 60) maps to clip [15, 30)
    const fast = makeTimelineVideoItem({
      id: 'v-fast',
      from: 0,
      durationInFrames: 45,
      sourceStart: 0,
      sourceEnd: 90,
      sourceFps: 30,
      speed: 2,
    })
    const fastSegs = projectSourceMarksToTimeline(
      fast,
      [{ startFrame: 30, endFrame: 60, label: 'Fast' }],
      30,
    )
    expect(fastSegs).toHaveLength(1)
    expect(fastSegs[0]!.leftRatio).toBeCloseTo(15 / 45, 6)
    expect(fastSegs[0]!.rightRatio).toBeCloseTo(30 / 45, 6)

    // Speed curve: linear ramp from 0.5x at frame 0 to 2.5x at frame 60.
    // Integral from 0..30 is 30 source frames; integral from 30..60 is 60 source frames.
    const ramped: VideoItem = {
      ...makeTimelineVideoItem({
        id: 'v-ramp',
        from: 0,
        durationInFrames: 60,
        sourceStart: 0,
        sourceEnd: 90,
        sourceFps: 30,
      }),
      speedCurve: {
        keys: [
          { frame: 0, speed: 0.5, ease: 'linear' },
          { frame: 60, speed: 2.5, ease: 'linear' },
        ],
      },
    }
    // Source [0, 30) occupies the entire first half of the clip (frames 0..30 -> 0..0.5)
    const rampSegs = projectSourceMarksToTimeline(
      ramped,
      [{ startFrame: 0, endFrame: 30, label: 'Ramped' }],
      30,
    )
    expect(rampSegs).toHaveLength(1)
    expect(rampSegs[0]!.leftRatio).toBeCloseTo(0, 6)
    expect(rampSegs[0]!.rightRatio).toBeCloseTo(0.5, 6)

    // Reversed clip: source [0, 30) plays during the LAST third of a 90-frame clip (clip frames 60..90)
    const reversed: VideoItem = {
      ...makeTimelineVideoItem({
        id: 'v-rev',
        from: 0,
        durationInFrames: 90,
        sourceStart: 0,
        sourceEnd: 90,
        sourceFps: 30,
      }),
      isReversed: true,
    }
    const revSegs = projectSourceMarksToTimeline(
      reversed,
      [{ startFrame: 0, endFrame: 30, label: 'Rev' }],
      30,
    )
    expect(revSegs).toHaveLength(1)
    expect(revSegs[0]!.leftRatio).toBeCloseTo(60 / 90, 6)
    expect(revSegs[0]!.rightRatio).toBeCloseTo(1, 6)
  })

  it('renders extension source mark strips with tooltips and renders nothing without the extension', () => {
    const clip = makeTimelineVideoItem({
      id: 'v-render',
      from: 0,
      durationInFrames: 100,
      sourceStart: 0,
      sourceEnd: 100,
      sourceFps: 30,
    })
    expect(renderToStaticMarkup(<ClipSourceMarks item={clip} fps={30} />)).toBe('')

    setEditorExtensions({
      clipSourceMarks: () => [{ startFrame: 20, endFrame: 70, label: 'Frames 20–69 are cleaned.' }],
    })
    const html = renderToStaticMarkup(<ClipSourceMarks item={clip} fps={30} />)
    expect(html).toContain('data-testid="clip-source-mark"')
    expect(html).toContain('left:20%')
    expect(html).toContain('50%')
    expect(html).toContain('data-tooltip="Frames 20–69 are cleaned."')
    expect(html).not.toContain(' title=')
  })
})
