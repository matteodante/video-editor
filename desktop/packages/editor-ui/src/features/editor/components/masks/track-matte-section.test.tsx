import type { ComponentProps } from 'react'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { TooltipProvider } from '@/components/ui/tooltip'
import type { TimelineItem } from '@/types/timeline'
import { NO_LAYER_VALUE } from '@/features/editor/deps/effects-contract'
import { TrackMatteSection } from './track-matte-section'
import { setTrackMatteLayer, setTrackMatteMode } from './track-matte'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string) => key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

// Each render records the props of the selects it builds, in render order (layer, then mode).
const selects: Array<{ value?: string; onValueChange?: (value: string) => void }> = []
vi.mock('@/components/ui/select', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/components/ui/select')>()
  return {
    ...actual,
    Select: (props: ComponentProps<typeof actual.Select>) => {
      selects.push(props)
      return <actual.Select {...props} />
    },
  }
})

vi.mock('./track-matte', async (importOriginal) => {
  const actual = await importOriginal<typeof import('./track-matte')>()
  return { ...actual, setTrackMatteLayer: vi.fn(), setTrackMatteMode: vi.fn() }
})

function layer(id: string, type: TimelineItem['type'], extra: Record<string, unknown> = {}): TimelineItem {
  return { id, type, trackId: 't1', from: 0, durationInFrames: 30, label: id, ...extra } as TimelineItem
}

// Server rendering reads a zustand store's initial state, so the open timeline's items come
// from a fixed list instead of the live store.
const scope: { items: TimelineItem[] } = { items: [] }
vi.mock('@/features/editor/deps/timeline-store', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/features/editor/deps/timeline-store')>()
  return {
    ...actual,
    useItemsStore: (selector: (state: typeof scope) => unknown) => selector(scope),
  }
})

function render(items: TimelineItem[]): string {
  selects.length = 0
  return renderToStaticMarkup(
    <TooltipProvider>
      <TrackMatteSection items={items} />
    </TooltipProvider>,
  )
}

describe('Track Matte section', () => {
  beforeEach(() => {
    vi.mocked(setTrackMatteLayer).mockClear()
    vi.mocked(setTrackMatteMode).mockClear()
    scope.items = [
      layer('clip', 'video'),
      layer('logo', 'image'),
      layer('mask', 'shape', { isMask: true }),
      layer('music', 'audio'),
      layer('title', 'text'),
    ]
  })

  it('stays hidden when nothing selected can take a matte', () => {
    expect(render([scope.items[2]!, scope.items[3]!])).toBe('')
    expect(render([layer('grade', 'adjustment')])).toBe('')
  })

  it('offers None and the other eligible layers, and hides the mode while there is no matte', () => {
    const html = render([scope.items[0]!])

    expect(html).toContain('masks.trackMatte.title')
    expect(html).toContain('masks.trackMatte.layer')
    expect(selects).toHaveLength(1)
    expect(selects[0]?.value).toBe(NO_LAYER_VALUE)
    expect(html).not.toContain('masks.trackMatte.mode')
    expect(html).not.toContain('track-matte-hint')
  })

  it('writes a picked layer, and None as no matte', () => {
    const targets = [scope.items[0]!]
    render(targets)

    selects[0]?.onValueChange?.('logo')
    expect(setTrackMatteLayer).toHaveBeenLastCalledWith(targets, 'logo')
    selects[0]?.onValueChange?.(NO_LAYER_VALUE)
    expect(setTrackMatteLayer).toHaveBeenLastCalledWith(targets, null)
  })

  it('shows the mode and what it does once a matte is set, and writes a picked mode', () => {
    const clip = layer('clip', 'video', { trackMatte: { layerId: 'logo', mode: 'lumaInverted' } })
    const html = render([clip])

    expect(selects.map((select) => select.value)).toEqual(['logo', 'lumaInverted'])
    expect(html).toContain('masks.trackMatte.mode')
    expect(html).toContain('masks.trackMatte.hints.lumaInverted')

    selects[1]?.onValueChange?.('alpha')
    expect(setTrackMatteMode).toHaveBeenCalledWith([clip], 'alpha')
  })

  it('shows Mixed for a selection whose mattes differ, and changes the mode of the matted ones only', () => {
    const matted = layer('clip', 'video', { trackMatte: { layerId: 'logo', mode: 'alpha' } })
    const plain = layer('title', 'text')
    const html = render([matted, plain])

    expect(selects[0]?.value).toBeUndefined()
    expect(html).toContain('editor.shapeSection.mixed')
    selects[1]?.onValueChange?.('luma')
    expect(setTrackMatteMode).toHaveBeenCalledWith([matted], 'luma')
  })
})
