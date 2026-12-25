import { memo, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { MoreHorizontal, Plus, X } from 'lucide-react'
import type { AudioBus } from '@/types/audio'
import { cn } from '@/shared/ui/cn'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Slider } from '@/components/ui/slider'
import { clearAutomationLane, runMixerCommand } from '../mixer-commands'
import {
  clamp,
  dbToFaderFraction,
  faderFractionToDb,
  formatDb,
  FADER_MAX_DB,
  FADER_MIN_DB,
  outputChoices,
  SEND_MAX_DB,
  SEND_MIN_DB,
  sendChoices,
  type AutomationMode,
  type MixerSendView,
  type MixerStripView,
} from '../model/mixer-model'
import { useMixerStore } from '../stores/mixer-store'
import { DspRackControl } from './dsp'
import {
  PluginInsertRack,
  type AudioPluginSlotView,
  type ScannedAudioPlugin,
} from './plugins'
import { LaneSlider } from './lane-slider'
import { LoudnessReadout, type LoudnessField } from './loudness-readout'
import { PeakMeter } from './peak-meter'

const MASTER_VALUE = '__master__'
const panToFraction = (pan: number) => (clamp(pan, -1, 1) + 1) / 2
const fractionToPan = (fraction: number) => Math.round((fraction * 2 - 1) * 100) / 100

interface MixerStripProps {
  strip: MixerStripView
  buses: readonly AudioBus[]
  allStrips: readonly { id: string; name: string }[]
  playing: boolean
  fps: number
  busSoloActive?: boolean
  busSoloDisabled?: boolean
  onToggleBusSolo?: (busId: string) => void
  pluginSlots?: readonly AudioPluginSlotView[]
  pluginCatalog?: readonly ScannedAudioPlugin[]
  compensatedLatencySamples?: number
  onAddPlugin?: (stripId: string, plugin: ScannedAudioPlugin) => void
  onRemovePlugin?: (stripId: string, slotId: string) => void
  onTogglePluginBypass?: (stripId: string, slotId: string, bypassed: boolean) => void
  onReorderPlugins?: (stripId: string, order: string[]) => void
  onChangePluginParam?: (stripId: string, slotId: string, paramId: number, value: number) => void
  onTogglePluginGui?: (stripId: string, slot: AudioPluginSlotView) => void
  onReloadPluginSlot?: (stripId: string, slotId: string) => void
  onOpenPluginScanner?: () => void
}

export const MixerStrip = memo(function MixerStrip({
  strip,
  buses,
  allStrips,
  playing,
  fps,
  busSoloActive = false,
  busSoloDisabled = false,
  onToggleBusSolo,
  pluginSlots = [],
  pluginCatalog = [],
  compensatedLatencySamples,
  onAddPlugin,
  onRemovePlugin,
  onTogglePluginBypass,
  onReorderPlugins,
  onChangePluginParam,
  onTogglePluginGui,
  onReloadPluginSlot,
  onOpenPluginScanner,
}: MixerStripProps) {
  const { t } = useTranslation()
  const automationMode = useMixerStore((s) => s.automationModes[strip.id] ?? 'read')
  const laneVisible = useMixerStore((s) => !!s.visibleLanes[strip.id])
  const faderReadoutRef = useRef<HTMLDivElement | null>(null)
  const panReadoutRef = useRef<HTMLDivElement | null>(null)
  const [renaming, setRenaming] = useState(false)
  const isBus = strip.kind === 'bus'
  const busName = (id: string) => buses.find((bus) => bus.id === id)?.name ?? id

  const formatPan = (pan: number) => {
    const amount = Math.round(Math.abs(pan) * 100)
    if (amount === 0) return t('audioMixer.panCentre')
    return pan < 0 ? t('audioMixer.panLeft', { amount }) : t('audioMixer.panRight', { amount })
  }

  const loudnessFields = useMemo<LoudnessField[]>(
    () => [
      {
        key: 'momentary',
        label: t('audioMixer.loudness.momentary'),
        title: t('audioMixer.loudness.momentaryTitle'),
        unit: 'LUFS',
        read: (telemetry) => telemetry.strips.find((s) => s.id === strip.id)?.momentary,
      },
      {
        key: 'shortTerm',
        label: t('audioMixer.loudness.shortTerm'),
        title: t('audioMixer.loudness.shortTermTitle'),
        unit: 'LUFS',
        read: (telemetry) => telemetry.strips.find((s) => s.id === strip.id)?.shortTerm,
      },
    ],
    [strip.id, t],
  )

  const outputs = outputChoices(strip, buses)
  const sendTargets = sendChoices(strip, buses)
  const sidechainOptions = useMemo(
    () => allStrips.filter((s) => s.id !== strip.id),
    [allStrips, strip.id],
  )

  const setOutput = (value: string) => {
    const output = value === MASTER_VALUE ? null : value
    if (output === strip.outputBusId) return
    void runMixerCommand(
      { op: 'updateMixerStrip', strip_id: strip.id, output_bus_id: output },
      'SET_MIXER_OUTPUT',
    )
  }

  const toggle = (field: 'muted' | 'solo') =>
    void runMixerCommand(
      field === 'muted'
        ? { op: 'updateMixerStrip', strip_id: strip.id, muted: !strip.muted }
        : { op: 'updateMixerStrip', strip_id: strip.id, solo: !strip.solo },
      field === 'muted' ? 'SET_MIXER_MUTE' : 'SET_MIXER_SOLO',
    )

  const setMode = (mode: AutomationMode) => useMixerStore.getState().setAutomationMode(strip.id, mode)

  const rename = (name: string) => {
    setRenaming(false)
    const next = name.trim()
    if (!next || next === strip.name) return
    void runMixerCommand({ op: 'updateMixerStrip', strip_id: strip.id, name: next }, 'RENAME_AUDIO_BUS')
  }

  const lockedHint = (lane: 'volume' | 'pan') =>
    lane === 'volume' ? t('audioMixer.automation.volumeLocked') : t('audioMixer.automation.panLocked')

  const hasAnyLane = strip.hasVolumeLane || strip.hasPanLane
  const hasMenu = isBus || hasAnyLane

  return (
    <div
      className="flex h-full w-[96px] min-w-[96px] shrink-0 border-r border-border/50"
      data-mixer-strip={strip.id}
      data-mixer-strip-kind={strip.kind}
    >
      <div className="w-[3px] shrink-0" style={{ backgroundColor: strip.color ?? (isBus ? '#b8ad8e' : 'var(--border)') }} />
      <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-1 overflow-y-auto px-1 py-1 text-[10px]">
        <div className="flex h-5 items-center gap-0.5">
          {renaming ? (
            <input
              autoFocus
              defaultValue={strip.name}
              aria-label={t('audioMixer.busName')}
              className="h-5 min-w-0 flex-1 rounded-sm border border-input bg-background px-1 text-[10px]"
              onBlur={(e) => rename(e.currentTarget.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') rename(e.currentTarget.value)
                if (e.key === 'Escape') setRenaming(false)
              }}
            />
          ) : (
            <span
              className="min-w-0 flex-1 truncate font-mono uppercase tracking-wide text-muted-foreground"
              title={strip.name}
              onDoubleClick={isBus ? () => setRenaming(true) : undefined}
            >
              {strip.name}
            </span>
          )}
          {hasMenu && (
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <button
                  type="button"
                  className="flex h-4 w-4 shrink-0 items-center justify-center rounded text-muted-foreground hover:bg-muted/60 hover:text-foreground"
                  aria-label={t('audioMixer.stripMenu', { name: strip.name })}
                >
                  <MoreHorizontal className="h-3 w-3" />
                </button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="start" className="min-w-[200px]">
                {strip.kind === 'track' && hasAnyLane && (
                  <DropdownMenuItem onClick={() => useMixerStore.getState().toggleLane(strip.id)}>
                    {laneVisible ? t('audioMixer.automation.hideLane') : t('audioMixer.automation.showLane')}
                  </DropdownMenuItem>
                )}
                {strip.hasVolumeLane && (
                  <DropdownMenuItem onClick={() => clearAutomationLane(strip.id, 'volume')}>
                    {t('audioMixer.automation.clearVolume')}
                  </DropdownMenuItem>
                )}
                {strip.hasPanLane && (
                  <DropdownMenuItem onClick={() => clearAutomationLane(strip.id, 'pan')}>
                    {t('audioMixer.automation.clearPan')}
                  </DropdownMenuItem>
                )}
                {isBus && (
                  <>
                    {hasAnyLane && <DropdownMenuSeparator />}
                    <DropdownMenuItem onClick={() => setRenaming(true)}>
                      {t('audioMixer.renameBus')}
                    </DropdownMenuItem>
                    <DropdownMenuItem
                      className="text-destructive focus:text-destructive"
                      onClick={() =>
                        void runMixerCommand({ op: 'removeAudioBus', id: strip.id }, 'REMOVE_AUDIO_BUS')
                      }
                    >
                      {t('audioMixer.removeBus')}
                    </DropdownMenuItem>
                  </>
                )}
              </DropdownMenuContent>
            </DropdownMenu>
          )}
        </div>

        <Select value={strip.outputBusId ?? MASTER_VALUE} onValueChange={setOutput}>
          <SelectTrigger
            className="h-5 rounded-sm px-1 text-[10px] [&>svg]:h-3 [&>svg]:w-3"
            aria-label={t('audioMixer.output', { name: strip.name })}
            data-tooltip={t('audioMixer.output', { name: strip.name })}
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value={MASTER_VALUE} className="text-xs">
              {t('audioMixer.master')}
            </SelectItem>
            {outputs.map((bus) => (
              <SelectItem key={bus.id} value={bus.id} className="text-xs">
                {bus.name ?? bus.id}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>

        <div className="flex flex-col gap-0.5" aria-label={t('audioMixer.sends')}>
          {strip.sends.map((send) => (
            <SendRow key={send.busId} stripId={strip.id} send={send} busName={busName(send.busId)} />
          ))}
          {sendTargets.length > 0 && (
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <button
                  type="button"
                  className="flex h-4 items-center justify-center gap-0.5 rounded-sm border border-dashed border-border/70 text-muted-foreground hover:border-border hover:text-foreground"
                >
                  <Plus className="h-2.5 w-2.5" />
                  {t('audioMixer.addSend')}
                </button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="start">
                {sendTargets.map((bus) => (
                  <DropdownMenuItem
                    key={bus.id}
                    onClick={() =>
                      void runMixerCommand(
                        { op: 'setAudioSend', strip_id: strip.id, bus_id: bus.id },
                        'ADD_AUDIO_SEND',
                      )
                    }
                  >
                    {bus.name ?? bus.id}
                  </DropdownMenuItem>
                ))}
              </DropdownMenuContent>
            </DropdownMenu>
          )}
        </div>

        <DspRackControl
          stripId={strip.id}
          stripName={strip.name}
          dsp={strip.dsp}
          sidechainOptions={sidechainOptions}
        />

        {onAddPlugin &&
          onRemovePlugin &&
          onTogglePluginBypass &&
          onReorderPlugins &&
          onChangePluginParam &&
          onTogglePluginGui &&
          onReloadPluginSlot &&
          onOpenPluginScanner && (
            <PluginInsertRack
              stripId={strip.id}
              stripName={strip.name}
              slots={pluginSlots}
              catalog={pluginCatalog}
              compensatedBusLatencySamples={compensatedLatencySamples}
              onAddPlugin={onAddPlugin}
              onRemovePlugin={onRemovePlugin}
              onToggleBypass={onTogglePluginBypass}
              onReorderPlugins={onReorderPlugins}
              onChangeParam={onChangePluginParam}
              onToggleGui={onTogglePluginGui}
              onReloadSlot={onReloadPluginSlot}
              onOpenScanner={onOpenPluginScanner}
            />
          )}

        <div className="grid grid-cols-2 gap-0.5" role="group" aria-label={t('audioMixer.automation.mode')}>
          {(['read', 'touch'] as const).map((mode) => (
            <button
              key={mode}
              type="button"
              aria-pressed={automationMode === mode}
              data-tooltip={t(`audioMixer.automation.${mode}Hint`)}
              onClick={() => setMode(mode)}
              className={cn(
                'h-4 rounded-sm text-[9px] font-semibold uppercase tracking-wide transition-colors',
                automationMode === mode
                  ? mode === 'touch'
                    ? 'bg-red-600/80 text-white'
                    : 'bg-emerald-600/70 text-white'
                  : 'bg-muted/40 text-muted-foreground hover:bg-muted/70',
              )}
            >
              {t(`audioMixer.automation.${mode}`)}
            </button>
          ))}
        </div>

        <div className="flex flex-col gap-0.5">
          <LaneSlider
            stripId={strip.id}
            lane="pan"
            orientation="horizontal"
            committed={strip.pan}
            hasLane={strip.hasPanLane}
            automationMode={automationMode}
            playing={playing}
            fps={fps}
            min={-1}
            max={1}
            step={0.05}
            resetValue={0}
            toFraction={panToFraction}
            fromFraction={fractionToPan}
            formatValue={formatPan}
            label={t('audioMixer.pan', { name: strip.name })}
            lockedHint={lockedHint('pan')}
            readoutRef={panReadoutRef}
          />
          <div ref={panReadoutRef} className="h-3 text-center font-mono tabular-nums text-[9px] text-muted-foreground" />
        </div>

        <div className="flex justify-center gap-1">
          <button
            type="button"
            aria-pressed={strip.muted}
            aria-label={t('audioMixer.mute', { name: strip.name })}
            data-tooltip={t('audioMixer.mute', { name: strip.name })}
            onClick={() => toggle('muted')}
            className={cn(
              'h-4 w-5 rounded-sm text-[9px] font-bold',
              strip.muted ? 'bg-red-600 text-white' : 'bg-muted/40 text-muted-foreground hover:bg-muted/70',
            )}
          >
            M
          </button>
          <button
            type="button"
            aria-pressed={isBus ? busSoloActive : strip.solo}
            aria-label={t('audioMixer.solo', { name: strip.name })}
            data-tooltip={
              isBus && busSoloDisabled
                ? t('audioMixer.busSoloEmpty')
                : t('audioMixer.solo', { name: strip.name })
            }
            data-testid={`mixer-strip-solo-${strip.id}`}
            disabled={isBus && busSoloDisabled}
            onClick={() => (isBus ? onToggleBusSolo?.(strip.id) : toggle('solo'))}
            className={cn(
              'h-4 w-5 rounded-sm text-[9px] font-bold disabled:cursor-not-allowed disabled:opacity-35',
              (isBus ? busSoloActive : strip.solo)
                ? 'bg-amber-500 text-black'
                : 'bg-muted/40 text-muted-foreground hover:bg-muted/70',
            )}
          >
            S
          </button>
        </div>

        <div className="flex min-h-[64px] flex-1 items-stretch justify-center gap-1.5">
          <PeakMeter stripId={strip.id} />
          <LaneSlider
            stripId={strip.id}
            lane="volume"
            orientation="vertical"
            committed={strip.volumeDb}
            hasLane={strip.hasVolumeLane}
            automationMode={automationMode}
            playing={playing}
            fps={fps}
            min={FADER_MIN_DB}
            max={FADER_MAX_DB}
            step={0.5}
            resetValue={0}
            toFraction={dbToFaderFraction}
            fromFraction={faderFractionToDb}
            formatValue={formatDb}
            label={t('audioMixer.fader', { name: strip.name })}
            lockedHint={lockedHint('volume')}
            readoutRef={faderReadoutRef}
          />
        </div>

        <div ref={faderReadoutRef} className="h-3.5 text-center font-mono tabular-nums text-[10px] text-foreground/80" />
        <LoudnessReadout fields={loudnessFields} className="flex flex-col text-[9px]" />
      </div>
    </div>
  )
})

const SendRow = memo(function SendRow({
  stripId,
  send,
  busName,
}: {
  stripId: string
  send: MixerSendView
  busName: string
}) {
  const { t } = useTranslation()
  const [level, setLevel] = useState<number | null>(null)
  const shown = level ?? send.levelDb

  return (
    <div className="flex flex-col gap-0.5 rounded-sm bg-muted/25 px-0.5 py-0.5" data-mixer-send={send.busId}>
      <div className="flex items-center gap-0.5">
        <span className="min-w-0 flex-1 truncate" title={busName}>
          {busName}
        </span>
        <button
          type="button"
          aria-pressed={send.preFader}
          data-tooltip={send.preFader ? t('audioMixer.preFaderHint') : t('audioMixer.postFaderHint')}
          onClick={() =>
            void runMixerCommand(
              { op: 'setAudioSend', strip_id: stripId, bus_id: send.busId, pre_fader: !send.preFader },
              'SET_AUDIO_SEND',
            )
          }
          className={cn(
            'h-3.5 rounded-sm px-0.5 text-[8px] font-semibold uppercase',
            send.preFader ? 'bg-sky-600/70 text-white' : 'bg-muted/60 text-muted-foreground',
          )}
        >
          {send.preFader ? t('audioMixer.preFader') : t('audioMixer.postFader')}
        </button>
        <button
          type="button"
          aria-label={t('audioMixer.removeSend', { bus: busName })}
          data-tooltip={t('audioMixer.removeSend', { bus: busName })}
          onClick={() =>
            void runMixerCommand(
              { op: 'removeAudioSend', strip_id: stripId, bus_id: send.busId },
              'REMOVE_AUDIO_SEND',
            )
          }
          className="flex h-3.5 w-3.5 items-center justify-center rounded-sm text-muted-foreground hover:bg-muted/70 hover:text-foreground"
        >
          <X className="h-2.5 w-2.5" />
        </button>
      </div>
      <div className="flex items-center gap-0.5">
        <Slider
          className="flex-1 [&_[role=slider]]:h-2.5 [&_[role=slider]]:w-2.5"
          min={SEND_MIN_DB}
          max={SEND_MAX_DB}
          step={0.5}
          value={[shown]}
          aria-label={t('audioMixer.sendLevel', { bus: busName })}
          onValueChange={([value]) => setLevel(value ?? null)}
          onValueCommit={([value]) => {
            if (value === undefined || value === send.levelDb) {
              setLevel(null)
              return
            }
            void runMixerCommand(
              { op: 'setAudioSend', strip_id: stripId, bus_id: send.busId, level_db: value },
              'SET_AUDIO_SEND',
            ).finally(() => setLevel(null))
          }}
        />
        <span className="w-7 text-right font-mono text-[8px] tabular-nums">{formatDb(shown)}</span>
      </div>
    </div>
  )
})
