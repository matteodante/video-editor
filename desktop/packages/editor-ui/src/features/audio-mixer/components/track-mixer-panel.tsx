import { memo, useCallback, useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Plug, Plus } from 'lucide-react'
import type { AudioPluginDescriptor, AudioPluginScanReport } from '@editor/host-bridge'
import { FloatingPanel } from '@/components/ui/floating-panel'
import { getHostBridge } from '@/studio/desktop/bridge'
import { usePlaybackStore } from '@/shared/state/playback'
import type { MediaMetadata } from '@/types/storage'
import { useMediaLibraryStore } from '../deps/media-library'
import {
  useCompositionNavigationStore,
  useCompositionsStore,
  useItemsStore,
  useTimelineSettingsStore,
} from '../deps/timeline'
import { useMixerTelemetryFeed } from '../hooks/mixer-telemetry'
import { runMixerCommand } from '../mixer-commands'
import { buildMixerStrips, generateBusId, isAudioCapableTrack } from '../model/mixer-model'
import { useMixerStore } from '../stores/mixer-store'
import { LoudnessReadout, type LoudnessField } from './loudness-readout'
import { MixerStrip } from './mixer-strip'
import { PeakMeter } from './peak-meter'
import {
  PluginCrashBanner,
  PluginScannerDialog,
  buildAddAudioPluginCommand,
  buildBypassAudioPluginCommand,
  buildRemoveAudioPluginCommand,
  buildReorderAudioPluginsCommand,
  buildSetAudioPluginParamCommand,
  dispatchAudioPluginCommand,
  type AudioPluginCrashEvent,
  type AudioPluginFormat,
  type AudioPluginSlotView,
  type PluginScanSummary,
  type ScannedAudioPlugin,
} from './plugins'

const PANEL_BOUNDS = { x: -1, y: -1, width: 760, height: 560 }
const PANEL_STORAGE_KEY = 'editor:trackMixerBounds'
const DEFAULT_PLUGIN_FORMATS: readonly AudioPluginFormat[] = ['clap', 'vst3', 'audioUnit']

function normalizeAudioPluginFormat(raw: string): AudioPluginFormat {
  const lower = raw.toLowerCase()
  if (lower === 'vst3') return 'vst3'
  if (lower === 'audiounit' || lower === 'au') return 'audioUnit'
  if (lower === 'builtintest' || lower === 'builtin') return 'builtinTest'
  return 'clap'
}

function mapHostDescriptor(desc: AudioPluginDescriptor): ScannedAudioPlugin {
  return {
    id: desc.id,
    name: desc.name,
    vendor: desc.vendor,
    version: desc.version,
    format: normalizeAudioPluginFormat(desc.format),
    path: desc.path,
    category: desc.category,
    hasGui: desc.hasGui,
    initialLatencySamples: desc.initialLatencySamples,
    parameters: desc.parameters.map((p) => ({
      id: p.id,
      name: p.name,
      min: p.min,
      max: p.max,
      defaultValue: p.defaultValue,
      unit: p.unit,
      automatable: p.automatable,
    })),
  }
}

function mapHostScanReport(report: AudioPluginScanReport): PluginScanSummary {
  return {
    plugins: report.plugins.map(mapHostDescriptor),
    scannedPaths: report.scannedPaths,
    failedPaths: report.failedPaths,
    elapsedMs: report.elapsedMs,
  }
}

/** Whether a media file carries sound; unknown media counts as sound so its strip is not hidden. */
export function mediaHasAudio(media: MediaMetadata | undefined): boolean {
  return (
    !media ||
    media.mimeType.startsWith('audio/') ||
    !!media.audioCodec ||
    (media.audioChannels ?? 0) > 0
  )
}

export const TrackMixerPanel = memo(function TrackMixerPanel() {
  const { t } = useTranslation()
  const tracks = useItemsStore((s) => s.tracks)
  const itemsByTrackId = useItemsStore((s) => s.itemsByTrackId)
  const mediaById = useMediaLibraryStore((s) => s.mediaById)
  const buses = useMixerStore((s) => s.buses)
  const signalOrder = useMixerStore((s) => s.signalOrder)
  const playing = usePlaybackStore((s) => s.isPlaying)
  const fps = useTimelineSettingsStore((s) => s.fps)
  const onMainTimeline = useCompositionNavigationStore((s) => s.activeCompositionId === null)

  const [scannerOpen, setScannerOpen] = useState(false)
  const [scanning, setScanning] = useState(false)
  const [customDirs, setCustomDirs] = useState<string[]>([])
  const [enabledFormats, setEnabledFormats] = useState<AudioPluginFormat[]>([...DEFAULT_PLUGIN_FORMATS])
  const [scanSummary, setScanSummary] = useState<PluginScanSummary | null>(null)
  const [slotsByStrip, setSlotsByStrip] = useState<Record<string, AudioPluginSlotView[]>>({})
  const [crashEvents, setCrashEvents] = useState<AudioPluginCrashEvent[]>([])
  const [pdcByStrip, setPdcByStrip] = useState<Record<string, number>>({})

  useMixerTelemetryFeed(playing && onMainTimeline)

  useEffect(() => {
    const bridge = getHostBridge()?.audioPlugins
    if (!bridge) return
    let active = true
    void bridge
      .defaultSearchPaths()
      .then((paths) => {
        if (active && paths.length > 0) {
          setCustomDirs((prev) => (prev.length === 0 ? [...paths] : prev))
        }
      })
      .catch(() => {})
    const unsubClosed = bridge.onWindowClosed?.(({ stripId, slotId }) => {
      setSlotsByStrip((prev) => {
        const current = prev[stripId]
        if (!current) return prev
        return {
          ...prev,
          [stripId]: current.map((slot) => (slot.id === slotId ? { ...slot, guiOpen: false } : slot)),
        }
      })
    })
    return () => {
      active = false
      unsubClosed?.()
    }
  }, [])

  const strips = useMemo(
    () =>
      buildMixerStrips({
        tracks,
        buses,
        // The engine's strip order while it plays; store order when idle.
        signalOrder: playing ? signalOrder : undefined,
        isAudioCapable: (track) =>
          isAudioCapableTrack(track, itemsByTrackId[track.id] ?? [], (id) => mediaHasAudio(mediaById[id])),
      }),
    [buses, itemsByTrackId, mediaById, playing, signalOrder, tracks],
  )

  useEffect(() => {
    const bridge = getHostBridge()?.audioPlugins
    if (!bridge || strips.length === 0) return
    const hasAnySlot = strips.some((s) => (slotsByStrip[s.id]?.length ?? 0) > 0)
    if (!hasAnySlot) {
      setPdcByStrip({})
      return
    }
    const indexById = new Map(strips.map((s, idx) => [s.id, idx]))
    const pdcInputs = strips.map((strip) => {
      const stripSlots = slotsByStrip[strip.id] ?? []
      const insertLatencySamples = stripSlots.reduce(
        (sum, slot) => (slot.bypassed ? sum : sum + Math.max(0, slot.reportedLatencySamples)),
        0,
      )
      return {
        insertLatencySamples,
        output: strip.outputBusId ? (indexById.get(strip.outputBusId) ?? null) : null,
        sendTargets: strip.sends
          .map((send) => indexById.get(send.busId))
          .filter((idx): idx is number => idx !== undefined),
      }
    })
    let active = true
    void bridge
      .computePdc(pdcInputs)
      .then((plan) => {
        if (!active) return
        const next: Record<string, number> = {}
        strips.forEach((strip, idx) => {
          const stripPlan = plan.strips[idx]
          if (stripPlan) {
            next[strip.id] = stripPlan.outputLatencySamples
          }
        })
        setPdcByStrip(next)
      })
      .catch(() => {})
    return () => {
      active = false
    }
  }, [slotsByStrip, strips])

  const stripOptions = useMemo(
    () => strips.map((s) => ({ id: s.id, name: s.name })),
    [strips],
  )

  const handleScanPlugins = useCallback(async () => {
    const bridge = getHostBridge()?.audioPlugins
    if (!bridge) {
      setScanSummary({ plugins: [], scannedPaths: customDirs, failedPaths: [], elapsedMs: 0 })
      return
    }
    setScanning(true)
    try {
      const report = await bridge.scan({
        extraDirs: customDirs,
        includeDefaults: true,
        outOfProcess: true,
      })
      setScanSummary(mapHostScanReport(report))
    } catch {
      setScanSummary({ plugins: [], scannedPaths: customDirs, failedPaths: customDirs, elapsedMs: 0 })
    } finally {
      setScanning(false)
    }
  }, [customDirs])

  const handleAddPlugin = useCallback(
    (stripId: string, plugin: ScannedAudioPlugin) => {
      const existing = slotsByStrip[stripId] ?? []
      const cmd = buildAddAudioPluginCommand(stripId, plugin, existing)
      const nextSlot: AudioPluginSlotView = {
        id: cmd.slot.id,
        pluginId: plugin.id,
        name: plugin.name,
        format: plugin.format,
        path: plugin.path,
        bypassed: false,
        reportedLatencySamples: plugin.initialLatencySamples,
        guiOpen: false,
        parameters: cmd.slot.parameters,
        paramDescriptors: plugin.parameters,
      }
      setSlotsByStrip((prev) => ({
        ...prev,
        [stripId]: [...(prev[stripId] ?? []), nextSlot],
      }))
      void dispatchAudioPluginCommand(cmd, 'ADD_AUDIO_PLUGIN')
    },
    [slotsByStrip],
  )

  const handleRemovePlugin = useCallback((stripId: string, slotId: string) => {
    setSlotsByStrip((prev) => ({
      ...prev,
      [stripId]: (prev[stripId] ?? []).filter((slot) => slot.id !== slotId),
    }))
    void getHostBridge()?.audioPlugins?.closeWindow(stripId, slotId).catch(() => {})
    void dispatchAudioPluginCommand(buildRemoveAudioPluginCommand(stripId, slotId), 'REMOVE_AUDIO_PLUGIN')
  }, [])

  const handleTogglePluginBypass = useCallback((stripId: string, slotId: string, bypassed: boolean) => {
    setSlotsByStrip((prev) => ({
      ...prev,
      [stripId]: (prev[stripId] ?? []).map((slot) =>
        slot.id === slotId ? { ...slot, bypassed } : slot,
      ),
    }))
    void dispatchAudioPluginCommand(
      buildBypassAudioPluginCommand(stripId, slotId, bypassed),
      'BYPASS_AUDIO_PLUGIN',
    )
  }, [])

  const handleReorderPlugins = useCallback((stripId: string, order: string[]) => {
    setSlotsByStrip((prev) => {
      const byId = new Map((prev[stripId] ?? []).map((slot) => [slot.id, slot]))
      const reordered = order
        .map((id) => byId.get(id))
        .filter((slot): slot is AudioPluginSlotView => slot !== undefined)
      return { ...prev, [stripId]: reordered }
    })
    void dispatchAudioPluginCommand(
      buildReorderAudioPluginsCommand(stripId, order),
      'REORDER_AUDIO_PLUGINS',
    )
  }, [])

  const handleChangePluginParam = useCallback(
    (stripId: string, slotId: string, paramId: number, value: number) => {
      setSlotsByStrip((prev) => ({
        ...prev,
        [stripId]: (prev[stripId] ?? []).map((slot) =>
          slot.id === slotId
            ? { ...slot, parameters: { ...slot.parameters, [paramId]: value } }
            : slot,
        ),
      }))
      void dispatchAudioPluginCommand(
        buildSetAudioPluginParamCommand(stripId, slotId, paramId, value),
        'SET_AUDIO_PLUGIN_PARAM',
      )
    },
    [],
  )

  const handleTogglePluginGui = useCallback((stripId: string, slot: AudioPluginSlotView) => {
    const bridge = getHostBridge()?.audioPlugins
    if (!bridge) return
    if (slot.guiOpen) {
      void bridge
        .closeWindow(stripId, slot.id)
        .then(() => {
          setSlotsByStrip((prev) => ({
            ...prev,
            [stripId]: (prev[stripId] ?? []).map((s) =>
              s.id === slot.id ? { ...s, guiOpen: false } : s,
            ),
          }))
        })
        .catch(() => {})
      return
    }
    void bridge
      .openWindow({
        stripId,
        slotId: slot.id,
        pluginId: slot.pluginId,
        pluginName: slot.name,
      })
      .then(() => {
        setSlotsByStrip((prev) => ({
          ...prev,
          [stripId]: (prev[stripId] ?? []).map((s) =>
            s.id === slot.id ? { ...s, guiOpen: true } : s,
          ),
        }))
      })
      .catch(() => {})
  }, [])

  const handleReloadPluginSlot = useCallback((stripId: string, slotId: string) => {
    setCrashEvents((prev) => prev.filter((ev) => !(ev.stripId === stripId && ev.slotId === slotId)))
    setSlotsByStrip((prev) => ({
      ...prev,
      [stripId]: (prev[stripId] ?? []).map((s) =>
        s.id === slotId ? { ...s, bypassed: false, runtimeState: { state: 'ready' as const } } : s,
      ),
    }))
    void dispatchAudioPluginCommand(
      buildBypassAudioPluginCommand(stripId, slotId, false),
      'RELOAD_AUDIO_PLUGIN',
    )
  }, [])

  const handleDismissCrash = useCallback((stripId: string, slotId: string) => {
    setCrashEvents((prev) => prev.filter((ev) => !(ev.stripId === stripId && ev.slotId === slotId)))
  }, [])

  const masterFields = useMemo<LoudnessField[]>(() => {
    const field = (
      key: 'momentary' | 'shortTerm' | 'integrated' | 'momentaryMax' | 'shortTermMax' | 'truePeak',
      unit: string,
      read: LoudnessField['read'],
    ): LoudnessField => ({
      key,
      unit,
      read,
      label: t(`audioMixer.loudness.${key}`),
      title: t(`audioMixer.loudness.${key}Title`),
    })
    return [
      field('momentary', 'LUFS', (x) => x.loudness.momentary),
      field('shortTerm', 'LUFS', (x) => x.loudness.shortTerm),
      field('integrated', 'LUFS', (x) => x.loudness.integrated),
      field('momentaryMax', 'LUFS', (x) => x.loudness.momentaryMax),
      field('shortTermMax', 'LUFS', (x) => x.loudness.shortTermMax),
      field('truePeak', 'dBTP', (x) => x.loudness.truePeakDb),
    ]
  }, [t])

  const addBus = () => {
    const taken = [
      ...tracks.map((track) => track.id),
      ...useCompositionsStore.getState().compositions.flatMap((c) => c.tracks.map((track) => track.id)),
      ...buses.map((bus) => bus.id),
    ]
    const { id, number } = generateBusId(taken)
    void runMixerCommand(
      { op: 'addAudioBus', id, name: t('audioMixer.busDefaultName', { number }) },
      'ADD_AUDIO_BUS',
    )
  }

  const headerControls = onMainTimeline ? (
    <div className="flex items-center gap-1">
      <button
        type="button"
        onClick={() => setScannerOpen(true)}
        data-testid="audio-mixer-plugin-scanner-trigger"
        className="flex h-5 items-center gap-1 rounded px-1.5 text-[11px] text-muted-foreground hover:bg-muted/50 hover:text-foreground"
      >
        <Plug className="h-3 w-3" />
        {t('audioPlugins.scanner.title')}
      </button>
      <button
        type="button"
        onClick={addBus}
        className="flex h-5 items-center gap-1 rounded px-1.5 text-[11px] text-muted-foreground hover:bg-muted/50 hover:text-foreground"
      >
        <Plus className="h-3 w-3" />
        {t('audioMixer.addBus')}
      </button>
    </div>
  ) : null

  return (
    <>
      <FloatingPanel
        title={t('audioMixer.title')}
        defaultBounds={PANEL_BOUNDS}
        minWidth={320}
        minHeight={420}
        storageKey={PANEL_STORAGE_KEY}
        headerExtra={headerControls}
        onClose={() => useMixerStore.getState().setPanelOpen(false)}
      >
        {onMainTimeline ? (
          <div className="flex h-full min-h-0 flex-col" data-track-mixer="true">
            {crashEvents.length > 0 && (
              <div className="shrink-0 p-2 pb-0">
                <PluginCrashBanner
                  events={crashEvents}
                  onReload={handleReloadPluginSlot}
                  onDismiss={handleDismissCrash}
                />
              </div>
            )}
            <div className="flex min-h-0 flex-1">
              <div className="flex min-w-0 flex-1 overflow-x-auto overflow-y-hidden">
                {strips.length > 0 ? (
                  strips.map((strip) => (
                    <MixerStrip
                      key={strip.id}
                      strip={strip}
                      buses={buses}
                      allStrips={stripOptions}
                      playing={playing}
                      fps={fps}
                      pluginSlots={slotsByStrip[strip.id] ?? []}
                      pluginCatalog={scanSummary?.plugins ?? []}
                      compensatedLatencySamples={pdcByStrip[strip.id]}
                      onAddPlugin={handleAddPlugin}
                      onRemovePlugin={handleRemovePlugin}
                      onTogglePluginBypass={handleTogglePluginBypass}
                      onReorderPlugins={handleReorderPlugins}
                      onChangePluginParam={handleChangePluginParam}
                      onTogglePluginGui={handleTogglePluginGui}
                      onReloadPluginSlot={handleReloadPluginSlot}
                      onOpenPluginScanner={() => setScannerOpen(true)}
                    />
                  ))
                ) : (
                  <p className="m-auto max-w-[260px] text-center text-xs text-muted-foreground">
                    {t('audioMixer.noStrips')}
                  </p>
                )}
              </div>
              <section
                className="flex w-[148px] shrink-0 flex-col gap-2 border-l border-border bg-black/20 p-2 text-[10px]"
                aria-label={t('audioMixer.master')}
                data-mixer-master="true"
              >
                <div className="font-mono uppercase tracking-[0.18em] text-muted-foreground">
                  {t('audioMixer.master')}
                </div>
                <div className="flex min-h-[120px] flex-1 justify-center">
                  <PeakMeter className="w-[22px]" />
                </div>
                <LoudnessReadout fields={masterFields} className="flex flex-col gap-0.5" />
                <p
                  className="text-[9px] leading-tight text-muted-foreground/80"
                  title={t('audioMixer.loudness.standardDetail')}
                >
                  {t('audioMixer.loudness.standard')}
                </p>
              </section>
            </div>
          </div>
        ) : (
          <p className="m-6 text-center text-xs text-muted-foreground">{t('audioMixer.mainTimelineOnly')}</p>
        )}
      </FloatingPanel>

      {scannerOpen && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 backdrop-blur-sm">
          <PluginScannerDialog
            open={scannerOpen}
            scanning={scanning}
            customDirectories={customDirs}
            enabledFormats={enabledFormats}
            summary={scanSummary}
            onToggleFormat={(format) =>
              setEnabledFormats((prev) =>
                prev.includes(format) ? prev.filter((f) => f !== format) : [...prev, format],
              )
            }
            onAddDirectory={(dir) =>
              setCustomDirs((prev) => (prev.includes(dir) ? prev : [...prev, dir]))
            }
            onRemoveDirectory={(dir) => setCustomDirs((prev) => prev.filter((d) => d !== dir))}
            onScanNow={() => {
              void handleScanPlugins()
            }}
            onClose={() => setScannerOpen(false)}
          />
        </div>
      )}
    </>
  )
})
