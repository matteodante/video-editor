import { memo } from 'react'
import { useTranslation } from 'react-i18next'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Slider } from '@/components/ui/slider'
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

function ParamSlider({
  label,
  value,
  display,
  min,
  max,
  step,
  onChange,
}: {
  label: string
  value: number
  display: string
  min: number
  max: number
  step: number
  onChange: (value: number) => void
}) {
  return (
    <div className="flex flex-col gap-0.5">
      <div className="flex items-center justify-between text-[10px]">
        <span className="text-muted-foreground">{label}</span>
        <span className="font-mono tabular-nums text-foreground/90">{display}</span>
      </div>
      <Slider
        className="[&_[role=slider]]:h-2.5 [&_[role=slider]]:w-2.5"
        min={min}
        max={max}
        step={step}
        value={[value]}
        aria-label={label}
        onValueChange={([v]) => {
          if (v !== undefined) onChange(v)
        }}
      />
    </div>
  )
}

export const VoiceIsolationControls = memo(function VoiceIsolationControls({
  config,
  onChange,
}: {
  config: VoiceIsolationConfig
  onChange: (next: VoiceIsolationConfig) => void
}) {
  const { t } = useTranslation()
  return (
    <div className="flex flex-col gap-1.5">
      <ParamSlider
        label={t('audioMixer.dsp.voiceIsolation.amount')}
        value={Math.round(config.amount * 100)}
        display={`${Math.round(config.amount * 100)}%`}
        min={0}
        max={100}
        step={1}
        onChange={(pct) => onChange({ enabled: pct > 0 ? true : config.enabled, amount: pct / 100 })}
      />
      <p className="text-[9px] leading-tight text-muted-foreground">
        {t('audioMixer.dsp.voiceIsolation.hint')}
      </p>
    </div>
  )
})

export const ParametricEqControls = memo(function ParametricEqControls({
  config,
  onChange,
}: {
  config: ParametricEqConfig
  onChange: (next: ParametricEqConfig) => void
}) {
  const { t } = useTranslation()
  const updateBand = (index: number, patch: Partial<ParametricEqBandConfig>) => {
    const bands = config.bands.map((b, i) => (i === index ? { ...b, ...patch } : b))
    onChange({ ...config, bands })
  }

  return (
    <div className="flex flex-col gap-2">
      <ParamSlider
        label={t('audioMixer.dsp.parametricEq.outputGain')}
        value={config.outputGainDb}
        display={`${config.outputGainDb >= 0 ? '+' : ''}${config.outputGainDb.toFixed(1)} dB`}
        min={-24}
        max={24}
        step={0.5}
        onChange={(outputGainDb) => onChange({ ...config, outputGainDb })}
      />
      <div className="flex flex-col gap-1.5">
        {config.bands.map((band, index) => (
          <div key={index} className="rounded border border-border/50 bg-muted/20 p-1.5">
            <div className="mb-1 flex items-center justify-between gap-1">
              <div className="flex items-center gap-1.5">
                <Switch
                  checked={band.enabled}
                  onCheckedChange={(enabled) => updateBand(index, { enabled })}
                  aria-label={t('audioMixer.dsp.parametricEq.bandLabel', { index: index + 1 })}
                  className="scale-75"
                />
                <span className="font-mono text-[9px] text-muted-foreground">
                  {t('audioMixer.dsp.parametricEq.bandLabel', { index: index + 1 })}
                </span>
              </div>
              <Select
                value={band.kind}
                onValueChange={(val) => updateBand(index, { kind: val as ParametricEqBandKind })}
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
              <ParamSlider
                label={t('audioMixer.dsp.parametricEq.freq')}
                value={Math.round(band.freqHz)}
                display={band.freqHz >= 1000 ? `${(band.freqHz / 1000).toFixed(1)}k` : `${Math.round(band.freqHz)}`}
                min={20}
                max={18000}
                step={10}
                onChange={(freqHz) => updateBand(index, { freqHz })}
              />
              <ParamSlider
                label={t('audioMixer.dsp.parametricEq.gain')}
                value={band.gainDb}
                display={`${band.gainDb >= 0 ? '+' : ''}${band.gainDb.toFixed(1)}`}
                min={-18}
                max={18}
                step={0.5}
                onChange={(gainDb) => updateBand(index, { gainDb })}
              />
              <ParamSlider
                label={t('audioMixer.dsp.parametricEq.q')}
                value={band.q}
                display={band.q.toFixed(2)}
                min={0.2}
                max={10}
                step={0.1}
                onChange={(q) => updateBand(index, { q })}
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
  onChange,
}: {
  stripId: string
  config: CompressorConfig
  sidechainOptions: readonly { id: string; name: string }[]
  onChange: (next: CompressorConfig) => void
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
        <ParamSlider
          label={t('audioMixer.dsp.compressor.threshold')}
          value={config.thresholdDb}
          display={`${config.thresholdDb.toFixed(1)} dB`}
          min={-60}
          max={0}
          step={0.5}
          onChange={(thresholdDb) => onChange({ ...config, thresholdDb })}
        />
        <ParamSlider
          label={t('audioMixer.dsp.compressor.ratio')}
          value={config.ratio}
          display={`${config.ratio.toFixed(1)}:1`}
          min={1}
          max={20}
          step={0.5}
          onChange={(ratio) => onChange({ ...config, ratio })}
        />
        <ParamSlider
          label={t('audioMixer.dsp.compressor.attack')}
          value={config.attackMs}
          display={`${config.attackMs.toFixed(1)} ms`}
          min={0.5}
          max={150}
          step={0.5}
          onChange={(attackMs) => onChange({ ...config, attackMs })}
        />
        <ParamSlider
          label={t('audioMixer.dsp.compressor.release')}
          value={config.releaseMs}
          display={`${Math.round(config.releaseMs)} ms`}
          min={10}
          max={1000}
          step={5}
          onChange={(releaseMs) => onChange({ ...config, releaseMs })}
        />
        <ParamSlider
          label={t('audioMixer.dsp.compressor.knee')}
          value={config.kneeDb}
          display={`${config.kneeDb.toFixed(1)} dB`}
          min={0}
          max={24}
          step={0.5}
          onChange={(kneeDb) => onChange({ ...config, kneeDb })}
        />
        <ParamSlider
          label={t('audioMixer.dsp.compressor.makeup')}
          value={config.makeupGainDb}
          display={`${config.makeupGainDb >= 0 ? '+' : ''}${config.makeupGainDb.toFixed(1)} dB`}
          min={-12}
          max={24}
          step={0.5}
          onChange={(makeupGainDb) => onChange({ ...config, makeupGainDb })}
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
            onChange(next)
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
  onChange,
}: {
  config: LimiterConfig
  onChange: (next: LimiterConfig) => void
}) {
  const { t } = useTranslation()
  return (
    <div className="grid grid-cols-2 gap-2">
      <ParamSlider
        label={t('audioMixer.dsp.limiter.ceiling')}
        value={config.ceilingDbtp}
        display={`${config.ceilingDbtp.toFixed(1)} dBTP`}
        min={-12}
        max={0}
        step={0.1}
        onChange={(ceilingDbtp) => onChange({ ...config, ceilingDbtp })}
      />
      <ParamSlider
        label={t('audioMixer.dsp.limiter.release')}
        value={config.releaseMs}
        display={`${Math.round(config.releaseMs)} ms`}
        min={10}
        max={1000}
        step={5}
        onChange={(releaseMs) => onChange({ ...config, releaseMs })}
      />
      <ParamSlider
        label={t('audioMixer.dsp.limiter.lookahead')}
        value={config.lookaheadMs}
        display={`${config.lookaheadMs.toFixed(1)} ms`}
        min={0.5}
        max={10}
        step={0.5}
        onChange={(lookaheadMs) => onChange({ ...config, lookaheadMs })}
      />
    </div>
  )
})

export const NoiseGateControls = memo(function NoiseGateControls({
  config,
  onChange,
}: {
  config: NoiseGateConfig
  onChange: (next: NoiseGateConfig) => void
}) {
  const { t } = useTranslation()
  return (
    <div className="grid grid-cols-2 gap-2">
      <ParamSlider
        label={t('audioMixer.dsp.noiseGate.threshold')}
        value={config.thresholdDb}
        display={`${config.thresholdDb.toFixed(1)} dB`}
        min={-80}
        max={0}
        step={0.5}
        onChange={(thresholdDb) => onChange({ ...config, thresholdDb })}
      />
      <ParamSlider
        label={t('audioMixer.dsp.noiseGate.range')}
        value={config.rangeDb}
        display={`${config.rangeDb.toFixed(0)} dB`}
        min={-80}
        max={0}
        step={1}
        onChange={(rangeDb) => onChange({ ...config, rangeDb })}
      />
      <ParamSlider
        label={t('audioMixer.dsp.noiseGate.attack')}
        value={config.attackMs}
        display={`${config.attackMs.toFixed(1)} ms`}
        min={0.1}
        max={100}
        step={0.5}
        onChange={(attackMs) => onChange({ ...config, attackMs })}
      />
      <ParamSlider
        label={t('audioMixer.dsp.noiseGate.hold')}
        value={config.holdMs}
        display={`${Math.round(config.holdMs)} ms`}
        min={0}
        max={500}
        step={5}
        onChange={(holdMs) => onChange({ ...config, holdMs })}
      />
      <ParamSlider
        label={t('audioMixer.dsp.noiseGate.release')}
        value={config.releaseMs}
        display={`${Math.round(config.releaseMs)} ms`}
        min={5}
        max={1000}
        step={5}
        onChange={(releaseMs) => onChange({ ...config, releaseMs })}
      />
      <ParamSlider
        label={t('audioMixer.dsp.noiseGate.hysteresis')}
        value={config.hysteresisDb}
        display={`${config.hysteresisDb.toFixed(1)} dB`}
        min={0}
        max={24}
        step={0.5}
        onChange={(hysteresisDb) => onChange({ ...config, hysteresisDb })}
      />
    </div>
  )
})

export const DeEsserControls = memo(function DeEsserControls({
  config,
  onChange,
}: {
  config: DeEsserConfig
  onChange: (next: DeEsserConfig) => void
}) {
  const { t } = useTranslation()
  return (
    <div className="grid grid-cols-2 gap-2">
      <ParamSlider
        label={t('audioMixer.dsp.deEsser.frequency')}
        value={Math.round(config.frequencyHz)}
        display={`${(config.frequencyHz / 1000).toFixed(1)} kHz`}
        min={2000}
        max={12000}
        step={100}
        onChange={(frequencyHz) => onChange({ ...config, frequencyHz })}
      />
      <ParamSlider
        label={t('audioMixer.dsp.deEsser.threshold')}
        value={config.thresholdDb}
        display={`${config.thresholdDb.toFixed(1)} dB`}
        min={-60}
        max={0}
        step={0.5}
        onChange={(thresholdDb) => onChange({ ...config, thresholdDb })}
      />
      <ParamSlider
        label={t('audioMixer.dsp.deEsser.maxReduction')}
        value={config.maxReductionDb}
        display={`${config.maxReductionDb.toFixed(1)} dB`}
        min={0}
        max={24}
        step={0.5}
        onChange={(maxReductionDb) => onChange({ ...config, maxReductionDb })}
      />
      <ParamSlider
        label={t('audioMixer.dsp.deEsser.q')}
        value={config.q}
        display={config.q.toFixed(1)}
        min={0.5}
        max={8}
        step={0.1}
        onChange={(q) => onChange({ ...config, q })}
      />
    </div>
  )
})

export const LoudnessNormalizerControls = memo(function LoudnessNormalizerControls({
  config,
  onChange,
  onNormalize,
}: {
  config: LoudnessNormalizerConfig
  onChange: (next: LoudnessNormalizerConfig) => void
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
            onClick={() => onChange({ ...config, enabled: true, targetLufs: preset })}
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
        <ParamSlider
          label={t('audioMixer.dsp.loudnessNormalizer.target')}
          value={config.targetLufs}
          display={`${config.targetLufs.toFixed(1)} LUFS`}
          min={-36}
          max={-5}
          step={0.5}
          onChange={(targetLufs) => onChange({ ...config, targetLufs })}
        />
        <ParamSlider
          label={t('audioMixer.dsp.loudnessNormalizer.truePeakGuard')}
          value={config.truePeakLimitDbtp}
          display={`${config.truePeakLimitDbtp.toFixed(1)} dBTP`}
          min={-6}
          max={0}
          step={0.1}
          onChange={(truePeakLimitDbtp) => onChange({ ...config, truePeakLimitDbtp })}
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
