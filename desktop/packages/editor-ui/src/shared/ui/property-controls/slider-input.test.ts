import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { computeScrubValue, getScrubMultiplier } from './use-property-drag'
import { describe, expect, it } from 'vitest'
import {
  SliderInput,
  defaultTypedStep,
  evaluateMathExpression,
  formatValue,
} from './slider-input'
import {
  computeNextMotionBlurForQuickAction,
  filterEffectsCatalogue,
} from '@/features/editor/utils/effects-catalogue'
import { EFFECT_PRESETS } from '@/types/effects'

describe('formatValue', () => {
  it('shows a stored value that is finer than the drag, and the drag as before', () => {
    expect(formatValue(6.96, 1, 0.01)).toBe('6.96')
    expect(formatValue(7, 1, 0.01)).toBe('7')
    expect(formatValue(1.5, 0.05, 0.05)).toBe('1.50')
    expect(formatValue(6.96, 1, 1)).toBe('7')
  })

  it('takes finer values than the drag in a continuous unit, and whole ones for a count', () => {
    expect(defaultTypedStep(1, '°')).toBe(0.01)
    expect(defaultTypedStep(0.001, 'px')).toBe(0.001)
    expect(defaultTypedStep(1, undefined)).toBe(1)
    expect(defaultTypedStep(1, 's')).toBe(1)
  })
})

describe('evaluateMathExpression', () => {
  it('evaluates basic arithmetic and operator precedence', () => {
    expect(evaluateMathExpression('1920/2')).toBe(960)
    expect(evaluateMathExpression('100 + 25*2')).toBe(150)
    expect(evaluateMathExpression('(100 + 25) * 2')).toBe(250)
    expect(evaluateMathExpression('360*0.5')).toBe(180)
    expect(evaluateMathExpression('10 - 3 - 2')).toBe(5)
    expect(evaluateMathExpression('.5 * 4')).toBe(2)
  })

  it('handles unary signs and nested parentheses', () => {
    expect(evaluateMathExpression('-12+4')).toBe(-8)
    expect(evaluateMathExpression('--5 + +3')).toBe(8)
    expect(evaluateMathExpression('-(10 + 5) / 3')).toBe(-5)
    expect(evaluateMathExpression('((2 + 3) * (4 - 1))')).toBe(15)
  })

  it('rejects empty input, division by zero, and malformed expressions', () => {
    expect(evaluateMathExpression('')).toBeNull()
    expect(evaluateMathExpression('   ')).toBeNull()
    expect(evaluateMathExpression('10/0')).toBeNull()
    expect(evaluateMathExpression('10 / (5 - 5)')).toBeNull()
    expect(evaluateMathExpression('12abc')).toBeNull()
    expect(evaluateMathExpression('alert(1)')).toBeNull()
    expect(evaluateMathExpression('2++')).toBeNull()
    expect(evaluateMathExpression('()')).toBeNull()
    expect(evaluateMathExpression('(1+2')).toBeNull()
    expect(evaluateMathExpression('.')).toBeNull()
  })
})

describe('computeScrubValue & getScrubMultiplier', () => {
  it('applies 1x normal, 10x Shift coarse, and 0.1x Alt/Ctrl/Meta fine precision', () => {
    expect(getScrubMultiplier({})).toBe(1)
    expect(getScrubMultiplier({ shiftKey: true })).toBe(10)
    expect(getScrubMultiplier({ altKey: true })).toBe(0.1)
    expect(getScrubMultiplier({ ctrlKey: true })).toBe(0.1)
    expect(getScrubMultiplier({ metaKey: true })).toBe(0.1)

    expect(
      computeScrubValue({
        currentValue: 20,
        deltaX: 50,
        trackWidth: 200,
        min: 0,
        max: 100,
      }),
    ).toBe(45)

    expect(
      computeScrubValue({
        currentValue: 20,
        deltaX: 10,
        trackWidth: 200,
        min: 0,
        max: 100,
        shiftKey: true,
      }),
    ).toBe(70)

    expect(
      computeScrubValue({
        currentValue: 20,
        deltaX: 100,
        trackWidth: 200,
        min: 0,
        max: 100,
        altKey: true,
      }),
    ).toBe(25)

    expect(
      computeScrubValue({
        currentValue: 20,
        deltaX: 100,
        trackWidth: 200,
        min: 0,
        max: 100,
        metaKey: true,
      }),
    ).toBe(25)
  })

  it('clamps to [min, max] without sticky 10% decile snapping', () => {
    // Near 10% (9.8) and 50% (49.7) should stay linear and never snap to 10 or 50
    const nearDecile = computeScrubValue({
      currentValue: 0,
      deltaX: 19.6,
      trackWidth: 200,
      min: 0,
      max: 100,
    })
    expect(nearDecile).toBeCloseTo(9.8, 5)

    const nearHalf = computeScrubValue({
      currentValue: 0,
      deltaX: 99.4,
      trackWidth: 200,
      min: 0,
      max: 100,
    })
    expect(nearHalf).toBeCloseTo(49.7, 5)

    expect(
      computeScrubValue({
        currentValue: 90,
        deltaX: 100,
        trackWidth: 200,
        min: 0,
        max: 100,
        shiftKey: true,
      }),
    ).toBe(100)

    expect(
      computeScrubValue({
        currentValue: 10,
        deltaX: -100,
        trackWidth: 200,
        min: 0,
        max: 100,
        shiftKey: true,
      }),
    ).toBe(0)
  })
})

describe('SliderInput AE styling & accessibility', () => {
  it('renders compact h-6 AE-blue scrubbable slider with ARIA attributes', () => {
    const html = renderToStaticMarkup(
      createElement(SliderInput, {
        value: 42,
        onChange: () => {},
        min: 0,
        max: 100,
        step: 1,
        unit: '%',
        label: 'Opacity',
      }),
    )

    expect(html).toContain('role="slider"')
    expect(html).toContain('aria-label="Opacity"')
    expect(html).toContain('aria-valuemin="0"')
    expect(html).toContain('aria-valuemax="100"')
    expect(html).toContain('aria-valuenow="42"')
    expect(html).toContain('h-6')
    expect(html).toContain('text-foreground')
    expect(html).toContain('cursor-ew-resize')
    expect(html).toContain('42%')

    const mixedHtml = renderToStaticMarkup(
      createElement(SliderInput, {
        value: 'mixed',
        onChange: () => {},
        min: 0,
        max: 100,
        label: 'Opacity',
      }),
    )
    expect(mixedHtml).toContain('Mixed')
    expect(mixedHtml).not.toContain('aria-valuenow=')
  })
})

describe('filterEffectsCatalogue', () => {
  const sampleCategories = [
    {
      category: 'blur',
      effects: [
        { id: 'gpu-gaussian-blur', name: 'Gaussian Blur', category: 'blur' },
        { id: 'gpu-motion-blur', name: 'Motion Blur', category: 'blur' },
      ],
    },
    {
      category: 'stylize',
      effects: [
        { id: 'gpu-glow', name: 'Glow', category: 'stylize' },
        { id: 'gpu-sharpen', name: 'Sharpen', category: 'stylize' },
        { id: 'gpu-vignette', name: 'Vignette', category: 'stylize' },
        { id: 'gpu-grain', name: 'Grain', category: 'stylize' },
        { id: 'gpu-color-glitch', name: 'Color Glitch', category: 'stylize' },
      ],
    },
    {
      category: 'color',
      effects: [{ id: 'gpu-lut', name: '3D LUT', category: 'color' }],
    },
  ]

  it('returns the full catalogue for empty queries', () => {
    const res = filterEffectsCatalogue({
      query: '   ',
      presets: EFFECT_PRESETS,
      gpuCategories: sampleCategories,
    })

    expect(res.quickActions).toEqual([
      'adjustment-layer',
      'twixtor-optical-flow',
      'rsmb-motion-blur',
    ])
    expect(res.presets).toHaveLength(EFFECT_PRESETS.length)
    expect(res.gpuCategories).toHaveLength(sampleCategories.length)
  })

  it('matches Twixtor, RSMB, and GPU effect aliases', () => {
    const twixtor = filterEffectsCatalogue({
      query: 'twixtor',
      presets: EFFECT_PRESETS,
      gpuCategories: sampleCategories,
    })
    expect(twixtor.quickActions).toEqual(['twixtor-optical-flow'])

    const rsmb = filterEffectsCatalogue({
      query: 'rsmb',
      presets: EFFECT_PRESETS,
      gpuCategories: sampleCategories,
    })
    expect(rsmb.quickActions).toEqual(['rsmb-motion-blur'])
    expect(rsmb.gpuCategories.flatMap((c) => c.effects.map((e) => e.id))).not.toContain(
      'gpu-motion-blur',
    )

    const glow = filterEffectsCatalogue({
      query: 'glow',
      presets: EFFECT_PRESETS,
      gpuCategories: sampleCategories,
    })
    expect(glow.gpuCategories.flatMap((c) => c.effects.map((e) => e.id))).toEqual(['gpu-glow'])

    const adjustment = filterEffectsCatalogue({
      query: 'adjustment',
      presets: EFFECT_PRESETS,
      gpuCategories: sampleCategories,
    })
    expect(adjustment.quickActions).toEqual(['adjustment-layer'])

    for (const [alias, expectedId] of [
      ['optical flow', 'twixtor-optical-flow'],
      ['slow motion', 'twixtor-optical-flow'],
      ['vector blur', 'rsmb-motion-blur'],
      ['motion blur', 'gpu-motion-blur'],
      ['blur', 'gpu-gaussian-blur'],
      ['sharpen', 'gpu-sharpen'],
      ['lut', 'gpu-lut'],
      ['color', 'gpu-lut'],
      ['vignette', 'gpu-vignette'],
      ['glitch', 'gpu-color-glitch'],
      ['grain', 'gpu-grain'],
    ] as const) {
      const result = filterEffectsCatalogue({
        query: alias,
        presets: EFFECT_PRESETS,
        gpuCategories: sampleCategories,
      })
      const ids = [
        ...result.quickActions,
        ...result.presets.map((p) => p.id),
        ...result.gpuCategories.flatMap((c) => c.effects.map((e) => e.id)),
      ]
      expect(ids, `Expected query "${alias}" to include "${expectedId}"`).toContain(expectedId)
    }
  })

  it('returns zero matches for unknown queries', () => {
    const none = filterEffectsCatalogue({
      query: 'nonexistent-effect-xyz',
      presets: EFFECT_PRESETS,
      gpuCategories: sampleCategories,
    })
    expect(none.totalMatches).toBe(0)
    expect(none.quickActions).toEqual([])
    expect(none.presets).toEqual([])
    expect(none.gpuCategories).toEqual([])
  })
})

describe('computeNextMotionBlurForQuickAction', () => {
  it('enables Optical Flow with shutterDegrees=0 on fresh clip without activating RSMB', () => {
    expect(computeNextMotionBlurForQuickAction(undefined, 'optical-flow', false)).toEqual({
      shutterDegrees: 0,
      smoothSlowMotion: 'optical-flow',
    })
  })

  it('toggles Optical Flow off cleanly to null when no RSMB shutter is set', () => {
    expect(
      computeNextMotionBlurForQuickAction(
        { shutterDegrees: 0, smoothSlowMotion: 'optical-flow' },
        'optical-flow',
        true,
      ),
    ).toBeNull()
  })

  it('enables RSMB at 180° on a fresh clip', () => {
    expect(computeNextMotionBlurForQuickAction(undefined, 'rsmb', false)).toEqual({
      shutterDegrees: 180,
    })
  })

  it('preserves custom shutter degrees when toggling Optical Flow on and off', () => {
    const withFlow = computeNextMotionBlurForQuickAction({ shutterDegrees: 240 }, 'optical-flow', false)
    expect(withFlow).toEqual({
      shutterDegrees: 240,
      smoothSlowMotion: 'optical-flow',
    })

    const flowOff = computeNextMotionBlurForQuickAction(withFlow!, 'optical-flow', true)
    expect(flowOff).toEqual({ shutterDegrees: 240 })
  })

  it('preserves Optical Flow and flow params when toggling RSMB off and back on', () => {
    const both = {
      shutterDegrees: 240,
      smoothSlowMotion: 'optical-flow' as const,
      flowDetail: 'high' as const,
      flowEdges: 'nearest' as const,
    }
    const rsmbOff = computeNextMotionBlurForQuickAction(both, 'rsmb', true)
    expect(rsmbOff).toEqual({
      shutterDegrees: 0,
      smoothSlowMotion: 'optical-flow',
      flowDetail: 'high',
      flowEdges: 'nearest',
    })

    const mixedEnable = computeNextMotionBlurForQuickAction(both, 'rsmb', false)
    expect(mixedEnable).toEqual(both)
  })
})
