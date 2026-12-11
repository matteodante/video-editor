import { describe, expect, it } from 'vitest'
import { SUPPORTED_LANGUAGE_CODES } from '@/i18n/languages'
import { localeTranslator } from '@/i18n/test-locale-trees'
import {
  buildHueCurvesLutData,
  evaluateClampedVectorCurve,
  evaluateHueCurve,
  evaluatePeriodicHueCurve,
  HUE_CURVE_KINDS,
  HUE_CURVES_LUT_HEIGHT,
  HUE_CURVES_LUT_WIDTH,
  isHueCurveNeutral,
  parseHueCurvePoints,
  rgbToHueLumaSat,
  serializeHueCurvePoints,
} from './hue-curves'
import { computeShotColorMatchFromFrames, shotColorMatchToParams } from './shot-color-match'
import {
  ensureSecondaryColorEffectsRegistered,
  gpuColorMatchDefinition,
  gpuHueCurvesDefinition,
} from './secondary-color-definitions'
import { getGpuEffect, isColorGradeEffectType } from '@/infrastructure/gpu-effects'

describe('hue curves spline math and LUT baking', () => {
  it('returns neutral 0.5 when curves are empty', () => {
    for (const kind of HUE_CURVE_KINDS) {
      expect(evaluateHueCurve(kind, [], 0)).toBeCloseTo(0.5, 6)
      expect(evaluateHueCurve(kind, [], 0.37)).toBeCloseTo(0.5, 6)
      expect(evaluateHueCurve(kind, [], 1)).toBeCloseTo(0.5, 6)
    }
    expect(isHueCurveNeutral([])).toBe(true)
    expect(isHueCurveNeutral([{ x: 0.2, y: 0.5 }])).toBe(true)
    expect(isHueCurveNeutral([{ x: 0.2, y: 0.7 }])).toBe(false)
  })

  it('wraps periodic hue curves seamlessly across the red boundary (0 / 1)', () => {
    const pts = [
      { x: 0.05, y: 0.85 },
      { x: 0.45, y: 0.5 },
      { x: 0.92, y: 0.82 },
    ]
    const left = evaluatePeriodicHueCurve(pts, 0.999)
    const zero = evaluatePeriodicHueCurve(pts, 0)
    const right = evaluatePeriodicHueCurve(pts, 0.001)
    expect(Math.abs(left - zero)).toBeLessThan(0.01)
    expect(Math.abs(right - zero)).toBeLessThan(0.01)
    expect(evaluatePeriodicHueCurve(pts, 0.05)).toBeCloseTo(0.85, 5)
    expect(evaluatePeriodicHueCurve(pts, 0.45)).toBeCloseTo(0.5, 5)
    expect(evaluatePeriodicHueCurve(pts, 0.92)).toBeCloseTo(0.82, 5)
  })

  it('clamps non-periodic vector curves smoothly without overshoot', () => {
    const pts = [
      { x: 0.1, y: 0.2 },
      { x: 0.5, y: 0.5 },
      { x: 0.9, y: 0.25 },
    ]
    expect(evaluateClampedVectorCurve(pts, 0)).toBeCloseTo(0.2, 5)
    expect(evaluateClampedVectorCurve(pts, 0.5)).toBeCloseTo(0.5, 5)
    expect(evaluateClampedVectorCurve(pts, 1)).toBeCloseTo(0.25, 5)
    for (let i = 0; i <= 100; i += 1) {
      const y = evaluateClampedVectorCurve(pts, i / 100)
      expect(y).toBeGreaterThanOrEqual(0.199)
      expect(y).toBeLessThanOrEqual(0.501)
    }
  })

  it('round-trips JSON serialization and bakes a 256x2 RGBA LUT', () => {
    const input = [
      { x: 0.65, y: 0.3 },
      { x: 0.12, y: 0.78 },
    ]
    const json = serializeHueCurvePoints(input, true)
    const parsed = parseHueCurvePoints(json, true)
    expect(parsed).toEqual([
      { x: 0.12, y: 0.78 },
      { x: 0.65, y: 0.3 },
    ])

    const lut = buildHueCurvesLutData({
      hueVsSatPoints: json,
      lumaVsSatPoints: serializeHueCurvePoints(
        [
          { x: 0, y: 0.2 },
          { x: 1, y: 0.8 },
        ],
        false,
      ),
    })
    expect(lut.width).toBe(HUE_CURVES_LUT_WIDTH)
    expect(lut.height).toBe(HUE_CURVES_LUT_HEIGHT)
    expect(lut.data.length).toBe(HUE_CURVES_LUT_WIDTH * HUE_CURVES_LUT_HEIGHT * 4)
    // Neutral hueVsHue stays at ~128 (0.5)
    expect(Math.abs((lut.data[1] ?? 0) - 128)).toBeLessThanOrEqual(1)
  })

  it('converts RGB to hue, luma, and saturation accurately for eyedropper indicators', () => {
    const red = rgbToHueLumaSat(1, 0, 0)
    expect(red.hue).toBeCloseTo(0, 5)
    expect(red.sat).toBeCloseTo(1, 5)
    const green = rgbToHueLumaSat(0, 1, 0)
    expect(green.hue).toBeCloseTo(1 / 3, 4)
    const gray = rgbToHueLumaSat(0.5, 0.5, 0.5)
    expect(gray.sat).toBeCloseTo(0, 5)
    expect(gray.luma).toBeCloseTo(0.5, 4)
  })
})

describe('shot color match solver (TypeScript)', () => {
  it('returns identity CDL for identical frames and recovers exposure/WB shifts', () => {
    const width = 16
    const height = 16
    const refData = new Uint8ClampedArray(width * height * 4)
    const srcData = new Uint8ClampedArray(width * height * 4)
    for (let i = 0; i < width * height; i += 1) {
      const r = ((i % 16) / 15) * 0.75 + 0.1
      const g = (Math.floor(i / 16) / 15) * 0.75 + 0.1
      const b = ((1 - (i % 16) / 15) * 0.65) + 0.15
      refData[i * 4] = Math.round(r * 255)
      refData[i * 4 + 1] = Math.round(g * 255)
      refData[i * 4 + 2] = Math.round(b * 255)
      refData[i * 4 + 3] = 255

      srcData[i * 4] = Math.round(Math.min(1, r * 0.75 + 0.03) * 255)
      srcData[i * 4 + 1] = Math.round(Math.min(1, g * 0.85 + 0.02) * 255)
      srcData[i * 4 + 2] = Math.round(Math.min(1, b * 0.95 + 0.01) * 255)
      srcData[i * 4 + 3] = 255
    }

    const identity = computeShotColorMatchFromFrames(
      { data: refData, width, height },
      { data: refData, width, height },
    )
    expect(identity.slopeR).toBeCloseTo(1, 2)
    expect(identity.slopeG).toBeCloseTo(1, 2)
    expect(identity.slopeB).toBeCloseTo(1, 2)
    expect(identity.offsetR).toBeCloseTo(0, 2)
    expect(identity.powerR).toBeCloseTo(1, 2)

    const matched = computeShotColorMatchFromFrames(
      { data: srcData, width, height },
      { data: refData, width, height },
    )
    expect(matched.slopeR).toBeGreaterThan(1.2)
    expect(matched.slopeR).toBeLessThan(1.45)
    expect(matched.slopeG).toBeGreaterThan(1.1)
    expect(matched.slopeG).toBeLessThan(1.3)
    const params = shotColorMatchToParams(matched)
    expect(params.lift).toBe(0)
    expect(params.gamma).toBe(1)
    expect(params.gain).toBe(1)
  })
})

describe('secondary color effect registration and 10-locale completeness', () => {
  it('registers gpu-hue-curves and gpu-color-match in the GPU effect registry', () => {
    ensureSecondaryColorEffectsRegistered()
    expect(getGpuEffect('gpu-hue-curves')).toBe(gpuHueCurvesDefinition)
    expect(getGpuEffect('gpu-color-match')).toBe(gpuColorMatchDefinition)
    expect(isColorGradeEffectType('gpu-hue-curves')).toBe(true)
    expect(isColorGradeEffectType('gpu-color-match')).toBe(true)
  })

  it.each(SUPPORTED_LANGUAGE_CODES)('%s translates every hueCurves and colorMatch UI string', (lang) => {
    const t = localeTranslator(lang)
    const requiredKeys = [
      'effects.names.gpu-hue-curves',
      'effects.names.gpu-color-match',
      'effects.hueCurves.curveTabsAriaLabel',
      'effects.hueCurves.hueVsSat',
      'effects.hueCurves.hueVsSatShort',
      'effects.hueCurves.hueVsHue',
      'effects.hueCurves.hueVsHueShort',
      'effects.hueCurves.hueVsLuma',
      'effects.hueCurves.hueVsLumaShort',
      'effects.hueCurves.lumaVsSat',
      'effects.hueCurves.lumaVsSatShort',
      'effects.hueCurves.satVsSat',
      'effects.hueCurves.satVsSatShort',
      'effects.hueCurves.pickHue',
      'effects.hueCurves.pickHueTooltip',
      'effects.hueCurves.resetCurve',
      'effects.hueCurves.editorAriaLabel',
      'effects.hueCurves.pointAriaLabel',
      'effects.hueCurves.hint',
      'effects.colorMatch.referenceClip',
      'effects.colorMatch.noReferenceClip',
      'effects.colorMatch.captureReference',
      'effects.colorMatch.matchColor',
      'effects.colorMatch.reset',
      'effects.colorMatch.cdlSlope',
      'effects.colorMatch.cdlOffset',
      'effects.colorMatch.cdlPower',
      'effects.colorMatch.fineTune',
      'effects.colorMatch.referenceCaptured',
      'effects.colorMatch.matched',
      'effects.colorMatch.captureReferenceFirst',
      'effects.colorMatch.captureUnavailable',
      'effects.colorMatch.matchFailed',
    ]
    const missing = requiredKeys.filter((key) => {
      const value = t(key, { defaultValue: '' })
      return typeof value !== 'string' || value.trim() === ''
    })
    expect(missing).toEqual([])
  })
})
