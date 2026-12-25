import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import type { TimelineTrack } from '@/types/timeline'
import { AudioMeterPanel } from './audio-meter-panel'
import {
  compileAudioMeterGraph,
  resolveCompiledAudioMeterSources,
} from './audio-meter-utils'

describe('AudioMeterPanel compositor & containment (Bug 4)', () => {
  it('renders meter bars with compositor-only transform (scaleY/translate3d) and layout/style/paint containment', () => {
    const html = renderToStaticMarkup(createElement(AudioMeterPanel))

    expect(html).toContain('contain:layout style paint')
    expect(html).toContain('transform:scaleY(var(--meter-l-scale, 0))')
    expect(html).toContain('transform:scaleY(var(--meter-r-scale, 0))')
    expect(html).toContain('translate3d(0, calc(100% - var(--meter-l-peak, 0%)), 0)')
    expect(html).toContain('translate3d(0, calc(100% - var(--meter-r-peak, 0%)), 0)')
    expect(html).toContain('will-change:transform')
    expect(html).not.toContain('transition-[height]')
    expect(html).not.toContain('transition-[bottom]')
    expect(html).not.toContain('height:var(--meter-')
    expect(html).not.toContain('bottom:calc(var(--meter-')
  })

  it('omits disabled audio and video clips from compiled audio meter sources', () => {
    const tracks = [
      {
        id: 'a1',
        name: 'A1',
        kind: 'audio',
        height: 60,
        locked: false,
        syncLock: true,
        visible: true,
        muted: false,
        solo: false,
        volume: 0,
        order: 0,
        items: [
          {
            id: 'aud-enabled',
            type: 'audio',
            trackId: 'a1',
            mediaId: 'm-enabled',
            src: 'file:///enabled.wav',
            from: 0,
            durationInFrames: 60,
            label: 'Enabled',
            sourceStart: 0,
            sourceEnd: 60,
            sourceDuration: 60,
            sourceFps: 30,
          },
          {
            id: 'aud-disabled',
            type: 'audio',
            trackId: 'a1',
            mediaId: 'm-disabled',
            src: 'file:///disabled.wav',
            from: 0,
            durationInFrames: 60,
            label: 'Disabled',
            enabled: false,
            sourceStart: 0,
            sourceEnd: 60,
            sourceDuration: 60,
            sourceFps: 30,
          },
        ],
      },
    ] as unknown as TimelineTrack[]

    const graph = compileAudioMeterGraph({ tracks, transitions: [], fps: 30 })
    const sources = resolveCompiledAudioMeterSources({ graph, frame: 10 })
    expect(sources.map((s) => s.mediaId)).toEqual(['m-enabled'])
  })
})
