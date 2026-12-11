import { describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { TooltipProvider } from '@/components/ui/tooltip'
import type { CompositionItem, TimelineItem, VideoItem } from '@/types/timeline'
import { ExportPresetGrid } from '@/features/export/components/export-preset-grid'
import { RotoKeyerSection } from './roto-keyer-section'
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

describe('Pass 2 UX2-06 & P2-DATA-04 render regressions', () => {
  it('renders category filter pills in ExportPresetGrid when presets span multiple categories', () => {
    const html = renderToStaticMarkup(
      <ExportPresetGrid
        presets={[
          { id: 'youtube-4k', labelKey: 'export.settings.presetYoutube4k' },
          { id: 'master-prores', labelKey: 'export.settings.presetMasterProres' },
          { id: 'prores-4444-alpha', labelKey: 'export.settings.presetProres4444Alpha' },
          { id: 'openexr-16f', labelKey: 'export.settings.presetOpenExr16f' },
        ]}
        activePresetId="youtube-4k"
        onApplyPreset={vi.fn()}
      />,
    )
    expect(html).toContain('data-testid="export-preset-categories"')
    expect(html).toContain('data-testid="export-preset-category-all"')
    expect(html).toContain('data-testid="export-preset-category-web"')
    expect(html).toContain('data-testid="export-preset-category-master"')
    expect(html).toContain('data-testid="export-preset-category-alpha"')
    expect(html).toContain('data-testid="export-preset-category-sequence"')
  })

  it('keeps working Chroma/Luma keyers in RotoKeyerSection and hides the no-op Roto Brush stub', () => {
    const clipWithoutKeyer: VideoItem = {
      id: 'v-plain',
      type: 'video',
      trackId: 't1',
      from: 0,
      durationInFrames: 60,
      label: 'Plain',
      src: '',
      effects: [],
    }
    expect(renderToStaticMarkup(<RotoKeyerSection items={[clipWithoutKeyer]} />)).toBe('')

    const clipWithKeyer: VideoItem = {
      ...clipWithoutKeyer,
      effects: [
        {
          id: 'fx-c',
          enabled: true,
          effect: {
            type: 'gpu-effect',
            gpuEffectType: 'gpu-chroma-key',
            params: { viewMode: 'final', screenSoftness: 0.2 },
          },
        },
      ],
    }
    const html = renderToStaticMarkup(<RotoKeyerSection items={[clipWithKeyer]} />)
    expect(html).toContain('data-testid="chroma-key-matte-controls"')
    expect(html).not.toContain('roto.title')
  })
})
