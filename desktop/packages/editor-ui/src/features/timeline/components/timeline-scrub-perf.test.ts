import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { TimelinePlayhead } from './timeline-playhead'
import { TimelineMarkers } from './timeline-markers'

describe('TimelinePlayhead & TimelineMarkers layout isolation (Bug 4)', () => {
  it('renders TimelinePlayhead with contain: layout style and will-change: transform', () => {
    const html = renderToStaticMarkup(createElement(TimelinePlayhead, { inRuler: true }))

    expect(html).toContain('contain:layout style')
    expect(html).toContain('will-change:transform')
  })

  it('renders TimelineMarkers cleanly without crashing', () => {
    const html = renderToStaticMarkup(createElement(TimelineMarkers, { duration: 10, width: 1000 }))

    expect(html).toContain('data-main-timeline-ruler-canvas')
  })
})
