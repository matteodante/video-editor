import { describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { TooltipProvider } from '@/components/ui/tooltip'
import type { GpuEffect, ItemEffect } from '@/types/effects'
import { gpuColorMatchDefinition } from '../../utils/secondary-color-definitions'
import { GpuColorMatchPanel } from './gpu-color-match-panel'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string) => key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

function makeColorMatchEffect(params: Record<string, number | boolean | string> = {}): {
  itemEffect: ItemEffect
  gpuEffect: GpuEffect
} {
  const gpuEffect: GpuEffect = {
    type: 'gpu-effect',
    gpuEffectType: 'gpu-color-match',
    params: {
      referenceClipId: '',
      slopeR: 1,
      slopeG: 1,
      slopeB: 1,
      offsetR: 0,
      offsetG: 0,
      offsetB: 0,
      powerR: 1,
      powerG: 1,
      powerB: 1,
      saturation: 1,
      lift: 0,
      gamma: 1,
      gain: 1,
      strength: 1,
      ...params,
    },
  }
  return {
    itemEffect: { id: 'fx-cm-1', enabled: true, effect: gpuEffect },
    gpuEffect,
  }
}

describe('GpuColorMatchPanel', () => {
  it('renders reference selector, Match Color action, CDL readout, and lift/gamma/gain sliders', () => {
    const { itemEffect, gpuEffect } = makeColorMatchEffect({
      slopeR: 1.24,
      slopeG: 1.02,
      slopeB: 0.86,
      offsetR: 0.02,
      offsetG: -0.01,
      offsetB: 0.03,
      powerR: 1.05,
      powerG: 1.0,
      powerB: 0.94,
    })

    const html = renderToStaticMarkup(
      <TooltipProvider>
        <GpuColorMatchPanel
          itemIds={['clip-1']}
          effect={itemEffect}
          gpuEffect={gpuEffect}
          definition={gpuColorMatchDefinition}
          getKeyframeProperty={() => null}
          onParamChange={() => {}}
          onParamLiveChange={() => {}}
          onParamsBatchChange={() => {}}
          onParamsBatchLiveChange={() => {}}
          onReset={() => {}}
          onToggle={() => {}}
          onRemove={() => {}}
        />
      </TooltipProvider>,
    )

    expect(html).toContain('effects.colorMatch.referenceClip')
    expect(html).toContain('effects.colorMatch.captureReference')
    expect(html).toContain('effects.colorMatch.matchColor')
    expect(html).toContain('data-testid="shot-color-match-apply"')
    expect(html).toContain('effects.colorMatch.reset')
    expect(html).toContain('1.24 / 1.02 / 0.86')
    expect(html).toContain('0.02 / -0.01 / 0.03')
    expect(html).toContain('1.05 / 1.00 / 0.94')
    expect(html).toContain('effects.colorMatch.fineTune')
  })
})
