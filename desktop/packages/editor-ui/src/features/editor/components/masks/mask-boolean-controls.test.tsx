import type { ComponentProps } from 'react'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { TooltipProvider } from '@/components/ui/tooltip'
import type { ItemKeyframes } from '@/types/keyframe'
import type { ShapeItem } from '@/types/timeline'
import { MaskBooleanControls } from './mask-boolean-controls'
import { commitMaskExpansion, setMaskMode } from './mask-edits'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string) => key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

// Each render records the props of the selects and sliders it builds, so a test can drive
// their callbacks the way a pick or a drag would.
const selects: Array<{ value?: string; onValueChange?: (value: string) => void; disabled?: boolean }> = []
type SliderProps = {
  value: number | 'mixed'
  onChange: (value: number) => void
  onReset?: () => void
  disabled?: boolean
  keyframe?: { property: string; currentValue: number; currentValuesByItemId?: Record<string, number> }
}
const sliders: SliderProps[] = []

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

vi.mock('../properties-sidebar/components', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../properties-sidebar/components')>()
  return {
    ...actual,
    PropertySliderControl: (props: SliderProps) => {
      sliders.push(props)
      return <div data-testid="mask-expansion-slider" data-value={String(props.value)} />
    },
  }
})

vi.mock('./mask-edits', async (importOriginal) => {
  const actual = await importOriginal<typeof import('./mask-edits')>()
  return { ...actual, setMaskMode: vi.fn(), commitMaskExpansion: vi.fn() }
})

const PLAYHEAD = 40
vi.mock('@/features/editor/deps/preview', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/features/editor/deps/preview')>()
  return { ...actual, useThrottledFrame: () => PLAYHEAD }
})

// Mask m1 has an expansion lane going 0 px at its frame 0 to 60 px at its frame 60.
const KEYFRAMES = new Map<string, ItemKeyframes | null>([
  [
    'm1',
    {
      itemId: 'm1',
      animationVersion: 2,
      properties: [
        {
          property: 'maskExpansion',
          keyframes: [
            { id: 'k0', frame: 0, value: 0, easing: 'linear' },
            { id: 'k1', frame: 60, value: 60, easing: 'linear' },
          ],
        },
      ],
    },
  ],
  ['m2', null],
])
vi.mock('../properties-sidebar/clip-panel/use-keyframes-by-item-id', () => ({
  useKeyframesByItemId: () => KEYFRAMES,
}))

function mask(id: string, overrides: Partial<ShapeItem> = {}): ShapeItem {
  return {
    id,
    type: 'shape',
    trackId: 't1',
    from: 10,
    durationInFrames: 90,
    label: id,
    shapeType: 'rectangle',
    fillColor: '#ffffff',
    isMask: true,
    ...overrides,
  }
}

function render(masks: ShapeItem[], disabled = false): string {
  selects.length = 0
  sliders.length = 0
  return renderToStaticMarkup(
    <TooltipProvider>
      <MaskBooleanControls masks={masks} disabled={disabled} />
    </TooltipProvider>,
  )
}

describe('Mask Mode and Mask Expansion controls', () => {
  beforeEach(() => vi.mocked(setMaskMode).mockClear())

  it('shows the shared mode, absent reading as Add, and writes a picked mode to every mask', () => {
    const masks = [mask('m2'), mask('m3', { maskMode: 'add' })]
    const html = render(masks)

    expect(html).toContain('masks.mode')
    expect(selects[0]?.value).toBe('add')
    selects[0]?.onValueChange?.('subtract')
    expect(setMaskMode).toHaveBeenCalledWith(masks, 'subtract')
  })

  it('shows Mixed when the masks differ in mode', () => {
    const html = render([mask('m2'), mask('m3', { maskMode: 'intersect' })])

    expect(selects[0]?.value).toBeUndefined()
    expect(html).toContain('editor.shapeSection.mixed')
  })

  it('shows the expansion at the playhead and commits a drag through the keyframe-aware edit', () => {
    const masks = [mask('m1', { maskExpansion: 5 })]
    render(masks)
    const slider = sliders[0]!

    // Frame 40 on the timeline is frame 30 of a mask starting at 10: halfway up its 0..60 lane.
    expect(slider.value).toBe(30)
    expect(slider.keyframe).toMatchObject({ property: 'maskExpansion', currentValue: 30 })

    slider.onChange(-12)
    expect(commitMaskExpansion).toHaveBeenLastCalledWith(masks, -12, KEYFRAMES, PLAYHEAD)
    slider.onReset?.()
    expect(commitMaskExpansion).toHaveBeenLastCalledWith(masks, 0, KEYFRAMES, PLAYHEAD)
  })

  it('reads Mixed for differing expansions and keys each mask at its own value', () => {
    render([mask('m1'), mask('m2', { maskExpansion: -8 })])
    const slider = sliders[0]!

    expect(slider.value).toBe('mixed')
    expect(slider.keyframe?.currentValuesByItemId).toEqual({ m1: 30, m2: -8 })
  })

  it('disables both rows while the selection mixes masks and shapes', () => {
    render([mask('m2')], true)

    expect(selects[0]?.disabled).toBe(true)
    expect(sliders[0]?.disabled).toBe(true)
  })
})
