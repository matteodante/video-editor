import { memo, useMemo } from 'react'
import { useTranslation } from 'react-i18next'
import { Plus } from 'lucide-react'
import { FloatingPanel } from '@/components/ui/floating-panel'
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

const PANEL_BOUNDS = { x: -1, y: -1, width: 760, height: 560 }
const PANEL_STORAGE_KEY = 'editor:trackMixerBounds'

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

  useMixerTelemetryFeed(playing && onMainTimeline)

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

  const stripOptions = useMemo(
    () => strips.map((s) => ({ id: s.id, name: s.name })),
    [strips],
  )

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

  const addBusButton = onMainTimeline ? (
    <button
      type="button"
      onClick={addBus}
      className="flex h-5 items-center gap-1 rounded px-1.5 text-[11px] text-muted-foreground hover:bg-muted/50 hover:text-foreground"
    >
      <Plus className="h-3 w-3" />
      {t('audioMixer.addBus')}
    </button>
  ) : null

  return (
    <FloatingPanel
      title={t('audioMixer.title')}
      defaultBounds={PANEL_BOUNDS}
      minWidth={320}
      minHeight={420}
      storageKey={PANEL_STORAGE_KEY}
      headerExtra={addBusButton}
      onClose={() => useMixerStore.getState().setPanelOpen(false)}
    >
      {onMainTimeline ? (
        <div className="flex h-full min-h-0" data-track-mixer="true">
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
      ) : (
        <p className="m-6 text-center text-xs text-muted-foreground">{t('audioMixer.mainTimelineOnly')}</p>
      )}
    </FloatingPanel>
  )
})
