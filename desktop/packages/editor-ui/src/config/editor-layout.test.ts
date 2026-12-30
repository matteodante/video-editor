import { describe, expect, it } from 'vitest'
import { fitEditorPanels, timelineBounds } from './editor-layout'

const defaults = { left: 300, right: 320, mediaFull: true, propertiesFull: false }

describe('editor panel sizing', () => {
  it.each([[640, 640], [853, 440], [1280, 720]])(
    'reserves space for playback and both track sections at %i × %i',
    (width, height) => {
      const area = height - 42
      const { min, max } = timelineBounds(area, 36)
      expect((area - 1) * min / 100).toBeGreaterThanOrEqual(216)
      expect((area - 1) * (100 - max) / 100).toBeGreaterThanOrEqual(160)
      const panels = fitEditorPanels(width, defaults, 'split', null)
      expect(panels.center).toBeGreaterThanOrEqual(272)
      expect(panels.leftSidebarOpen && panels.rightSidebarOpen).toBe(width === 1280)
    },
  )

  it('lets either sidebar take the available space without covering the timeline', () => {
    const wide = { left: 540, right: 420, mediaFull: true, propertiesFull: true }
    expect(fitEditorPanels(640, wide, 'split', 'media')).toMatchObject({
      leftSidebarOpen: true, rightSidebarOpen: false, mediaFull: false, center: 272,
    })
    expect(fitEditorPanels(640, wide, 'split', 'properties')).toMatchObject({
      leftSidebarOpen: false, rightSidebarOpen: true, propertiesFull: false, center: 272,
      canExpandTimeline: false,
    })
    expect(fitEditorPanels(1920, wide, 'split', null)).toMatchObject({
      leftSidebarOpen: true, rightSidebarOpen: true, sidebarWidth: 540, rightSidebarWidth: 420,
      mediaFull: true, propertiesFull: true,
    })
  })

  it('only expands the timeline into full columns when the clips still fit', () => {
    expect(fitEditorPanels(640, defaults, 'split', null)).toMatchObject({
      rightSidebarOpen: true, propertiesFull: false, canExpandTimeline: false,
    })
    expect(fitEditorPanels(1280, defaults, 'split', null)).toMatchObject({
      leftSidebarOpen: true, rightSidebarOpen: true, canExpandTimeline: true,
    })
  })

  it('opens Media beside the Color dock even with an inline preference and no room for an inspector', () => {
    const color = { left: 260, right: 340, mediaFull: false, propertiesFull: true }
    for (const priority of ['media', null] as const) {
      expect(fitEditorPanels(640, color, 'color', priority)).toMatchObject({
        leftSidebarOpen: true, rightSidebarOpen: false, mediaFull: true, center: 342,
      })
    }
  })

  it('leaves explicitly hidden panels closed, including after growing', () => {
    for (const width of [640, 1280]) {
      expect(fitEditorPanels(width, { ...defaults, left: 0 }, 'split', null)).toMatchObject({
        leftSidebarOpen: false, rightSidebarOpen: true,
      })
      expect(fitEditorPanels(width, { ...defaults, right: 0 }, 'split', null)).toMatchObject({
        leftSidebarOpen: true, rightSidebarOpen: false,
      })
    }
  })

  it('makes room for the audio mixer and preserves custom split preferences', () => {
    const audio = { ...defaults, left: 260, right: 380 }
    for (const width of [640, 853, 1280]) {
      expect(fitEditorPanels(width, audio, 'mixer', null).center).toBeGreaterThanOrEqual(532)
    }
    expect(fitEditorPanels(640, audio, 'mixer', 'media')).toMatchObject({
      leftSidebarOpen: true, rightSidebarOpen: false, stackMixer: true,
    })
    expect(fitEditorPanels(640, audio, 'mixer', 'properties')).toMatchObject({
      leftSidebarOpen: false, rightSidebarOpen: true, stackMixer: true,
    })
    expect(timelineBounds(398, 33).size).toBeGreaterThan(50)
    expect(timelineBounds(678, 33).size).toBe(33)
  })
})
