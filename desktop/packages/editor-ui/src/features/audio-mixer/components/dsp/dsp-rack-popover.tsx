import { memo, useLayoutEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ArrowDown, ArrowUp, ChevronDown, ChevronRight, Power, RotateCcw, Sliders } from 'lucide-react'
import { toast } from 'sonner'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { Switch } from '@/components/ui/switch'
import { cn } from '@/shared/ui/cn'
import { latestMixerTelemetry } from '../../hooks/mixer-telemetry'
import { runDspCommand } from '../../mixer-commands'
import { commitMixerParam, MixerParamSlider, type MixerParamEdit } from '../mixer-param-slider'
import {
  countActiveDspProcessors,
  createDefaultChannelStripDsp,
  isProcessorEnabled,
  moveProcessorInOrder,
  type ChannelStripDsp,
  type DspProcessorKind,
} from '../../model/dsp-model'
import {
  CompressorControls,
  DeEsserControls,
  LimiterControls,
  LoudnessNormalizerControls,
  NoiseGateControls,
  ParametricEqControls,
  type ProcessorEdit,
  VoiceIsolationControls,
} from './dsp-processor-sections'
import { GainReductionMeter } from './gain-reduction-meter'

// Rust replaces a whole processor per command. A drag can start before the
// preceding edit reaches the session, then keep its handlers through a render.
// Switches and sliders share the latest submitted values in this rack only.
export function useDspEdits(stripId: string, dsp: ChannelStripDsp) {
  const projected = useRef(dsp)
  useLayoutEffect(() => { projected.current = dsp }, [dsp])
  const pending = useRef<Partial<ChannelStripDsp>>({})
  const current = <K extends DspProcessorKind,>(kind: K): ChannelStripDsp[K] =>
    pending.current[kind] ?? projected.current[kind]

  function submitted<K extends DspProcessorKind>(kind: K, next: ChannelStripDsp[K], result: Promise<boolean>) {
    const sentAgainst = projected.current[kind]
    pending.current[kind] = next
    void result.then((stored) => {
      if (pending.current[kind] !== next) return
      delete pending.current[kind]
      // An accepted command can resolve just before React's next layout pass.
      if (stored && projected.current[kind] === sentAgainst) {
        projected.current = { ...projected.current, [kind]: next }
      }
    })
  }

  function edit<K extends DspProcessorKind>(kind: K, label: string): ProcessorEdit<ChannelStripDsp[K]> {
    return (patch): MixerParamEdit => {
      const base = current(kind)
      const next = { ...base, ...(typeof patch === 'function' ? patch(base) : patch) }
      return {
        command: { op: 'updateStripDsp', strip_id: stripId, patch: { [kind]: next } },
        label,
        onSubmitted: (result) => submitted(kind, next, result),
      }
    }
  }

  function toggleProcessor(kind: DspProcessorKind, enabled: boolean) {
    if (kind === 'voiceIsolation' && enabled && current(kind).amount === 0) {
      void commitMixerParam(edit(kind, 'ENABLE_VOICE_ISOLATION')({ enabled, amount: 0.65 }))
      return
    }
    const next = { ...current(kind), enabled }
    submitted(kind, next, runDspCommand(
      { op: 'bypassStripDsp', strip_id: stripId, bypass: !enabled, processor: kind },
      'TOGGLE_DSP_PROCESSOR',
    ))
  }

  function resetRack() {
    const defaults = createDefaultChannelStripDsp()
    const result = runDspCommand({ op: 'setStripDsp', strip_id: stripId, dsp: defaults }, 'RESET_STRIP_DSP')
    for (const kind of defaults.order) submitted(kind, defaults[kind], result)
  }

  return { edit, toggleProcessor, resetRack }
}

interface DspRackControlProps {
  stripId: string
  stripName: string
  dsp: ChannelStripDsp
  sidechainOptions: readonly { id: string; name: string }[]
}

/**
 * Channel-strip DSP rack controls embedded on a mixer track or submix bus strip:
 * - Compact inline one-knob Voice Isolation slider + live GR bar + DSP rack trigger
 * - Full expandable DSP rack popover for all 7 built-in processors with bypass and reordering.
 */
export const DspRackControl = memo(function DspRackControl({
  stripId,
  stripName,
  dsp,
  sidechainOptions,
}: DspRackControlProps) {
  const { t } = useTranslation()
  const [expanded, setExpanded] = useState<DspProcessorKind | null>('voiceIsolation')
  const activeCount = countActiveDspProcessors(dsp)
  const viPercent = Math.round(dsp.voiceIsolation.amount * 100)

  const { edit, toggleProcessor, resetRack } = useDspEdits(stripId, dsp)

  const toggleMasterBypass = () => {
    void runDspCommand(
      { op: 'bypassStripDsp', strip_id: stripId, bypass: !dsp.bypass },
      'TOGGLE_STRIP_DSP_BYPASS',
    )
  }

  const reorderProcessor = (kind: DspProcessorKind, direction: 'up' | 'down') => {
    const order = moveProcessorInOrder(dsp.order, kind, direction)
    void runDspCommand({ op: 'reorderStripDsp', strip_id: stripId, order }, 'REORDER_STRIP_DSP')
  }

  const applyLoudnessNormalize = (targetLufs: number, truePeakLimitDbtp: number) => {
    const stripTelemetry = latestMixerTelemetry()?.telemetry.strips.find((s) => s.id === stripId)
    const liveIntegrated = stripTelemetry?.integrated
    const measured =
      liveIntegrated !== undefined && Number.isFinite(liveIntegrated) && liveIntegrated > -70
        ? liveIntegrated
        : dsp.loudnessNormalizer.measuredLufs

    if (measured !== undefined) {
      void runDspCommand(
        {
          op: 'normalizeStripLoudness',
          strip_id: stripId,
          target_lufs: targetLufs,
          measured_lufs: measured,
          true_peak_limit_dbtp: truePeakLimitDbtp,
        },
        'NORMALIZE_STRIP_LOUDNESS',
      )
    } else {
      toast.info(t('audioMixer.dsp.loudnessNormalizer.measureFirst'))
    }
  }

  return (
    <div className="flex flex-col gap-0.5" data-strip-dsp-controls={stripId}>
      <Popover>
        <PopoverTrigger asChild>
          <button
            type="button"
            aria-label={t('audioMixer.dsp.openRack', { name: stripName })}
            data-tooltip={t('audioMixer.dsp.openRack', { name: stripName })}
            className={cn(
              'flex h-4 items-center justify-between rounded-sm px-1 text-[9px] font-semibold uppercase tracking-wide transition-colors',
              dsp.bypass
                ? 'bg-muted/30 text-muted-foreground line-through'
                : activeCount > 0
                  ? 'bg-sky-600/75 text-white hover:bg-sky-600'
                  : 'bg-muted/40 text-muted-foreground hover:bg-muted/70 hover:text-foreground',
            )}
          >
            <span className="flex items-center gap-0.5">
              <Sliders className="h-2.5 w-2.5" />
              {t('audioMixer.dsp.rackButton')}
            </span>
            {activeCount > 0 && <span className="font-mono text-[8px]">{activeCount}</span>}
          </button>
        </PopoverTrigger>
        <PopoverContent
          side="right"
          align="start"
          className="w-80 p-2 text-xs"
          data-strip-dsp-popover={stripId}
        >
          <div className="mb-2 flex items-center justify-between gap-2 border-b border-border/60 pb-1.5">
            <div className="min-w-0">
              <div className="truncate font-semibold text-foreground">
                {t('audioMixer.dsp.rackTitle', { name: stripName })}
              </div>
              <div className="text-[10px] text-muted-foreground">
                {t('audioMixer.dsp.activeSummary', { count: activeCount })}
              </div>
            </div>
            <div className="flex items-center gap-1">
              <button
                type="button"
                aria-pressed={!dsp.bypass}
                aria-label={t('audioMixer.dsp.bypassAll')}
                data-tooltip={t('audioMixer.dsp.bypassAll')}
                onClick={toggleMasterBypass}
                className={cn(
                  'flex h-6 w-6 items-center justify-center rounded-sm transition-colors',
                  dsp.bypass
                    ? 'bg-muted text-muted-foreground'
                    : 'bg-emerald-600/80 text-white hover:bg-emerald-600',
                )}
              >
                <Power className="h-3.5 w-3.5" />
              </button>
              <button
                type="button"
                aria-label={t('audioMixer.dsp.resetRack')}
                data-tooltip={t('audioMixer.dsp.resetRack')}
                onClick={resetRack}
                className="flex h-6 w-6 items-center justify-center rounded-sm bg-muted/60 text-muted-foreground hover:bg-muted hover:text-foreground"
              >
                <RotateCcw className="h-3 w-3" />
              </button>
            </div>
          </div>

          <div className="max-h-[min(420px,calc(var(--radix-popover-content-available-height)-72px))] overflow-y-auto pr-2">
            <div className="flex flex-col gap-1.5">
              {dsp.order.map((kind, idx) => {
                const enabled = isProcessorEnabled(dsp, kind)
                const isOpen = expanded === kind
                return (
                  <div
                    key={kind}
                    className={cn(
                      'rounded border border-border/60 bg-background/70',
                      dsp.bypass && 'opacity-60',
                    )}
                    data-dsp-module={kind}
                  >
                    <div className="flex items-center gap-1 px-1.5 py-1">
                      <button
                        type="button"
                        onClick={() => setExpanded(isOpen ? null : kind)}
                        className="flex min-w-0 flex-1 items-center gap-1 text-left text-[11px] font-medium"
                      >
                        {isOpen ? (
                          <ChevronDown className="h-3 w-3 shrink-0 text-muted-foreground" />
                        ) : (
                          <ChevronRight className="h-3 w-3 shrink-0 text-muted-foreground" />
                        )}
                        <span className="truncate">{t(`audioMixer.dsp.modules.${kind}`)}</span>
                      </button>
                      <button
                        type="button"
                        disabled={idx === 0}
                        aria-label={t('audioMixer.dsp.moveUp')}
                        onClick={() => reorderProcessor(kind, 'up')}
                        className="flex h-4 w-4 items-center justify-center rounded text-muted-foreground hover:bg-muted disabled:opacity-30"
                      >
                        <ArrowUp className="h-2.5 w-2.5" />
                      </button>
                      <button
                        type="button"
                        disabled={idx === dsp.order.length - 1}
                        aria-label={t('audioMixer.dsp.moveDown')}
                        onClick={() => reorderProcessor(kind, 'down')}
                        className="flex h-4 w-4 items-center justify-center rounded text-muted-foreground hover:bg-muted disabled:opacity-30"
                      >
                        <ArrowDown className="h-2.5 w-2.5" />
                      </button>
                      <Switch
                        checked={enabled}
                        onCheckedChange={(checked) => toggleProcessor(kind, checked)}
                        aria-label={t('audioMixer.dsp.toggleModule', {
                          module: t(`audioMixer.dsp.modules.${kind}`),
                        })}
                        className="scale-75"
                      />
                    </div>
                    {isOpen && (
                      <div className="border-t border-border/40 px-2 py-2">
                        {kind === 'voiceIsolation' && (
                          <VoiceIsolationControls
                            config={dsp.voiceIsolation}
                            edit={edit('voiceIsolation', 'UPDATE_VOICE_ISOLATION')}
                          />
                        )}
                        {kind === 'parametricEq' && (
                          <ParametricEqControls
                            config={dsp.parametricEq}
                            edit={edit('parametricEq', 'UPDATE_PARAMETRIC_EQ')}
                          />
                        )}
                        {kind === 'compressor' && (
                          <CompressorControls
                            stripId={stripId}
                            config={dsp.compressor}
                            sidechainOptions={sidechainOptions}
                            edit={edit('compressor', 'UPDATE_COMPRESSOR')}
                          />
                        )}
                        {kind === 'limiter' && (
                          <LimiterControls
                            config={dsp.limiter}
                            edit={edit('limiter', 'UPDATE_LIMITER')}
                          />
                        )}
                        {kind === 'noiseGate' && (
                          <NoiseGateControls
                            config={dsp.noiseGate}
                            edit={edit('noiseGate', 'UPDATE_NOISE_GATE')}
                          />
                        )}
                        {kind === 'deEsser' && (
                          <DeEsserControls
                            config={dsp.deEsser}
                            edit={edit('deEsser', 'UPDATE_DE_ESSER')}
                          />
                        )}
                        {kind === 'loudnessNormalizer' && (
                          <LoudnessNormalizerControls
                            config={dsp.loudnessNormalizer}
                            edit={edit('loudnessNormalizer', 'UPDATE_LOUDNESS_NORMALIZER')}
                            onNormalize={applyLoudnessNormalize}
                          />
                        )}
                      </div>
                    )}
                  </div>
                )
              })}
            </div>
          </div>
        </PopoverContent>
      </Popover>

      <div
        className="flex flex-col gap-0.5 rounded-sm bg-muted/25 px-1 py-0.5"
        data-strip-voice-isolation={stripId}
      >
        <MixerParamSlider
          compact
          label={t('audioMixer.dsp.voiceIsoShort')}
          ariaLabel={t('audioMixer.dsp.voiceIsolation.stripKnob', { name: stripName })}
          min={0}
          max={100}
          step={1}
          value={viPercent}
          format={(pct) => `${pct}%`}
          edit={(pct) => edit('voiceIsolation', 'SET_VOICE_ISOLATION')({ enabled: pct > 0, amount: pct / 100 })}
        />
      </div>

      {(dsp.compressor.enabled || dsp.limiter.enabled) && !dsp.bypass && (
        <GainReductionMeter stripId={stripId} compact />
      )}
    </div>
  )
})
