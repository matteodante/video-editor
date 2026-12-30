import { memo } from 'react'
import { useTranslation } from 'react-i18next'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Switch } from '@/components/ui/switch'
import { cn } from '@/shared/ui/cn'
import {
  LOUDNESS_TARGET_PRESETS,
  type CompressorConfig,
  type DeEsserConfig,
  type LimiterConfig,
  type LoudnessNormalizerConfig,
  type NoiseGateConfig,
  type ParametricEqBandConfig,
  type ParametricEqBandKind,
  type ParametricEqConfig,
  type VoiceIsolationConfig,
} from '../../model/dsp-model'
import { commitMixerParam, MixerParamSlider, type MixerParamEdit } from '../mixer-param-slider'
import { GainReductionMeter } from './gain-reduction-meter'

const NO_SIDECHAIN = '__none__'

const EQ_BAND_KINDS: readonly ParametricEqBandKind[] = [
  'high-pass',
  'low-shelf',
  'peaking',
  'high-shelf',
  'low-pass',
  'band-pass',
  'notch',
]

export const VoiceIsolationControls = memo(function VoiceIsolationControls({
  config,
  edit,
}: {
  config: VoiceIsolationConfig
  edit: (next: VoiceIsolationConfig) => MixerParamEdit
}) {
  const { t } = useTranslation()
  return (
    <div className="flex flex-col gap-1.5">
      <MixerParamSlider
        label={t('audioMixer.dsp.voiceIsolation.amount')}
        value={Math.round(config.amount * 100)}
        format={(v) => `${v}%`}
        min={0}
        max={100}
        step={1}
        edit={(pct) => edit({ enabled: pct > 0 ? true : config.enabled, amount: pct / 100 })}
      />
      <p className="text-[9px] leading-tight text-muted-foreground">
        {t('audioMixer.dsp.voiceIsolation.hint')}
      </p>
    </div>
  )
})

export const ParametricEqControls = memo(function ParametricEqControls({
  config,
  edit,
}: {
  config: ParametricEqConfig
  edit: (next: ParametricEqConfig) => MixerParamEdit
}) {
  const { t } = useTranslation()
  const editBand = (index: number, patch: Partial<ParametricEqBandConfig>) => {
    const bands = config.bands.map((b, i) => (i === index ? { ...b, ...patch } : b))
    return edit({ ...config, bands })
  }

  return (
    <div className="flex flex-col gap-2">
      <MixerParamSlider
        label={t('audioMixer.dsp.parametricEq.outputGain')}
        value={config.outputGainDb}
        format={(v) => `${v >= 0 ? '+' : ''}${v.toFixed(1)} dB`}
        min={-24}
        max={24}
        step={0.5}
        edit={(outputGainDb) => edit({ ...config, outputGainDb })}
      />
      <div className="flex flex-col gap-1.5">
        {config.bands.map((band, index) => (
          <div key={index} className="rounded border border-border/50 bg-muted/20 p-1.5">
            <div className="mb-1 flex items-center justify-between gap-1">
              <div className="flex items-center gap-1.5">
                <Switch
                  checked={band.enabled}
                  onCheckedChange={(enabled) => void commitMixerParam(editBand(index, { enabled }))}
                  aria-label={t('audioMixer.dsp.parametricEq.bandLabel', { index: index + 1 })}
                  className="scale-75"
                />
                <span className="font-mono text-[9px] text-muted-foreground">
                  {t('audioMixer.dsp.parametricEq.bandLabel', { index: index + 1 })}
                </span>
              </div>
              <Select
                value={band.kind}
                onValueChange={(val) => void commitMixerParam(editBand(index, { kind: val as ParametricEqBandKind }))}
              >
                <SelectTrigger className="h-5 w-24 rounded-sm px-1.5 text-[9px]">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {EQ_BAND_KINDS.map((kind) => (
                    <SelectItem key={kind} value={kind} className="text-[10px]">
                      {t(`audioMixer.dsp.parametricEq.types.${kind}`)}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
            <div className="grid grid-cols-3 gap-1.5">
              <MixerParamSlider
                label={t('audioMixer.dsp.parametricEq.freq')}
                value={Math.round(band.freqHz)}
                format={(v) => `${Math.round(v)} Hz`}
                min={20}
                max={18000}
                step={10}
                edit={(freqHz) => editBand(index, { freqHz })}
              />
              <MixerParamSlider
                label={t('audioMixer.dsp.parametricEq.gain')}
                value={band.gainDb}
                format={(v) => `${v >= 0 ? '+' : ''}${v.toFixed(1)}`}
                min={-18}
                max={18}
                step={0.5}
                edit={(gainDb) => editBand(index, { gainDb })}
              />
              <MixerParamSlider
                label={t('audioMixer.dsp.parametricEq.q')}
                value={band.q}
                format={(v) => v.toFixed(2)}
                min={0.2}
                max={10}
                step={0.1}
                edit={(q) => editBand(index, { q })}
              />
            </div>
          </div>
        ))}
      </div>
    </div>
  )
})

export const CompressorControls = memo(function CompressorControls({
  stripId,
  config,
  sidechainOptions,
  edit,
}: {
  stripId: string
  config: CompressorConfig
  sidechainOptions: readonly { id: string; name: string }[]
  edit: (next: CompressorConfig) => MixerParamEdit
}) {
  const { t } = useTranslation()
  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex flex-col gap-0.5">
        <span className="text-[9px] uppercase tracking-wide text-muted-foreground">
          {t('audioMixer.dsp.compressor.gainReduction')}
        </span>
        <GainReductionMeter stripId={stripId} />
      </div>
      <div className="grid grid-cols-2 gap-2">
        <MixerParamSlider
          label={t('audioMixer.dsp.compressor.threshold')}
          value={config.thresholdDb}
          format={(v) => `${v.toFixed(1)} dB`}
          min={-60}
          max={0}
          step={0.5}
          edit={(thresholdDb) => edit({ ...config, thresholdDb })}
        />
        <MixerParamSlider
          label={t('audioMixer.dsp.compressor.ratio')}
          value={config.ratio}
          format={(v) => `${v.toFixed(1)}:1`}
          min={1}
          max={20}
          step={0.5}
          edit={(ratio) => edit({ ...config, ratio })}
        />
        <MixerParamSlider
          label={t('audioMixer.dsp.compressor.attack')}
          value={config.attackMs}
          format={(v) => `${v.toFixed(1)} ms`}
          min={0.5}
          max={150}
          step={0.5}
          edit={(attackMs) => edit({ ...config, attackMs })}
        />
        <MixerParamSlider
          label={t('audioMixer.dsp.compressor.release')}
          value={config.releaseMs}
          format={(v) => `${Math.round(v)} ms`}
          min={10}
          max={1000}
          step={5}
          edit={(releaseMs) => edit({ ...config, releaseMs })}
        />
        <MixerParamSlider
          label={t('audioMixer.dsp.compressor.knee')}
          value={config.kneeDb}
          format={(v) => `${v.toFixed(1)} dB`}
          min={0}
          max={24}
          step={0.5}
          edit={(kneeDb) => edit({ ...config, kneeDb })}
        />
        <MixerParamSlider
          label={t('audioMixer.dsp.compressor.makeup')}
          value={config.makeupGainDb}
          format={(v) => `${v >= 0 ? '+' : ''}${v.toFixed(1)} dB`}
          min={-12}
          max={24}
          step={0.5}
          edit={(makeupGainDb) => edit({ ...config, makeupGainDb })}
        />
      </div>
      <div className="flex items-center justify-between gap-2 pt-0.5">
        <span className="text-[10px] text-muted-foreground">
          {t('audioMixer.dsp.compressor.sidechain')}
        </span>
        <Select
          value={config.sidechainStripId ?? NO_SIDECHAIN}
          onValueChange={(value) => {
            const next = { ...config }
            if (value === NO_SIDECHAIN) {
              delete next.sidechainStripId
            } else {
              next.sidechainStripId = value
            }
            void commitMixerParam(edit(next))
          }}
        >
          <SelectTrigger className="h-5 w-32 rounded-sm px-1.5 text-[10px]">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value={NO_SIDECHAIN} className="text-xs">
              {t('audioMixer.dsp.compressor.sidechainNone')}
            </SelectItem>
            {sidechainOptions.map((opt) => (
              <SelectItem key={opt.id} value={opt.id} className="text-xs">
                {opt.name}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
    </div>
  )
})

export const LimiterControls = memo(function LimiterControls({
  config,
  edit,
}: {
  config: LimiterConfig
  edit: (next: LimiterConfig) => MixerParamEdit
}) {
  const { t } = useTranslation()
  return (
    <div className="grid grid-cols-2 gap-2">
      <MixerParamSlider
        label={t('audioMixer.dsp.limiter.ceiling')}
        value={config.ceilingDbtp}
        format={(v) => `${v.toFixed(1)} dBTP`}
        min={-12}
        max={0}
        step={0.1}
        edit={(ceilingDbtp) => edit({ ...config, ceilingDbtp })}
      />
      <MixerParamSlider
        label={t('audioMixer.dsp.limiter.release')}
        value={config.releaseMs}
        format={(v) => `${Math.round(v)} ms`}
        min={10}
        max={1000}
        step={5}
        edit={(releaseMs) => edit({ ...config, releaseMs })}
      />
      <MixerParamSlider
        label={t('audioMixer.dsp.limiter.lookahead')}
        value={config.lookaheadMs}
        format={(v) => `${v.toFixed(1)} ms`}
        min={0.5}
        max={10}
        step={0.5}
        edit={(lookaheadMs) => edit({ ...config, lookaheadMs })}
      />
    </div>
  )
})

export const NoiseGateControls = memo(function NoiseGateControls({
  config,
  edit,
}: {
  config: NoiseGateConfig
  edit: (next: NoiseGateConfig) => MixerParamEdit
}) {
  const { t } = useTranslation()
  return (
    <div className="grid grid-cols-2 gap-2">
      <MixerParamSlider
        label={t('audioMixer.dsp.noiseGate.threshold')}
        value={config.thresholdDb}
        format={(v) => `${v.toFixed(1)} dB`}
        min={-80}
        max={0}
        step={0.5}
        edit={(thresholdDb) => edit({ ...config, thresholdDb })}
      />
      <MixerParamSlider
        label={t('audioMixer.dsp.noiseGate.range')}
        value={config.rangeDb}
        format={(v) => `${v.toFixed(0)} dB`}
        min={-80}
        max={0}
        step={1}
        edit={(rangeDb) => edit({ ...config, rangeDb })}
      />
      <MixerParamSlider
        label={t('audioMixer.dsp.noiseGate.attack')}
        value={config.attackMs}
        format={(v) => `${v.toFixed(1)} ms`}
        min={0.1}
        max={100}
        step={0.5}
        edit={(attackMs) => edit({ ...config, attackMs })}
      />
      <MixerParamSlider
        label={t('audioMixer.dsp.noiseGate.hold')}
        value={config.holdMs}
        format={(v) => `${Math.round(v)} ms`}
        min={0}
        max={500}
        step={5}
        edit={(holdMs) => edit({ ...config, holdMs })}
      />
      <MixerParamSlider
        label={t('audioMixer.dsp.noiseGate.release')}
        value={config.releaseMs}
        format={(v) => `${Math.round(v)} ms`}
        min={5}
        max={1000}
        step={5}
        edit={(releaseMs) => edit({ ...config, releaseMs })}
      />
      <MixerParamSlider
        label={t('audioMixer.dsp.noiseGate.hysteresis')}
        value={config.hysteresisDb}
        format={(v) => `${v.toFixed(1)} dB`}
        min={0}
        max={24}
        step={0.5}
        edit={(hysteresisDb) => edit({ ...config, hysteresisDb })}
      />
    </div>
  )
})

export const DeEsserControls = memo(function DeEsserControls({
  config,
  edit,
}: {
  config: DeEsserConfig
  edit: (next: DeEsserConfig) => MixerParamEdit
}) {
  const { t } = useTranslation()
  return (
    <div className="grid grid-cols-2 gap-2">
      <MixerParamSlider
        label={t('audioMixer.dsp.deEsser.frequency')}
        value={config.frequencyHz / 1000}
        format={(v) => `${v.toFixed(1)} kHz`}
        min={2}
        max={12}
        step={0.1}
        edit={(khz) => edit({ ...config, frequencyHz: Math.round(khz * 1000) })}
      />
      <MixerParamSlider
        label={t('audioMixer.dsp.deEsser.threshold')}
        value={config.thresholdDb}
        format={(v) => `${v.toFixed(1)} dB`}
        min={-60}
        max={0}
        step={0.5}
        edit={(thresholdDb) => edit({ ...config, thresholdDb })}
      />
      <MixerParamSlider
        label={t('audioMixer.dsp.deEsser.maxReduction')}
        value={config.maxReductionDb}
        format={(v) => `${v.toFixed(1)} dB`}
        min={0}
        max={24}
        step={0.5}
        edit={(maxReductionDb) => edit({ ...config, maxReductionDb })}
      />
      <MixerParamSlider
        label={t('audioMixer.dsp.deEsser.q')}
        value={config.q}
        format={(v) => v.toFixed(1)}
        min={0.5}
        max={8}
        step={0.1}
        edit={(q) => edit({ ...config, q })}
      />
    </div>
  )
})

export const LoudnessNormalizerControls = memo(function LoudnessNormalizerControls({
  config,
  edit,
  onNormalize,
}: {
  config: LoudnessNormalizerConfig
  edit: (next: LoudnessNormalizerConfig) => MixerParamEdit
  onNormalize: (targetLufs: number, truePeakLimitDbtp: number) => void
}) {
  const { t } = useTranslation()
  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-center gap-1">
        {LOUDNESS_TARGET_PRESETS.map((preset) => (
          <button
            key={preset}
            type="button"
            onClick={() => void commitMixerParam(edit({ ...config, enabled: true, targetLufs: preset }))}
            className={cn(
              'h-5 flex-1 rounded-sm font-mono text-[10px] transition-colors',
              Math.abs(config.targetLufs - preset) < 0.05
                ? 'bg-sky-600 text-white'
                : 'bg-muted/50 text-muted-foreground hover:bg-muted',
            )}
          >
            {preset} LUFS
          </button>
        ))}
      </div>
      <div className="grid grid-cols-2 gap-2">
        <MixerParamSlider
          label={t('audioMixer.dsp.loudnessNormalizer.target')}
          value={config.targetLufs}
          format={(v) => `${v.toFixed(1)} LUFS`}
          min={-36}
          max={-5}
          step={0.5}
          edit={(targetLufs) => edit({ ...config, targetLufs })}
        />
        <MixerParamSlider
          label={t('audioMixer.dsp.loudnessNormalizer.truePeakGuard')}
          value={config.truePeakLimitDbtp}
          format={(v) => `${v.toFixed(1)} dBTP`}
          min={-6}
          max={0}
          step={0.1}
          edit={(truePeakLimitDbtp) => edit({ ...config, truePeakLimitDbtp })}
        />
      </div>
      <div className="text-[10px] text-muted-foreground">
        {config.measuredLufs !== undefined
          ? t('audioMixer.dsp.loudnessNormalizer.measured', {
              lufs: config.measuredLufs.toFixed(1),
            })
          : t('audioMixer.dsp.loudnessNormalizer.measureFirst')}
      </div>
      <button
        type="button"
        onClick={() => onNormalize(config.targetLufs, config.truePeakLimitDbtp)}
        className="h-6 rounded-sm bg-sky-600/85 px-2 text-[10px] font-medium text-white hover:bg-sky-600"
      >
        {t('audioMixer.dsp.loudnessNormalizer.apply')}
      </button>
    </div>
  )
})
