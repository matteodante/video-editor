import { memo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ArrowDown, ArrowUp, ChevronDown, ChevronRight, Power, RotateCcw, Sliders } from 'lucide-react'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { ScrollArea } from '@/components/ui/scroll-area'
import { Slider } from '@/components/ui/slider'
import { Switch } from '@/components/ui/switch'
import { cn } from '@/shared/ui/cn'
import { latestMixerTelemetry } from '../../hooks/mixer-telemetry'
import { runDspCommand } from '../../mixer-commands'
import {
  countActiveDspProcessors,
  createDefaultChannelStripDsp,
  isProcessorEnabled,
  moveProcessorInOrder,
  type ChannelStripDsp,
  type ChannelStripDspPatch,
  type DspProcessorKind,
} from '../../model/dsp-model'
import {
  CompressorControls,
  DeEsserControls,
  LimiterControls,
  LoudnessNormalizerControls,
  NoiseGateControls,
  ParametricEqControls,
  VoiceIsolationControls,
} from './dsp-processor-sections'
import { GainReductionMeter } from './gain-reduction-meter'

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
  const [viDraft, setViDraft] = useState<number | null>(null)
  const activeCount = countActiveDspProcessors(dsp)
  const viPercent = viDraft ?? Math.round(dsp.voiceIsolation.amount * 100)

  const patchDsp = (patch: ChannelStripDspPatch, label: string) => {
    void runDspCommand({ op: 'updateStripDsp', strip_id: stripId, patch }, label)
  }

  const toggleMasterBypass = () => {
    void runDspCommand(
      { op: 'bypassStripDsp', strip_id: stripId, bypass: !dsp.bypass },
      'TOGGLE_STRIP_DSP_BYPASS',
    )
  }

  const toggleProcessor = (kind: DspProcessorKind, enabled: boolean) => {
    void runDspCommand(
      { op: 'bypassStripDsp', strip_id: stripId, bypass: !enabled, processor: kind },
      'TOGGLE_DSP_PROCESSOR',
    )
  }

  const reorderProcessor = (kind: DspProcessorKind, direction: 'up' | 'down') => {
    const order = moveProcessorInOrder(dsp.order, kind, direction)
    void runDspCommand({ op: 'reorderStripDsp', strip_id: stripId, order }, 'REORDER_STRIP_DSP')
  }

  const resetRack = () => {
    void runDspCommand(
      { op: 'setStripDsp', strip_id: stripId, dsp: createDefaultChannelStripDsp() },
      'RESET_STRIP_DSP',
    )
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
      patchDsp(
        {
          loudnessNormalizer: {
            ...dsp.loudnessNormalizer,
            enabled: true,
            targetLufs,
            truePeakLimitDbtp,
          },
        },
        'UPDATE_LOUDNESS_NORMALIZER',
      )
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
          className="w-[330px] p-2 text-xs"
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

          <ScrollArea className="max-h-[420px] pr-2">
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
                        onCheckedChange={(checked) => {
                          if (kind === 'voiceIsolation' && checked && dsp.voiceIsolation.amount === 0) {
                            patchDsp(
                              { voiceIsolation: { enabled: true, amount: 0.65 } },
                              'ENABLE_VOICE_ISOLATION',
                            )
                          } else {
                            toggleProcessor(kind, checked)
                          }
                        }}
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
                            onChange={(voiceIsolation) =>
                              patchDsp({ voiceIsolation }, 'UPDATE_VOICE_ISOLATION')
                            }
                          />
                        )}
                        {kind === 'parametricEq' && (
                          <ParametricEqControls
                            config={dsp.parametricEq}
                            onChange={(parametricEq) =>
                              patchDsp({ parametricEq }, 'UPDATE_PARAMETRIC_EQ')
                            }
                          />
                        )}
                        {kind === 'compressor' && (
                          <CompressorControls
                            stripId={stripId}
                            config={dsp.compressor}
                            sidechainOptions={sidechainOptions}
                            onChange={(compressor) => patchDsp({ compressor }, 'UPDATE_COMPRESSOR')}
                          />
                        )}
                        {kind === 'limiter' && (
                          <LimiterControls
                            config={dsp.limiter}
                            onChange={(limiter) => patchDsp({ limiter }, 'UPDATE_LIMITER')}
                          />
                        )}
                        {kind === 'noiseGate' && (
                          <NoiseGateControls
                            config={dsp.noiseGate}
                            onChange={(noiseGate) => patchDsp({ noiseGate }, 'UPDATE_NOISE_GATE')}
                          />
                        )}
                        {kind === 'deEsser' && (
                          <DeEsserControls
                            config={dsp.deEsser}
                            onChange={(deEsser) => patchDsp({ deEsser }, 'UPDATE_DE_ESSER')}
                          />
                        )}
                        {kind === 'loudnessNormalizer' && (
                          <LoudnessNormalizerControls
                            config={dsp.loudnessNormalizer}
                            onChange={(loudnessNormalizer) =>
                              patchDsp({ loudnessNormalizer }, 'UPDATE_LOUDNESS_NORMALIZER')
                            }
                            onNormalize={applyLoudnessNormalize}
                          />
                        )}
                      </div>
                    )}
                  </div>
                )
              })}
            </div>
          </ScrollArea>
        </PopoverContent>
      </Popover>

      <div
        className="flex flex-col gap-0.5 rounded-sm bg-muted/25 px-1 py-0.5"
        data-strip-voice-isolation={stripId}
      >
        <div className="flex items-center justify-between text-[8px]">
          <span className="truncate text-muted-foreground">{t('audioMixer.dsp.voiceIsoShort')}</span>
          <span className="font-mono tabular-nums text-foreground/80">{viPercent}%</span>
        </div>
        <Slider
          className="[&_[role=slider]]:h-2 [&_[role=slider]]:w-2"
          min={0}
          max={100}
          step={1}
          value={[viPercent]}
          aria-label={t('audioMixer.dsp.voiceIsolation.stripKnob', { name: stripName })}
          onValueChange={([pct]) => setViDraft(pct ?? null)}
          onValueCommit={([pct]) => {
            setViDraft(null)
            if (pct === undefined) return
            patchDsp(
              { voiceIsolation: { enabled: pct > 0, amount: pct / 100 } },
              'SET_VOICE_ISOLATION',
            )
          }}
        />
      </div>

      {(dsp.compressor.enabled || dsp.limiter.enabled) && !dsp.bypass && (
        <GainReductionMeter stripId={stripId} compact />
      )}
    </div>
  )
})
