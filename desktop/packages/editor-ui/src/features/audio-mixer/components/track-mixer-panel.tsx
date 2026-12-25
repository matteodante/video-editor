import { memo, useCallback, useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ExternalLink, PanelBottom, Plug, Plus, X } from 'lucide-react'
import { toast } from 'sonner'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from '@/components/ui/dialog'
import { FloatingPanel } from '@/components/ui/floating-panel'
import { createLogger } from '@/shared/logging/logger'
import { useEditorStore } from '@/shared/state/editor'
import { usePlaybackStore } from '@/shared/state/playback'
import { getHostBridge } from '@/studio/desktop/bridge'
import type { MediaMetadata } from '@/types/storage'
import { useMediaLibraryStore } from '../deps/media-library'
import {
  getCompositionOwnedAudioSources,
  useCompositionNavigationStore,
  useCompositionsStore,
  useItemsStore,
  useTimelineSettingsStore,
} from '../deps/timeline'
import { useMixerTelemetryFeed } from '../hooks/mixer-telemetry'
import { runMixerCommand, runMixerCommands } from '../mixer-commands'
import {
  buildBusSoloUpdates,
  buildMixerStrips,
  generateBusId,
  isAudioCapableTrack,
  isBusSoloActive,
  tracksFeedingBus,
} from '../model/mixer-model'
import { useMixerStore } from '../stores/mixer-store'
import { MasterStrip } from './master-strip'
import { MixerStrip } from './mixer-strip'
import {
  PluginCrashBanner,
  PluginScannerDialog,
  isMacOsPlatform,
  buildAddAudioPluginCommand,
  buildBypassAudioPluginCommand,
  buildRemoveAudioPluginCommand,
  buildReorderAudioPluginsCommand,
  buildSetAudioPluginParamCommand,
  dispatchAudioPluginCommand,
  extractProjectedPluginSlots,
  mapHostScanReport,
  slotUiKey,
  type AudioPluginCrashEvent,
  type AudioPluginFormat,
  type AudioPluginSlotView,
  type PluginScanSummary,
  type ScannedAudioPlugin,
  type SlotUiMetadata,
} from './plugins'

const logger = createLogger('TrackMixer')

const PANEL_DEFAULT_WIDTH = 700
const PANEL_DEFAULT_HEIGHT = 480
const PANEL_STORAGE_KEY = 'editor:trackMixerBounds'
const FLOATING_MAX_VIEWPORT_RATIO = 0.65

function getDefaultPluginFormats(): AudioPluginFormat[] {
  return isMacOsPlatform() ? ['clap', 'vst3', 'audioUnit'] : ['clap', 'vst3']
}

function getClampedFloatingBounds() {
  if (typeof window === 'undefined') {
    return { x: -1, y: -1, width: PANEL_DEFAULT_WIDTH, height: PANEL_DEFAULT_HEIGHT }
  }
  const maxWidth = Math.max(320, Math.floor(window.innerWidth * FLOATING_MAX_VIEWPORT_RATIO))
  const maxHeight = Math.max(300, Math.floor(window.innerHeight * FLOATING_MAX_VIEWPORT_RATIO))
  return {
    x: -1,
    y: -1,
    width: Math.min(PANEL_DEFAULT_WIDTH, maxWidth),
    height: Math.min(PANEL_DEFAULT_HEIGHT, maxHeight),
  }
}

/** Whether a media file carries sound; unknown media counts as sound so its strip is not hidden. */
function mediaHasAudio(media: MediaMetadata | undefined): boolean {
  return (
    !media ||
    media.mimeType.startsWith('audio/') ||
    !!media.audioCodec ||
    (media.audioChannels ?? 0) > 0
  )
}

export interface TrackMixerPanelProps {
  /** When true, always render inline inside its parent layout rather than as a floating panel. */
  readonly docked?: boolean
}

export const TrackMixerPanel = memo(function TrackMixerPanel({ docked }: TrackMixerPanelProps = {}) {
  const { t } = useTranslation()
  const workspace = useEditorStore((s) => s.workspace)
  const tracks = useItemsStore((s) => s.tracks)
  const itemsByTrackId = useItemsStore((s) => s.itemsByTrackId)
  const compositionById = useCompositionsStore((s) => s.compositionById)
  const mediaById = useMediaLibraryStore((s) => s.mediaById)
  const buses = useMixerStore((s) => s.buses)
  const signalOrder = useMixerStore((s) => s.signalOrder)
  const playing = usePlaybackStore((s) => s.isPlaying)
  const fps = useTimelineSettingsStore((s) => s.fps)
  const onMainTimeline = useCompositionNavigationStore((s) => s.activeCompositionId === null)

  const [poppedOut, setPoppedOut] = useState(false)
  const [scannerOpen, setScannerOpen] = useState(false)
  const [scanning, setScanning] = useState(false)
  const [customDirs, setCustomDirs] = useState<string[]>([])
  const [enabledFormats, setEnabledFormats] = useState<AudioPluginFormat[]>(getDefaultPluginFormats)
  const [scanSummary, setScanSummary] = useState<PluginScanSummary | null>(null)
  const [slotUiMeta, setSlotUiMeta] = useState<Record<string, SlotUiMetadata>>({})
  const [optimisticSlotsByStrip, setOptimisticSlotsByStrip] = useState<
    Record<string, AudioPluginSlotView[]> | null
  >(null)
  const [crashEvents, setCrashEvents] = useState<AudioPluginCrashEvent[]>([])
  const [pdcByStrip, setPdcByStrip] = useState<Record<string, number>>({})
  const floatingBounds = useMemo(getClampedFloatingBounds, [])

  useEffect(() => {
    if (workspace === 'audio') {
      setPoppedOut(false)
    }
  }, [workspace])

  const isDocked = docked ?? (workspace === 'audio' && !poppedOut)

  // Clear optimistic slot overrides whenever Rust Session projects updated tracks/buses (reload/undo/redo).
  useEffect(() => {
    setOptimisticSlotsByStrip(null)
  }, [tracks, buses])

  const catalogByPluginId = useMemo(() => {
    const map = new Map<string, ScannedAudioPlugin>()
    for (const plugin of scanSummary?.plugins ?? []) {
      map.set(plugin.id, plugin)
    }
    return map
  }, [scanSummary])

  const projectedSlotsByStrip = useMemo(() => {
    const next: Record<string, AudioPluginSlotView[]> = {}
    for (const track of tracks) {
      const slots = extractProjectedPluginSlots(track.id, track, slotUiMeta, catalogByPluginId)
      if (slots.length > 0) next[track.id] = slots
    }
    for (const bus of buses) {
      const slots = extractProjectedPluginSlots(bus.id, bus, slotUiMeta, catalogByPluginId)
      if (slots.length > 0) next[bus.id] = slots
    }
    return next
  }, [buses, catalogByPluginId, slotUiMeta, tracks])

  const slotsByStrip = optimisticSlotsByStrip ?? projectedSlotsByStrip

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
      .catch((error) => {
        logger.warn('Failed to load default audio plugin search paths:', error)
      })
    const unsubClosed = bridge.onWindowClosed?.(({ stripId, slotId }) => {
      const key = slotUiKey(stripId, slotId)
      setSlotUiMeta((prev) => ({
        ...prev,
        [key]: { ...prev[key], guiOpen: false },
      }))
      setOptimisticSlotsByStrip((prev) => {
        if (!prev) return prev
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

  const compositionHasAudio = useCallback(
    (compositionId: string): boolean => {
      const comp = compositionById[compositionId]
      if (!comp) return false
      const sources = getCompositionOwnedAudioSources({
        items: comp.items,
        tracks: comp.tracks,
        fps: comp.fps,
        compositionById,
      })
      return sources.some((src) => mediaHasAudio(mediaById[src.mediaId]))
    },
    [compositionById, mediaById],
  )

  const strips = useMemo(
    () =>
      buildMixerStrips({
        tracks,
        buses,
        // The engine's strip order while it plays; store order when idle.
        signalOrder: playing ? signalOrder : undefined,
        isAudioCapable: (track) =>
          isAudioCapableTrack(
            track,
            itemsByTrackId[track.id] ?? [],
            (id) => mediaHasAudio(mediaById[id]),
            compositionHasAudio,
          ),
      }),
    [buses, compositionHasAudio, itemsByTrackId, mediaById, playing, signalOrder, tracks],
  )

  const handleToggleBusSolo = useCallback(
    (busId: string) => {
      const updates = buildBusSoloUpdates(busId, tracks, buses)
      if (updates.length === 0) return
      void runMixerCommands(
        updates.map(({ stripId, solo }) => ({
          op: 'updateMixerStrip',
          strip_id: stripId,
          solo,
        })),
        'SET_BUS_SOLO',
      )
    },
    [buses, tracks],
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
      .catch((error) => {
        logger.warn('Failed to compute audio plugin delay compensation:', error)
      })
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
    } catch (error) {
      logger.warn('Audio plugin scan failed:', error)
      setScanSummary({ plugins: [], scannedPaths: customDirs, failedPaths: customDirs, elapsedMs: 0 })
    } finally {
      setScanning(false)
    }
  }, [customDirs])

  const updateOptimisticStripSlots = useCallback(
    (stripId: string, updater: (current: AudioPluginSlotView[]) => AudioPluginSlotView[]) => {
      setOptimisticSlotsByStrip((prev) => {
        const base = prev ?? projectedSlotsByStrip
        return {
          ...base,
          [stripId]: updater(base[stripId] ?? []),
        }
      })
    },
    [projectedSlotsByStrip],
  )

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
      updateOptimisticStripSlots(stripId, (current) => [...current, nextSlot])
      void dispatchAudioPluginCommand(cmd, 'ADD_AUDIO_PLUGIN')
    },
    [slotsByStrip, updateOptimisticStripSlots],
  )

  const handleRemovePlugin = useCallback(
    (stripId: string, slotId: string) => {
      updateOptimisticStripSlots(stripId, (current) => current.filter((slot) => slot.id !== slotId))
      void getHostBridge()
        ?.audioPlugins?.closeWindow(stripId, slotId)
        .catch((error) => {
          logger.warn('Failed to close removed audio plugin window:', error)
        })
      void dispatchAudioPluginCommand(buildRemoveAudioPluginCommand(stripId, slotId), 'REMOVE_AUDIO_PLUGIN')
    },
    [updateOptimisticStripSlots],
  )

  const handleTogglePluginBypass = useCallback(
    (stripId: string, slotId: string, bypassed: boolean) => {
      updateOptimisticStripSlots(stripId, (current) =>
        current.map((slot) => (slot.id === slotId ? { ...slot, bypassed } : slot)),
      )
      void dispatchAudioPluginCommand(
        buildBypassAudioPluginCommand(stripId, slotId, bypassed),
        'BYPASS_AUDIO_PLUGIN',
      )
    },
    [updateOptimisticStripSlots],
  )

  const handleReorderPlugins = useCallback(
    (stripId: string, order: string[]) => {
      updateOptimisticStripSlots(stripId, (current) => {
        const byId = new Map(current.map((slot) => [slot.id, slot]))
        return order
          .map((id) => byId.get(id))
          .filter((slot): slot is AudioPluginSlotView => slot !== undefined)
      })
      void dispatchAudioPluginCommand(
        buildReorderAudioPluginsCommand(stripId, order),
        'REORDER_AUDIO_PLUGINS',
      )
    },
    [updateOptimisticStripSlots],
  )

  const handleChangePluginParam = useCallback(
    (stripId: string, slotId: string, paramId: number, value: number) => {
      updateOptimisticStripSlots(stripId, (current) =>
        current.map((slot) =>
          slot.id === slotId
            ? { ...slot, parameters: { ...slot.parameters, [paramId]: value } }
            : slot,
        ),
      )
      void dispatchAudioPluginCommand(
        buildSetAudioPluginParamCommand(stripId, slotId, paramId, value),
        'SET_AUDIO_PLUGIN_PARAM',
      )
    },
    [updateOptimisticStripSlots],
  )

  const handleTogglePluginGui = useCallback(
    (stripId: string, slot: AudioPluginSlotView) => {
      const bridge = getHostBridge()?.audioPlugins
      if (!bridge) return
      const key = slotUiKey(stripId, slot.id)
      if (slot.guiOpen) {
        void bridge
          .closeWindow(stripId, slot.id)
          .then(() => {
            setSlotUiMeta((prev) => ({ ...prev, [key]: { ...prev[key], guiOpen: false } }))
            updateOptimisticStripSlots(stripId, (current) =>
              current.map((s) => (s.id === slot.id ? { ...s, guiOpen: false } : s)),
            )
          })
          .catch((error) => {
            logger.warn('Failed to close audio plugin editor window:', error)
            toast.error(t('audioMixer.errors.commandFailed'))
          })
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
          setSlotUiMeta((prev) => ({ ...prev, [key]: { ...prev[key], guiOpen: true } }))
          updateOptimisticStripSlots(stripId, (current) =>
            current.map((s) => (s.id === slot.id ? { ...s, guiOpen: true } : s)),
          )
        })
        .catch((error) => {
          logger.warn('Failed to open audio plugin editor window:', error)
          toast.error(t('audioMixer.errors.commandFailed'))
        })
    },
    [t, updateOptimisticStripSlots],
  )

  const handleReloadPluginSlot = useCallback(
    (stripId: string, slotId: string) => {
      const key = slotUiKey(stripId, slotId)
      setCrashEvents((prev) => prev.filter((ev) => !(ev.stripId === stripId && ev.slotId === slotId)))
      setSlotUiMeta((prev) => ({
        ...prev,
        [key]: { ...prev[key], runtimeState: { state: 'ready' } },
      }))
      updateOptimisticStripSlots(stripId, (current) =>
        current.map((s) =>
          s.id === slotId ? { ...s, bypassed: false, runtimeState: { state: 'ready' as const } } : s,
        ),
      )
      void dispatchAudioPluginCommand(
        buildBypassAudioPluginCommand(stripId, slotId, false),
        'RELOAD_AUDIO_PLUGIN',
      )
    },
    [updateOptimisticStripSlots],
  )

  const handleDismissCrash = useCallback((stripId: string, slotId: string) => {
    setCrashEvents((prev) => prev.filter((ev) => !(ev.stripId === stripId && ev.slotId === slotId)))
  }, [])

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
    <div className="flex items-center gap-1 shrink-0">
      <button
        type="button"
        onClick={addBus}
        data-testid="audio-mixer-add-bus-trigger"
        title={t('audioMixer.addBus')}
        data-tooltip={t('audioMixer.addBus')}
        aria-label={t('audioMixer.addBus')}
        className="flex h-6 items-center gap-1 rounded border border-border/70 bg-muted/40 px-2 text-[11px] font-medium text-foreground hover:bg-muted/80 transition-colors shrink-0"
      >
        <Plus className="h-3 w-3 shrink-0" />
        <span className="whitespace-nowrap">{t('audioMixer.addBus')}</span>
      </button>
      <button
        type="button"
        onClick={() => setScannerOpen(true)}
        data-testid="audio-mixer-plugin-scanner-trigger"
        title={t('audioPlugins.scanner.title')}
        data-tooltip={t('audioPlugins.scanner.title')}
        aria-label={t('audioPlugins.scanner.title')}
        className="flex h-6 w-6 items-center justify-center rounded text-muted-foreground hover:bg-muted/60 hover:text-foreground transition-colors shrink-0"
      >
        <Plug className="h-3.5 w-3.5" />
      </button>
    </div>
  ) : null

  const mixerBody = onMainTimeline ? (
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
            strips.map((strip) => {
              const isBus = strip.kind === 'bus'
              const feeders = isBus ? tracksFeedingBus(strip.id, tracks, buses) : []
              return (
                <MixerStrip
                  key={strip.id}
                  strip={strip}
                  buses={buses}
                  allStrips={stripOptions}
                  playing={playing}
                  fps={fps}
                  busSoloActive={isBus && isBusSoloActive(strip.id, tracks, buses)}
                  busSoloDisabled={isBus && feeders.length === 0}
                  onToggleBusSolo={handleToggleBusSolo}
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
              )
            })
          ) : (
            <p className="m-auto max-w-[260px] text-center text-xs text-muted-foreground">
              {t('audioMixer.noStrips')}
            </p>
          )}
        </div>
        <MasterStrip />
      </div>
    </div>
  ) : (
    <p className="m-6 text-center text-xs text-muted-foreground">{t('audioMixer.mainTimelineOnly')}</p>
  )

  return (
    <>
      {isDocked ? (
        <section
          className="panel-bg flex h-full min-h-0 w-full flex-col overflow-hidden bg-background"
          aria-label={t('audioMixer.title')}
          data-testid="track-mixer-docked"
        >
          <div className="flex h-7 shrink-0 items-center justify-between gap-2 border-b border-border bg-secondary/30 px-2 select-none">
            <span className="text-xs font-medium text-muted-foreground">
              {t('audioMixer.title')}
            </span>
            <div className="flex items-center gap-0.5">
              {headerControls}
              {!docked && (
                <button
                  type="button"
                  onClick={() => setPoppedOut(true)}
                  title={t('editor.audioMeters.floatMixer')}
                  data-tooltip={t('editor.audioMeters.floatMixer')}
                  aria-label={t('editor.audioMeters.floatMixer')}
                  className="flex h-6 w-6 items-center justify-center rounded text-muted-foreground hover:bg-muted/60 hover:text-foreground transition-colors"
                >
                  <ExternalLink className="h-3.5 w-3.5" />
                </button>
              )}
              <button
                type="button"
                onClick={() => useMixerStore.getState().setPanelOpen(false)}
                title={t('common.close')}
                data-tooltip={t('common.close')}
                aria-label={t('common.close')}
                className="flex h-6 w-6 items-center justify-center rounded text-muted-foreground hover:bg-muted/60 hover:text-foreground transition-colors"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </div>
          </div>
          <div className="min-h-0 flex-1 overflow-hidden">{mixerBody}</div>
        </section>
      ) : (
        <FloatingPanel
          title={t('audioMixer.title')}
          defaultBounds={floatingBounds}
          minWidth={320}
          minHeight={300}
          storageKey={PANEL_STORAGE_KEY}
          className="max-w-[65vw] max-h-[65vh]"
          headerExtra={
            <div className="flex items-center gap-0.5">
              {headerControls}
              {workspace === 'audio' && (
                <button
                  type="button"
                  onClick={() => setPoppedOut(false)}
                  title={t('appShell.dockPanel')}
                  data-tooltip={t('appShell.dockPanel')}
                  aria-label={t('appShell.dockPanel')}
                  className="flex h-6 w-6 items-center justify-center rounded text-muted-foreground hover:bg-muted/60 hover:text-foreground transition-colors"
                >
                  <PanelBottom className="h-3.5 w-3.5" />
                </button>
              )}
            </div>
          }
          onClose={() => useMixerStore.getState().setPanelOpen(false)}
        >
          {mixerBody}
        </FloatingPanel>
      )}

      <Dialog
        open={scannerOpen}
        onOpenChange={(nextOpen) => {
          if (!nextOpen) setScannerOpen(false)
        }}
      >
        <DialogContent
          hideCloseButton
          className="max-w-[500px] border-0 bg-transparent p-0 shadow-none"
        >
          <DialogTitle className="sr-only">{t('audioPlugins.scanner.title')}</DialogTitle>
          <DialogDescription className="sr-only">
            {t('audioPlugins.scanner.description')}
          </DialogDescription>
          <PluginScannerDialog
            open={scannerOpen}
            embedded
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
        </DialogContent>
      </Dialog>
    </>
  )
})
