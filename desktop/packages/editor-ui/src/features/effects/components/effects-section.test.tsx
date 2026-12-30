import { describe, expect, it, vi } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { TooltipProvider } from '@/components/ui/tooltip'
import { getGpuEffect, getGpuEffectDefaultParams } from '@/infrastructure/gpu-effects'
import { EffectsSection } from './effects-section'
import { GpuEffectPanel } from './panels/gpu-effect-panel'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator } from '@/i18n/test-locale-trees'
import { EFFECT_PRESETS } from '@/types/effects'
import { blendParams, getShowcaseParams } from './effect-thumbnail/engine'
import { LayerStylePanel } from './layer-styles/layer-style-panel'
import { RotoKeyerSection } from '@/features/editor/components/properties-sidebar/clip-panel/roto-keyer-section'
import type { VideoItem } from '@/types/timeline'
import type { ItemEffect } from '@/types/effects'
import { makeTimelineVideoItem } from '@/features/timeline/test-helpers'

const makeVideoItem = (effects: ItemEffect[]): VideoItem =>
  makeTimelineVideoItem({ id: 'clip-1', trackId: 'track-1', durationInFrames: 90, label: 'Test Clip', src: '', effects })

describe('Luma Key, Warp rows, and effect slider precision', () => {
  it('registers gpu-luma-key with uniforms matching Rust and avoids duplication with RotoKeyerSection', () => {
    const def = getGpuEffect('gpu-luma-key')
    expect(def).toBeDefined()
    expect(def?.category).toBe('keying')
    expect(def?.entryPoint).toBe('lumaKeyFragment')
    expect(def?.uniformSize).toBe(32)

    const defaults = getGpuEffectDefaultParams('gpu-luma-key')
    expect(defaults).toEqual({
      thresholdLow: 0.1,
      thresholdHigh: 0.4,
      softness: 0.1,
      invert: false,
      clipBlack: 0,
      clipWhite: 1,
      edgeChoke: 0,
      viewMode: 'final',
    })

    const packed = def?.packUniforms(
      {
        thresholdLow: 0.2,
        thresholdHigh: 0.7,
        softness: 0.15,
        invert: true,
        clipBlack: 0.05,
        clipWhite: 0.95,
        edgeChoke: -0.25,
        viewMode: 'status',
      },
      1920,
      1080,
    )
    expect(Array.from(packed ?? [])).toEqual([
      expect.closeTo(0.2, 5),
      expect.closeTo(0.7, 5),
      expect.closeTo(0.15, 5),
      1,
      expect.closeTo(0.05, 5),
      expect.closeTo(0.95, 5),
      expect.closeTo(-0.25, 5),
      2,
    ])

    const clip = makeVideoItem([
      {
        id: 'fx-luma',
        enabled: true,
        effect: { type: 'gpu-effect', gpuEffectType: 'gpu-luma-key', params: defaults },
      },
    ])

    const effectsHtml = renderToStaticMarkup(
      <TooltipProvider>
        <EffectsSection items={[clip]} />
      </TooltipProvider>,
    )
    expect(effectsHtml).toContain('Luma Key')
    expect(effectsHtml).toContain('Low threshold')
    expect(effectsHtml).toContain('High threshold')

    expect(renderToStaticMarkup(<RotoKeyerSection items={[clip]} hideLumaKey />)).toBe('')
  })

  it('renders compact rows for warp and unknown effects while excluding ofx/wasm plugins', () => {
    const clip = makeVideoItem([
      {
        id: 'fx-mesh',
        enabled: true,
        effect: { type: 'gpu-effect', gpuEffectType: 'gpu-mesh-warp', params: { rows: 4, cols: 4 } },
      },
      {
        id: 'fx-custom',
        enabled: true,
        effect: { type: 'gpu-effect', gpuEffectType: 'gpu-future-custom', params: {} },
      },
      {
        id: 'fx-ofx',
        enabled: true,
        effect: { type: 'gpu-effect', gpuEffectType: 'ofx.org.editor.gain', params: {} },
      },
    ])

    const html = renderToStaticMarkup(
      <EffectsSection items={[clip]} onEditInWarp={vi.fn()} />,
    )
    expect(html).toContain('data-testid="warp-effect-row-gpu-mesh-warp"')
    expect(html).toContain('data-testid="edit-in-warp-btn-fx-mesh"')
    expect(html).toContain('Edit in Tracking &amp; Warp')
    expect(html).toContain('data-testid="unknown-effect-row-gpu-future-custom"')
    expect(html).toContain('gpu-future-custom')
    expect(html).not.toContain('unknown-effect-row-ofx.org.editor.gain')
  })

  it('preserves finer typed precision on continuous GPU params while keeping integer steps on counts', () => {
    const blurDef = getGpuEffect('gpu-gaussian-blur')!
    const effect: ItemEffect = {
      id: 'fx-blur',
      enabled: true,
      effect: {
        type: 'gpu-effect',
        gpuEffectType: 'gpu-gaussian-blur',
        params: { radius: 12.25, samples: 8 },
      },
    }

    const html = renderToStaticMarkup(
      <GpuEffectPanel
        itemIds={['clip-1']}
        effect={effect}
        gpuEffect={effect.effect}
        definition={blurDef}
        getKeyframeProperty={() => null}
        onParamChange={vi.fn()}
        onParamLiveChange={vi.fn()}
        onReset={vi.fn()}
        onToggle={vi.fn()}
        onRemove={vi.fn()}
        onMove={vi.fn()}
        canMoveUp={false}
        canMoveDown={false}
      />,
    )
    // Continuous param (radius, step=1 -> typedStep=0.01) displays 12.25 without rounding to 12.
    expect(html).toContain('12.25')
    // Integer count param (samples, quality: true) stays integer.
    expect(blurDef.params.samples?.quality).toBe(true)
    expect(getGpuEffect('gpu-posterize')?.params.levels?.integer).toBe(true)
    expect(getGpuEffect('gpu-kaleidoscope')?.params.segments?.integer).toBe(true)
  })

  it('uses a balanced non-clipping showcase grade for gpu-color-wheels thumbnails', () => {
    const def = getGpuEffect('gpu-color-wheels')!
    const showcase = getShowcaseParams(def)
    expect(showcase.exposure).toBe(def.params.exposure?.default)
    expect(showcase.lift).toBe(def.params.lift?.default)
    expect(showcase.gain).toBe(def.params.gain?.default)
    expect(showcase.temperature).toBe(22)
    expect(showcase.saturation).toBe(28)
    expect(showcase.shadowsHue).toBe(215)
    expect(showcase.shadowsAmount).toBe(0.35)
    expect(showcase.highlightsHue).toBe(38)
    expect(showcase.highlightsAmount).toBe(0.32)
  })

  it('renders LayerStylePanel color fields with a single PropertyRow label (no double label)', () => {
    const clip = makeVideoItem([])
    const html = renderToStaticMarkup(
      <TooltipProvider>
        <LayerStylePanel
          item={clip}
          style={{
            id: 'ls-1',
            kind: 'dropShadow',
            enabled: true,
            color: '#00000080',
            secondaryColor: '#ffffff',
            opacity: 0.75,
            angle: 135,
            distance: 8,
            size: 12,
            soften: 0,
            depth: 100,
            altitude: 30,
            position: 'outside',
            spread: 0,
          }}
          itemKeyframes={null}
          currentFrame={0}
        />
      </TooltipProvider>,
    )
    const colorLabelMatches = html.match(/>Color<\/span>/g) ?? []
    expect(colorLabelMatches).toHaveLength(1)
  })
})

describe('Effect stack and preview grades', () => {
  it.each(['ofx.gain', 'wasm.tint'])('includes %s in stack actions and empty state', (gpuEffectType) => {
    const clip = makeVideoItem([{
      id: 'plugin', enabled: true, effect: { type: 'gpu-effect', gpuEffectType, params: {} },
    }])
    const html = renderToStaticMarkup(<EffectsSection items={[clip]} />)
    expect(html).toContain('Disable All')
    expect(html).not.toContain('No effects yet')
  })

  it.each(['gpu-curves', 'gpu-lut', 'gpu-hue-curves'])('builds a non-identity %s texture', (type) => {
    const def = getGpuEffect(type)!
    const showcase = getShowcaseParams(def)
    const texture = def.dataTexture!
    const original = texture.build(getGpuEffectDefaultParams(type))
    const graded = texture.build(blendParams(type, showcase, 1))
    expect(graded.data).not.toEqual(original.data)
    if (type === 'gpu-curves') {
      expect(showcase.masterShadowY).toBeLessThan(Number(showcase.masterShadowX))
      expect(showcase.masterHighlightY).toBeGreaterThan(Number(showcase.masterHighlightX))
    } else {
      const key = type === 'gpu-lut' ? 'intensity' : 'strength'
      expect(blendParams(type, showcase, 0)[key]).toBe(0)
      expect(showcase[key]).toBe(1)
    }
  })

  it.each(SUPPORTED_LANGUAGE_CODES)('names every built-in preset and inspector action in %s', (lang) => {
    const translate = localeTranslator(lang)
    const keys = EFFECT_PRESETS.map(({ id }) => `effects.builtInPresets.${id}`)
    for (const key of [...keys, 'common.back', 'particles.enable', 'editor.shapeSection.path']) {
      expect(translate(key)).not.toBe(key)
      expect(translate(key).trim()).not.toBe('')
    }
    expect(translate('editor.markerPanel.notFound')).toBe('editor.markerPanel.notFound')
  })
})
