import type { AudioStripTelemetry, AudioTelemetry } from '@editor/host-bridge'
import type { AudioRouting } from '@/types/audio'

export type DspProcessorKind =
  | 'voiceIsolation'
  | 'noiseGate'
  | 'deEsser'
  | 'parametricEq'
  | 'compressor'
  | 'loudnessNormalizer'
  | 'limiter'

export type ParametricEqBandKind =
  | 'high-pass'
  | 'low-shelf'
  | 'peaking'
  | 'high-shelf'
  | 'low-pass'
  | 'notch'

export interface VoiceIsolationConfig {
  enabled: boolean
  amount: number
}

export interface ParametricEqBandConfig {
  enabled: boolean
  kind: ParametricEqBandKind
  freqHz: number
  gainDb: number
  q: number
}

export interface ParametricEqConfig {
  enabled: boolean
  outputGainDb: number
  bands: ParametricEqBandConfig[]
}

export interface CompressorConfig {
  enabled: boolean
  thresholdDb: number
  ratio: number
  attackMs: number
  releaseMs: number
  kneeDb: number
  makeupGainDb: number
  sidechainStripId?: string
}

export interface LimiterConfig {
  enabled: boolean
  ceilingDbtp: number
  releaseMs: number
  lookaheadMs: number
}

export interface NoiseGateConfig {
  enabled: boolean
  thresholdDb: number
  rangeDb: number
  attackMs: number
  holdMs: number
  releaseMs: number
  hysteresisDb: number
}

export interface DeEsserConfig {
  enabled: boolean
  frequencyHz: number
  q: number
  thresholdDb: number
  maxReductionDb: number
  attackMs: number
  releaseMs: number
}

export interface LoudnessNormalizerConfig {
  enabled: boolean
  targetLufs: number
  truePeakLimitDbtp: number
  measuredLufs?: number
  measuredTruePeakDbtp?: number
}

export interface ChannelStripDsp {
  bypass: boolean
  order: DspProcessorKind[]
  voiceIsolation: VoiceIsolationConfig
  parametricEq: ParametricEqConfig
  compressor: CompressorConfig
  limiter: LimiterConfig
  noiseGate: NoiseGateConfig
  deEsser: DeEsserConfig
  loudnessNormalizer: LoudnessNormalizerConfig
}

export interface ChannelStripDspPatch {
  bypass?: boolean
  order?: DspProcessorKind[]
  voiceIsolation?: VoiceIsolationConfig
  parametricEq?: ParametricEqConfig
  compressor?: CompressorConfig
  limiter?: LimiterConfig
  noiseGate?: NoiseGateConfig
  deEsser?: DeEsserConfig
  loudnessNormalizer?: LoudnessNormalizerConfig
}

export type StripDspCommand =
  | {
      readonly op: 'setStripDsp'
      readonly strip_id: string
      readonly dsp: ChannelStripDsp
    }
  | {
      readonly op: 'updateStripDsp'
      readonly strip_id: string
      readonly patch: ChannelStripDspPatch
    }
  | {
      readonly op: 'bypassStripDsp'
      readonly strip_id: string
      readonly bypass: boolean
      readonly processor?: DspProcessorKind
    }
  | {
      readonly op: 'reorderStripDsp'
      readonly strip_id: string
      readonly order: readonly DspProcessorKind[]
    }
  | {
      readonly op: 'normalizeStripLoudness'
      readonly strip_id: string
      readonly target_lufs: number
      readonly measured_lufs: number
      readonly true_peak_limit_dbtp?: number
      readonly measured_true_peak_dbtp?: number
    }

export const DEFAULT_DSP_ORDER: readonly DspProcessorKind[] = [
  'voiceIsolation',
  'noiseGate',
  'deEsser',
  'parametricEq',
  'compressor',
  'loudnessNormalizer',
  'limiter',
] as const

export const LOUDNESS_TARGET_PRESETS = [-14, -16, -23] as const

export const MAX_GR_METER_DB = 24

function clampFinite(value: number | undefined, lo: number, hi: number, fallback: number): number {
  if (value === undefined || !Number.isFinite(value)) return fallback
  return Math.min(hi, Math.max(lo, value))
}

export function createDefaultEqBands(): ParametricEqBandConfig[] {
  return [
    { enabled: false, kind: 'high-pass', freqHz: 80, gainDb: 0, q: 0.707 },
    { enabled: true, kind: 'low-shelf', freqHz: 120, gainDb: 0, q: 0.707 },
    { enabled: true, kind: 'peaking', freqHz: 400, gainDb: 0, q: 1.0 },
    { enabled: true, kind: 'peaking', freqHz: 1500, gainDb: 0, q: 1.0 },
    { enabled: true, kind: 'peaking', freqHz: 4000, gainDb: 0, q: 1.0 },
    { enabled: true, kind: 'high-shelf', freqHz: 10000, gainDb: 0, q: 0.707 },
  ]
}

export function createDefaultChannelStripDsp(): ChannelStripDsp {
  return {
    bypass: false,
    order: [...DEFAULT_DSP_ORDER],
    voiceIsolation: { enabled: false, amount: 0 },
    parametricEq: {
      enabled: false,
      outputGainDb: 0,
      bands: createDefaultEqBands(),
    },
    compressor: {
      enabled: false,
      thresholdDb: -18,
      ratio: 4,
      attackMs: 10,
      releaseMs: 120,
      kneeDb: 3,
      makeupGainDb: 0,
    },
    limiter: {
      enabled: false,
      ceilingDbtp: -1,
      releaseMs: 50,
      lookaheadMs: 5,
    },
    noiseGate: {
      enabled: false,
      thresholdDb: -40,
      rangeDb: -40,
      attackMs: 2,
      holdMs: 50,
      releaseMs: 150,
      hysteresisDb: 4,
    },
    deEsser: {
      enabled: false,
      frequencyHz: 6500,
      q: 2,
      thresholdDb: -24,
      maxReductionDb: 12,
      attackMs: 1,
      releaseMs: 60,
    },
    loudnessNormalizer: {
      enabled: false,
      targetLufs: -14,
      truePeakLimitDbtp: -1,
    },
  }
}

export function normalizeDspOrder(order: readonly DspProcessorKind[] | undefined): DspProcessorKind[] {
  const out: DspProcessorKind[] = []
  for (const kind of order ?? []) {
    if (DEFAULT_DSP_ORDER.includes(kind) && !out.includes(kind)) {
      out.push(kind)
    }
  }
  for (const kind of DEFAULT_DSP_ORDER) {
    if (!out.includes(kind)) {
      out.push(kind)
    }
  }
  return out
}

export function clampChannelStripDsp(raw: Partial<ChannelStripDsp> | undefined): ChannelStripDsp {
  const defaults = createDefaultChannelStripDsp()
  if (!raw) return defaults

  const bandsRaw = raw.parametricEq?.bands
  const bands: ParametricEqBandConfig[] =
    bandsRaw && bandsRaw.length > 0
      ? bandsRaw.slice(0, 8).map((band) => ({
          enabled: band.enabled ?? true,
          kind: band.kind ?? 'peaking',
          freqHz: clampFinite(band.freqHz, 20, 20000, 1000),
          gainDb: clampFinite(band.gainDb, -24, 24, 0),
          q: clampFinite(band.q, 0.1, 18, 1),
        }))
      : defaults.parametricEq.bands

  const sidechain = raw.compressor?.sidechainStripId?.trim()
  const measuredLufs =
    raw.loudnessNormalizer?.measuredLufs !== undefined &&
    Number.isFinite(raw.loudnessNormalizer.measuredLufs)
      ? clampFinite(raw.loudnessNormalizer.measuredLufs, -70, 6, -14)
      : undefined
  const measuredTp =
    raw.loudnessNormalizer?.measuredTruePeakDbtp !== undefined &&
    Number.isFinite(raw.loudnessNormalizer.measuredTruePeakDbtp)
      ? clampFinite(raw.loudnessNormalizer.measuredTruePeakDbtp, -70, 24, -1)
      : undefined

  return {
    bypass: Boolean(raw.bypass),
    order: normalizeDspOrder(raw.order),
    voiceIsolation: {
      enabled: Boolean(raw.voiceIsolation?.enabled),
      amount: clampFinite(raw.voiceIsolation?.amount, 0, 1, 0),
    },
    parametricEq: {
      enabled: Boolean(raw.parametricEq?.enabled),
      outputGainDb: clampFinite(raw.parametricEq?.outputGainDb, -24, 24, 0),
      bands,
    },
    compressor: {
      enabled: Boolean(raw.compressor?.enabled),
      thresholdDb: clampFinite(raw.compressor?.thresholdDb, -60, 0, -18),
      ratio: clampFinite(raw.compressor?.ratio, 1, 20, 4),
      attackMs: clampFinite(raw.compressor?.attackMs, 0.1, 200, 10),
      releaseMs: clampFinite(raw.compressor?.releaseMs, 10, 2000, 120),
      kneeDb: clampFinite(raw.compressor?.kneeDb, 0, 24, 3),
      makeupGainDb: clampFinite(raw.compressor?.makeupGainDb, -12, 24, 0),
      ...(sidechain ? { sidechainStripId: sidechain } : {}),
    },
    limiter: {
      enabled: Boolean(raw.limiter?.enabled),
      ceilingDbtp: clampFinite(raw.limiter?.ceilingDbtp, -12, 0, -1),
      releaseMs: clampFinite(raw.limiter?.releaseMs, 10, 1000, 50),
      lookaheadMs: clampFinite(raw.limiter?.lookaheadMs, 0.5, 10, 5),
    },
    noiseGate: {
      enabled: Boolean(raw.noiseGate?.enabled),
      thresholdDb: clampFinite(raw.noiseGate?.thresholdDb, -80, 0, -40),
      rangeDb: clampFinite(raw.noiseGate?.rangeDb, -80, 0, -40),
      attackMs: clampFinite(raw.noiseGate?.attackMs, 0.1, 100, 2),
      holdMs: clampFinite(raw.noiseGate?.holdMs, 0, 1000, 50),
      releaseMs: clampFinite(raw.noiseGate?.releaseMs, 5, 2000, 150),
      hysteresisDb: clampFinite(raw.noiseGate?.hysteresisDb, 0, 24, 4),
    },
    deEsser: {
      enabled: Boolean(raw.deEsser?.enabled),
      frequencyHz: clampFinite(raw.deEsser?.frequencyHz, 2000, 14000, 6500),
      q: clampFinite(raw.deEsser?.q, 0.5, 10, 2),
      thresholdDb: clampFinite(raw.deEsser?.thresholdDb, -60, 0, -24),
      maxReductionDb: clampFinite(raw.deEsser?.maxReductionDb, 0, 24, 12),
      attackMs: clampFinite(raw.deEsser?.attackMs, 0.1, 50, 1),
      releaseMs: clampFinite(raw.deEsser?.releaseMs, 5, 500, 60),
    },
    loudnessNormalizer: {
      enabled: Boolean(raw.loudnessNormalizer?.enabled),
      targetLufs: clampFinite(raw.loudnessNormalizer?.targetLufs, -36, -5, -14),
      truePeakLimitDbtp: clampFinite(raw.loudnessNormalizer?.truePeakLimitDbtp, -6, 0, -1),
      ...(measuredLufs !== undefined ? { measuredLufs } : {}),
      ...(measuredTp !== undefined ? { measuredTruePeakDbtp: measuredTp } : {}),
    },
  }
}

export function resolveStripDsp(routing: AudioRouting): ChannelStripDsp {
  const withDsp = routing as AudioRouting & { dsp?: Partial<ChannelStripDsp> }
  return clampChannelStripDsp(withDsp.dsp)
}

export function isProcessorEnabled(dsp: ChannelStripDsp, kind: DspProcessorKind): boolean {
  switch (kind) {
    case 'voiceIsolation':
      return dsp.voiceIsolation.enabled && dsp.voiceIsolation.amount > 0
    case 'noiseGate':
      return dsp.noiseGate.enabled
    case 'deEsser':
      return dsp.deEsser.enabled
    case 'parametricEq':
      return dsp.parametricEq.enabled
    case 'compressor':
      return dsp.compressor.enabled
    case 'loudnessNormalizer':
      return dsp.loudnessNormalizer.enabled
    case 'limiter':
      return dsp.limiter.enabled
  }
}

export function countActiveDspProcessors(dsp: ChannelStripDsp): number {
  let count = 0
  for (const kind of DEFAULT_DSP_ORDER) {
    if (isProcessorEnabled(dsp, kind)) count += 1
  }
  return count
}

export function hasActiveDsp(dsp: ChannelStripDsp): boolean {
  return !dsp.bypass && countActiveDspProcessors(dsp) > 0
}

export function moveProcessorInOrder(
  order: readonly DspProcessorKind[],
  kind: DspProcessorKind,
  direction: 'up' | 'down',
): DspProcessorKind[] {
  const normalized = normalizeDspOrder(order)
  const index = normalized.indexOf(kind)
  if (index === -1) return normalized
  const target = direction === 'up' ? index - 1 : index + 1
  if (target < 0 || target >= normalized.length) return normalized
  const next = [...normalized]
  const current = next[index]!
  next[index] = next[target]!
  next[target] = current
  return next
}

export function readStripGainReductionDb(telemetry: AudioTelemetry | null, stripId: string): number {
  if (!telemetry?.playing) return 0
  const strip = telemetry.strips.find((s) => s.id === stripId) as
    | (AudioStripTelemetry & { readonly gainReductionDb?: number })
    | undefined
  const gr = strip?.gainReductionDb
  if (gr === undefined || !Number.isFinite(gr) || gr <= 0) return 0
  return Math.min(MAX_GR_METER_DB, gr)
}

export function gainReductionToFraction(grDb: number): number {
  if (!Number.isFinite(grDb) || grDb <= 0) return 0
  return Math.min(1, grDb / MAX_GR_METER_DB)
}
