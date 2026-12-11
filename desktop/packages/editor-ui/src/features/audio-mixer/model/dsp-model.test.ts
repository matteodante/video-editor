import { describe, expect, it } from 'vitest'
import type { AudioTelemetry } from '@editor/host-bridge'
import { EMPTY_AUDIO_TELEMETRY } from '@editor/host-bridge'
import deLocale from '@/i18n/locales/partials/de/audio-mixer.json'
import enLocale from '@/i18n/locales/partials/en/audio-mixer.json'
import esLocale from '@/i18n/locales/partials/es/audio-mixer.json'
import frLocale from '@/i18n/locales/partials/fr/audio-mixer.json'
import itLocale from '@/i18n/locales/partials/it/audio-mixer.json'
import jaLocale from '@/i18n/locales/partials/ja/audio-mixer.json'
import koLocale from '@/i18n/locales/partials/ko/audio-mixer.json'
import ptBRLocale from '@/i18n/locales/partials/pt-BR/audio-mixer.json'
import trLocale from '@/i18n/locales/partials/tr/audio-mixer.json'
import zhLocale from '@/i18n/locales/partials/zh/audio-mixer.json'
import {
  DEFAULT_DSP_ORDER,
  MAX_GR_METER_DB,
  clampChannelStripDsp,
  countActiveDspProcessors,
  createDefaultChannelStripDsp,
  gainReductionToFraction,
  hasActiveDsp,
  moveProcessorInOrder,
  normalizeDspOrder,
  readStripGainReductionDb,
  resolveStripDsp,
} from './dsp-model'

function flattenKeys(obj: Record<string, unknown>, prefix = ''): string[] {
  const keys: string[] = []
  for (const [k, v] of Object.entries(obj)) {
    const full = prefix ? `${prefix}.${k}` : k
    if (v && typeof v === 'object' && !Array.isArray(v)) {
      keys.push(...flattenKeys(v as Record<string, unknown>, full))
    } else {
      keys.push(full)
    }
  }
  return keys.sort()
}

describe('channel-strip DSP model', () => {
  it('provides clean default configuration with 6 EQ bands and canonical order', () => {
    const dsp = createDefaultChannelStripDsp()
    expect(dsp.bypass).toBe(false)
    expect(dsp.order).toEqual([...DEFAULT_DSP_ORDER])
    expect(dsp.parametricEq.bands).toHaveLength(6)
    expect(countActiveDspProcessors(dsp)).toBe(0)
    expect(hasActiveDsp(dsp)).toBe(false)
  })

  it('clamps out-of-range and non-finite parameters across all seven DSP modules', () => {
    const clamped = clampChannelStripDsp({
      bypass: false,
      order: ['limiter', 'limiter', 'parametricEq'],
      voiceIsolation: { enabled: true, amount: 2.5 },
      parametricEq: {
        enabled: true,
        outputGainDb: Number.NaN,
        bands: [{ enabled: true, kind: 'peaking', freqHz: 5, gainDb: 99, q: -1 }],
      },
      compressor: {
        enabled: true,
        thresholdDb: -120,
        ratio: 100,
        attackMs: 0,
        releaseMs: 99999,
        kneeDb: -5,
        makeupGainDb: 50,
        sidechainStripId: '  ',
      },
      limiter: { enabled: true, ceilingDbtp: 3, releaseMs: 1, lookaheadMs: 42 },
      noiseGate: {
        enabled: true,
        thresholdDb: 5,
        rangeDb: 10,
        attackMs: 0,
        holdMs: -10,
        releaseMs: 0,
        hysteresisDb: 50,
      },
      deEsser: {
        enabled: true,
        frequencyHz: 100,
        q: 100,
        thresholdDb: 12,
        maxReductionDb: 80,
        attackMs: 0,
        releaseMs: 9999,
      },
      loudnessNormalizer: {
        enabled: true,
        targetLufs: 0,
        truePeakLimitDbtp: 2,
        measuredLufs: -22,
      },
    })

    expect(clamped.order).toHaveLength(DEFAULT_DSP_ORDER.length)
    expect(clamped.order.slice(0, 2)).toEqual(['limiter', 'parametricEq'])
    expect(clamped.voiceIsolation.amount).toBe(1)
    expect(clamped.parametricEq.outputGainDb).toBe(0)
    expect(clamped.parametricEq.bands[0]).toMatchObject({ freqHz: 20, gainDb: 24, q: 0.1 })
    expect(clamped.compressor).toMatchObject({
      thresholdDb: -60,
      ratio: 20,
      attackMs: 0.1,
      releaseMs: 2000,
      kneeDb: 0,
      makeupGainDb: 24,
    })
    expect(clamped.compressor.sidechainStripId).toBeUndefined()
    expect(clamped.limiter).toMatchObject({ ceilingDbtp: 0, releaseMs: 10, lookaheadMs: 10 })
    expect(clamped.noiseGate).toMatchObject({
      thresholdDb: 0,
      rangeDb: 0,
      attackMs: 0.1,
      holdMs: 0,
      releaseMs: 5,
      hysteresisDb: 24,
    })
    expect(clamped.deEsser).toMatchObject({
      frequencyHz: 2000,
      q: 10,
      thresholdDb: 0,
      maxReductionDb: 24,
      attackMs: 0.1,
      releaseMs: 500,
    })
    expect(clamped.loudnessNormalizer).toMatchObject({
      targetLufs: -5,
      truePeakLimitDbtp: 0,
      measuredLufs: -22,
    })
    expect(countActiveDspProcessors(clamped)).toBe(7)
    expect(hasActiveDsp(clamped)).toBe(true)
    expect(hasActiveDsp({ ...clamped, bypass: true })).toBe(false)
  })

  it('reorders processors without duplicating or dropping entries', () => {
    const start = normalizeDspOrder(['compressor'])
    expect(start[0]).toBe('compressor')
    expect(start).toHaveLength(DEFAULT_DSP_ORDER.length)

    const movedDown = moveProcessorInOrder(start, 'compressor', 'down')
    expect(movedDown[1]).toBe('compressor')
    const movedBackUp = moveProcessorInOrder(movedDown, 'compressor', 'up')
    expect(movedBackUp).toEqual(start)
    // Boundary no-op
    expect(moveProcessorInOrder(start, 'compressor', 'up')).toEqual(start)
  })

  it('resolves DSP state from routing and reads live GR telemetry safely', () => {
    const resolved = resolveStripDsp({
      pan: 0,
      ...({ dsp: { voiceIsolation: { enabled: true, amount: 0.5 } } } as object),
    })
    expect(resolved.voiceIsolation).toEqual({ enabled: true, amount: 0.5 })
    expect(hasActiveDsp(resolved)).toBe(true)

    const telemetry: AudioTelemetry = {
      ...EMPTY_AUDIO_TELEMETRY,
      playing: true,
      strips: [
        {
          id: 'a1',
          peakL: 0.5,
          peakR: 0.5,
          rmsL: 0.3,
          rmsR: 0.3,
          volumeDb: 0,
          pan: 0,
          ...({ gainReductionDb: 6.5 } as object),
        },
      ],
    }
    expect(readStripGainReductionDb(telemetry, 'a1')).toBe(6.5)
    expect(readStripGainReductionDb({ ...telemetry, playing: false }, 'a1')).toBe(0)
    expect(gainReductionToFraction(12)).toBeCloseTo(12 / MAX_GR_METER_DB)
    expect(gainReductionToFraction(-3)).toBe(0)
    expect(gainReductionToFraction(99)).toBe(1)
  })
})

describe('audio-mixer DSP 10-locale parity', () => {
  const locales: Record<string, Record<string, unknown>> = {
    de: deLocale,
    en: enLocale,
    es: esLocale,
    fr: frLocale,
    it: itLocale,
    ja: jaLocale,
    ko: koLocale,
    'pt-BR': ptBRLocale,
    tr: trLocale,
    zh: zhLocale,
  }

  it('has identical keys across all 10 locales with non-empty strings', () => {
    const enKeys = flattenKeys(enLocale)
    expect(enKeys.some((k) => k.startsWith('audioMixer.dsp.'))).toBe(true)
    for (const [lang, data] of Object.entries(locales)) {
      const keys = flattenKeys(data)
      expect(keys, `locale ${lang} key parity`).toEqual(enKeys)
      for (const key of keys) {
        const value = key
          .split('.')
          .reduce<unknown>((acc, part) => (acc as Record<string, unknown>)[part], data)
        expect(typeof value, `${lang}:${key}`).toBe('string')
        expect((value as string).trim().length, `${lang}:${key} non-empty`).toBeGreaterThan(0)
      }
    }
  })
})
