import { describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { TooltipProvider } from '@/components/ui/tooltip'
import type { GpuEffect, ItemEffect } from '@/types/effects'
import { gpuHueCurvesDefinition } from '../../utils/secondary-color-definitions'
import { HUE_CURVE_KINDS, serializeHueCurvePoints } from '../../utils/hue-curves'
import { GpuHueCurvesPanel } from './gpu-hue-curves-panel'

vi.mock('react-i18next', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-i18next')>()
  const t = (key: string) => key
  return { ...actual, useTranslation: () => ({ t, ready: true }) }
})

function makeEffect(params: Record<string, number | boolean | string> = {}): {
  itemEffect: ItemEffect
  gpuEffect: GpuEffect
} {
  const gpuEffect: GpuEffect = {
    type: 'gpu-effect',
    gpuEffectType: 'gpu-hue-curves',
    params: {
      strength: 1,
      hueVsSatPoints: '',
      hueVsHuePoints: '',
      hueVsLumaPoints: '',
      lumaVsSatPoints: '',
      satVsSatPoints: '',
      ...params,
    },
  }
  return {
    itemEffect: { id: 'fx-hue-1', enabled: true, effect: gpuEffect },
    gpuEffect,
  }
}

describe('GpuHueCurvesPanel', () => {
  it('renders all five vector curve tabs, spectrum canvas, eyedropper and reset controls', () => {
    const { itemEffect, gpuEffect } = makeEffect()
    const html = renderToStaticMarkup(
      <TooltipProvider>
        <GpuHueCurvesPanel
          itemIds={['clip-1']}
          effect={itemEffect}
          gpuEffect={gpuEffect}
          definition={gpuHueCurvesDefinition}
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

    for (const kind of HUE_CURVE_KINDS) {
      expect(html).toContain(`data-hue-curve-tab="${kind}"`)
    }
    expect(html).toContain('data-hue-curves-editor="hueVsSat"')
    expect(html).toContain('effects.hueCurves.pickHue')
    expect(html).toContain('effects.hueCurves.resetCurve')
    expect(html).toContain('linearGradient')
    expect(html).toContain('#ef4444')
  })

  it('renders serialized control points as interactive slider nodes on the SVG canvas', () => {
    const { itemEffect, gpuEffect } = makeEffect({
      hueVsSatPoints: serializeHueCurvePoints(
        [
          { x: 0.15, y: 0.75 },
          { x: 0.55, y: 0.35 },
          { x: 0.85, y: 0.65 },
        ],
        true,
      ),
    })
    const html = renderToStaticMarkup(
      <TooltipProvider>
        <GpuHueCurvesPanel
          itemIds={['clip-1']}
          effect={itemEffect}
          gpuEffect={gpuEffect}
          definition={gpuHueCurvesDefinition}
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

    expect(html).toContain('data-hue-curve-point="0"')
    expect(html).toContain('data-hue-curve-point="1"')
    expect(html).toContain('data-hue-curve-point="2"')
    expect(html).toContain('role="slider"')
  })
})
