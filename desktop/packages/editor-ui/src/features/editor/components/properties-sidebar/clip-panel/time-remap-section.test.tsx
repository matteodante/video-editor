import { describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { TooltipProvider } from '@/components/ui/tooltip'
import type { CompositionItem, TimelineItem } from '@/types/timeline'
import { TimeRemapSection } from './time-remap-section'

// The assertions name translation keys, so `t` returns its key whether or not a store module imported on the way
// has already started i18next.
vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string) => key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

// Server rendering reads a zustand store's initial state, so the nested composition and keyframes
// the section looks up come from controlled lookups instead of the live store.
const mockKeyframesState: { keyframesByItemId: Record<string, unknown> } = {
  keyframesByItemId: {},
}

vi.mock('@/features/editor/deps/timeline-store', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/features/editor/deps/timeline-store')>()
  const state = { compositionById: { 'comp-1': { id: 'comp-1', fps: 30, durationInFrames: 120 } } }
  return {
    ...actual,
    useCompositionsStore: (selector: (value: typeof state) => unknown) => selector(state),
    useKeyframesStore: (selector: (value: typeof mockKeyframesState) => unknown) =>
      selector(mockKeyframesState),
  }
})

const item: CompositionItem = {
  id: 'c1',
  type: 'composition',
  trackId: 't1',
  from: 0,
  durationInFrames: 90,
  label: 'Nested',
  compositionId: 'comp-1',
  compositionWidth: 1920,
  compositionHeight: 1080,
}

function render(items: TimelineItem[]): string {
  return renderToStaticMarkup(
    <TooltipProvider>
      <TimeRemapSection items={items} />
    </TooltipProvider>,
  )
}

describe('Time Remap section', () => {
  it('shows only the switch while time remapping is off', () => {
    mockKeyframesState.keyframesByItemId = {}
    const html = render([item])
    expect(html).toContain('data-testid="time-remap-switch"')
    expect(html).toContain('aria-checked="false"')
    expect(html).not.toContain('timeRemap.time')
  })

  it('shows the nested time in seconds while time remapping is on', () => {
    mockKeyframesState.keyframesByItemId = {}
    const html = render([{ ...item, timeRemap: 1.25 }])
    expect(html).toContain('aria-checked="true"')
    expect(html).toContain('timeRemap.time')
    expect(html).toContain('1.25s')
  })

  it('shows the switch on and the slider when a keyframe-only timeRemap lane exists', () => {
    mockKeyframesState.keyframesByItemId = {
      c1: {
        itemId: 'c1',
        animationVersion: 2,
        properties: [
          {
            property: 'timeRemap',
            keyframes: [{ id: 'k0', frame: 0, value: 2.5, easing: 'linear' }],
          },
        ],
      },
    }
    const html = render([item])
    expect(html).toContain('aria-checked="true"')
    expect(html).toContain('timeRemap.time')
    expect(html).toContain('2.5')
    mockKeyframesState.keyframesByItemId = {}
  })

  it('stays hidden for anything but one composition clip', () => {
    mockKeyframesState.keyframesByItemId = {}
    expect(render([item, { ...item, id: 'c2' }])).toBe('')
    expect(render([{ ...item, type: 'video' } as unknown as TimelineItem])).toBe('')
    expect(render([{ ...item, compositionId: 'missing' }])).toBe('')
  })
})
