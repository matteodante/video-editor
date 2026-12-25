import { useCallback, useMemo, useRef } from 'react'
import { useTranslation } from 'react-i18next'
import { Music, RotateCcw, Volume2, VolumeX } from 'lucide-react'
import { Button } from '@/components/ui/button'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Switch } from '@/components/ui/switch'
import type { AudioDuckingSettings, TimelineItem } from '@/types/timeline'
import {
  storeTypedValue,
  updateItems,
  useItemsStore,
} from '@/features/editor/deps/timeline-store'
import { KeyedField } from '@/features/editor/deps/timeline-ui'
import { useGizmoStore, useThrottledFrame } from '@/features/editor/deps/preview'
import {
  getPropertyKeyframes,
  resolveKeyframedScalarValue,
  useSessionEvaluatedItems,
  KeyframeToggle,
} from '@/features/editor/deps/keyframes'
import { PropertyRow, PropertySection, SliderInput } from '../components'
import { demixValue, getMixedValue } from '../utils'
import { getAudioSectionItems } from './audio-section-utils'
import { useKeyframesByItemId } from './use-keyframes-by-item-id'
import { AudioEqPanelContent } from './audio-eq-panel-content'
import {
  AUDIO_PITCH_CENTS_MAX,
  AUDIO_PITCH_CENTS_MIN,
  AUDIO_PITCH_SEMITONES_MAX,
  AUDIO_PITCH_SEMITONES_MIN,
} from '@/shared/utils/audio-pitch'

interface AudioSectionProps {
  items: TimelineItem[]
}

const AUDIO_GAIN_DB_MIN = -60
const AUDIO_GAIN_DB_MAX = 12
const AUDIO_PITCH_LIVE_THROTTLE_MS = 50
const ALL_OTHER_TRACKS = '__all_other_tracks__'
const MULTI_TRIGGER_TRACKS = '__multi_trigger_tracks__'

const DEFAULT_AUDIO_DUCKING: AudioDuckingSettings = {
  enabled: false,
  targetGainDb: -12,
  thresholdDb: -30,
  attackMs: 40,
  releaseMs: 250,
  triggerTrackIds: [],
}

function resolveItemDucking(item: TimelineItem): AudioDuckingSettings {
  const d = item.audioDucking
  if (!d) return DEFAULT_AUDIO_DUCKING
  return {
    enabled: d.enabled ?? true,
    targetGainDb: typeof d.targetGainDb === 'number' && Number.isFinite(d.targetGainDb) ? d.targetGainDb : -12,
    thresholdDb: typeof d.thresholdDb === 'number' && Number.isFinite(d.thresholdDb) ? d.thresholdDb : -30,
    attackMs: typeof d.attackMs === 'number' && Number.isFinite(d.attackMs) ? d.attackMs : 40,
    releaseMs: typeof d.releaseMs === 'number' && Number.isFinite(d.releaseMs) ? d.releaseMs : 250,
    triggerTrackIds: Array.isArray(d.triggerTrackIds) ? d.triggerTrackIds : [],
  }
}

export function AudioSection({ items }: AudioSectionProps) {
  const { t } = useTranslation()
  const setPropertiesPreviewNew = useGizmoStore((s) => s.setPropertiesPreviewNew)
  const clearPreview = useGizmoStore((s) => s.clearPreview)
  const clearPreviewForItems = useGizmoStore((s) => s.clearPreviewForItems)
  const currentFrame = useThrottledFrame()

  const pitchPreviewOpRef = useRef(0)

  const audioItems = useMemo(() => getAudioSectionItems(items), [items])

  const itemIds = useMemo(() => audioItems.map((item) => item.id), [audioItems])
  const keyframesByItemId = useKeyframesByItemId(itemIds)
  const sessionEvaluatedById = useSessionEvaluatedItems(itemIds, currentFrame, ['volume'])

  const volume = useMemo(() => {
    if (audioItems.length === 0) return 0 as number | 'mixed'

    const values = audioItems.map((item) => {
      const evaluatedVol = sessionEvaluatedById.get(item.id)?.properties.volume
      if (typeof evaluatedVol === 'number' && Number.isFinite(evaluatedVol)) {
        return evaluatedVol
      }
      const staticVolume = item.volume ?? 0
      const itemKeyframes = keyframesByItemId.get(item.id) ?? undefined
      if (itemKeyframes) {
        const volumeKfs = getPropertyKeyframes(itemKeyframes, 'volume')
        if (volumeKfs.length > 0) {
          const relativeFrame = currentFrame - item.from
          return resolveKeyframedScalarValue(volumeKfs, relativeFrame, staticVolume, {
            itemId: item.id,
            property: 'volume',
            globalFrame: currentFrame,
          })
        }
      }
      return staticVolume
    })

    const first = values[0]!
    return values.every((v) => Math.abs(v - first) < 0.01)
      ? Math.round(first * 10) / 10
      : ('mixed' as const)
  }, [audioItems, currentFrame, keyframesByItemId, sessionEvaluatedById])

  const fadeIn = getMixedValue(audioItems, (item) => item.audioFadeIn, 0)
  const fadeOut = getMixedValue(audioItems, (item) => item.audioFadeOut, 0)
  const pitchSemitones = getMixedValue(audioItems, (item) => item.audioPitchSemitones ?? 0, 0)
  const pitchCents = getMixedValue(audioItems, (item) => item.audioPitchCents ?? 0, 0)
  const tracks = useItemsStore((s) => s.tracks)

  const primaryDucking = useMemo(
    () => (audioItems[0] ? resolveItemDucking(audioItems[0]) : DEFAULT_AUDIO_DUCKING),
    [audioItems],
  )
  const duckingEnabled = audioItems.some((item) => resolveItemDucking(item).enabled)
  const duckingAmount = getMixedValue(audioItems, (item) => resolveItemDucking(item).targetGainDb, -12)
  const duckingThreshold = getMixedValue(audioItems, (item) => resolveItemDucking(item).thresholdDb, -30)
  const duckingAttack = getMixedValue(audioItems, (item) => resolveItemDucking(item).attackMs, 40)
  const duckingRelease = getMixedValue(audioItems, (item) => resolveItemDucking(item).releaseMs, 250)
  const duckingTrackOptions = useMemo(() => {
    const selectedTrackIds = new Set(audioItems.map((item) => item.trackId))
    return tracks.filter((track) => !selectedTrackIds.has(track.id))
  }, [audioItems, tracks])
  const duckingTriggerSelectValue = useMemo(() => {
    const ids = primaryDucking.triggerTrackIds
    if (ids.length === 0) return ALL_OTHER_TRACKS
    if (ids.length === 1 && duckingTrackOptions.some((track) => track.id === ids[0])) {
      return ids[0]!
    }
    return MULTI_TRIGGER_TRACKS
  }, [duckingTrackOptions, primaryDucking.triggerTrackIds])

  const updateDucking = useCallback(
    (patch: Partial<AudioDuckingSettings>) => {
      updateItems(
        audioItems.map((item) => ({
          id: item.id,
          updates: {
            audioDucking: {
              ...resolveItemDucking(item),
              ...patch,
            },
          },
        })),
      )
      queueMicrotask(() => clearPreview())
    },
    [audioItems, clearPreview],
  )

  const previewDucking = useCallback(
    (patch: Partial<AudioDuckingSettings>) => {
      const previews: Record<string, { audioDucking: AudioDuckingSettings }> = {}
      audioItems.forEach((item) => {
        previews[item.id] = {
          audioDucking: {
            ...resolveItemDucking(item),
            ...patch,
          },
        }
      })
      setPropertiesPreviewNew(previews)
    },
    [audioItems, setPropertiesPreviewNew],
  )

  const handleVolumeLiveChange = useCallback(
    (value: number) => {
      const previews: Record<string, { volume: number }> = {}
      itemIds.forEach((id) => {
        previews[id] = { volume: value }
      })
      setPropertiesPreviewNew(previews)
    },
    [itemIds, setPropertiesPreviewNew],
  )

  const handleVolumeChange = useCallback(
    (value: number) => {
      storeTypedValue(itemIds, 'volume', value, (ids) =>
        updateItems(ids.map((id) => ({ id, updates: { volume: value } }))),
      )
      queueMicrotask(() => clearPreview())
    },
    [clearPreview, itemIds],
  )

  const handleFadeInLiveChange = useCallback(
    (value: number) => {
      const previews: Record<string, { audioFadeIn: number }> = {}
      itemIds.forEach((id) => {
        previews[id] = { audioFadeIn: value }
      })
      setPropertiesPreviewNew(previews)
    },
    [itemIds, setPropertiesPreviewNew],
  )

  const handleFadeInChange = useCallback(
    (value: number) => {
      updateItems(itemIds.map((id) => ({ id, updates: { audioFadeIn: value } })))
      queueMicrotask(() => clearPreview())
    },
    [clearPreview, itemIds],
  )

  const handleFadeOutLiveChange = useCallback(
    (value: number) => {
      const previews: Record<string, { audioFadeOut: number }> = {}
      itemIds.forEach((id) => {
        previews[id] = { audioFadeOut: value }
      })
      setPropertiesPreviewNew(previews)
    },
    [itemIds, setPropertiesPreviewNew],
  )

  const handleFadeOutChange = useCallback(
    (value: number) => {
      updateItems(itemIds.map((id) => ({ id, updates: { audioFadeOut: value } })))
      queueMicrotask(() => clearPreview())
    },
    [clearPreview, itemIds],
  )

  const handleAudioPitchLiveChange = useCallback(
    (field: 'audioPitchSemitones' | 'audioPitchCents', value: number) => {
      const previews: Record<
        string,
        Pick<TimelineItem, 'audioPitchSemitones' | 'audioPitchCents'>
      > = {}
      itemIds.forEach((id) => {
        previews[id] = { [field]: value } as Pick<
          TimelineItem,
          'audioPitchSemitones' | 'audioPitchCents'
        >
      })
      setPropertiesPreviewNew(previews)
    },
    [itemIds, setPropertiesPreviewNew],
  )

  const handleAudioPitchChange = useCallback(
    (field: 'audioPitchSemitones' | 'audioPitchCents', value: number) => {
      const opId = ++pitchPreviewOpRef.current
      const previews: Record<
        string,
        Pick<TimelineItem, 'audioPitchSemitones' | 'audioPitchCents'>
      > = {}
      itemIds.forEach((id) => {
        previews[id] = { [field]: value } as Pick<
          TimelineItem,
          'audioPitchSemitones' | 'audioPitchCents'
        >
      })
      setPropertiesPreviewNew(previews)
      updateItems(itemIds.map((id) => ({ id, updates: { [field]: value } as Partial<TimelineItem> })))

      const schedule =
        typeof window !== 'undefined' && typeof window.requestAnimationFrame === 'function'
          ? window.requestAnimationFrame.bind(window)
          : (callback: FrameRequestCallback) =>
              window.setTimeout(() => callback(performance.now()), 16)

      schedule(() => {
        schedule(() => {
          if (pitchPreviewOpRef.current !== opId) return

          const currentItems = useItemsStore.getState().items
          const commitLanded = currentItems.every(
            (item) => !itemIds.includes(item.id) || (item[field] ?? 0) === value,
          )

          if (!commitLanded) {
            queueMicrotask(() => {
              if (pitchPreviewOpRef.current === opId) {
                clearPreviewForItems(itemIds)
              }
            })
            return
          }

          clearPreviewForItems(itemIds)
        })
      })
    },
    [clearPreviewForItems, itemIds, setPropertiesPreviewNew],
  )

  const handleResetVolume = () => {
    if (volume !== 0) handleVolumeChange(0)
  }

  const handleResetFadeIn = useCallback(() => {
    const tolerance = 0.01
    const currentItems = useItemsStore.getState().items
    const needsUpdate = currentItems.some(
      (item) => itemIds.includes(item.id) && (item.audioFadeIn ?? 0) > tolerance,
    )
    if (needsUpdate) {
      updateItems(itemIds.map((id) => ({ id, updates: { audioFadeIn: 0 } })))
    }
  }, [itemIds])

  const handleResetFadeOut = useCallback(() => {
    const tolerance = 0.01
    const currentItems = useItemsStore.getState().items
    const needsUpdate = currentItems.some(
      (item) => itemIds.includes(item.id) && (item.audioFadeOut ?? 0) > tolerance,
    )
    if (needsUpdate) {
      updateItems(itemIds.map((id) => ({ id, updates: { audioFadeOut: 0 } })))
    }
  }, [itemIds])

  const handleResetPitchSemitones = useCallback(() => {
    const currentItems = useItemsStore.getState().items
    const needsUpdate = currentItems.some(
      (item) => itemIds.includes(item.id) && (item.audioPitchSemitones ?? 0) !== 0,
    )
    if (needsUpdate) {
      updateItems(itemIds.map((id) => ({ id, updates: { audioPitchSemitones: 0 } })))
    }
  }, [itemIds])

  const handleResetPitchCents = useCallback(() => {
    const currentItems = useItemsStore.getState().items
    const needsUpdate = currentItems.some(
      (item) => itemIds.includes(item.id) && (item.audioPitchCents ?? 0) !== 0,
    )
    if (needsUpdate) {
      updateItems(itemIds.map((id) => ({ id, updates: { audioPitchCents: 0 } })))
    }
  }, [itemIds])

  if (audioItems.length === 0) return null

  const videoItems = audioItems.filter((item) => item.type === 'video')
  const isSilent = videoItems.length === audioItems.length && videoItems.every((item) => item.embeddedAudioMuted)
  const ownSound = videoItems.length > 0 && (
    <PropertyRow label={t('editor.audioSection.ownSound')}>
      <input
        type="checkbox"
        aria-label={t('editor.audioSection.ownSound')}
        data-testid="clip-own-sound"
        checked={!videoItems.every((item) => item.embeddedAudioMuted)}
        onChange={(event) => {
          const embeddedAudioMuted = event.target.checked ? undefined : true
          updateItems(videoItems.map(({ id }) => ({ id, updates: { embeddedAudioMuted } })))
        }}
      />
    </PropertyRow>
  )
  if (isSilent) {
    return (
      <PropertySection title={t('editor.audioSection.audio')} icon={Volume2} defaultOpen={true}>
        {ownSound}
      </PropertySection>
    )
  }

  return (
    <>
      <PropertySection title={t('editor.audioSection.audio')} icon={Volume2} defaultOpen={true}>
        {ownSound}
        <PropertyRow label={t('editor.audioSection.gain')}>
          <KeyedField itemIds={itemIds} property="volume">
            <SliderInput
              value={volume}
              onChange={handleVolumeChange}
              onLiveChange={handleVolumeLiveChange}
              min={AUDIO_GAIN_DB_MIN}
              max={AUDIO_GAIN_DB_MAX}
              step={0.1}
              unit="dB"
              className="flex-1 min-w-0"
            />
            <KeyframeToggle
              itemIds={itemIds}
              property="volume"
              currentValue={demixValue(volume, 0)}
            />
            <Button
              variant="ghost"
              size="icon"
              className="h-7 w-7 flex-shrink-0"
              onClick={handleResetVolume}
              title={t('editor.audioSection.resetGain')}
            >
              <RotateCcw className="w-3.5 h-3.5" />
            </Button>
          </KeyedField>
        </PropertyRow>

        <PropertyRow label={t('editor.audioSection.fadeIn')}>
          <div className="flex items-center gap-1 w-full">
            <SliderInput
              value={fadeIn}
              onChange={handleFadeInChange}
              onLiveChange={handleFadeInLiveChange}
              min={0}
              max={5}
              step={0.1}
              unit="s"
              className="flex-1 min-w-0"
            />
            <Button
              variant="ghost"
              size="icon"
              className="h-7 w-7 flex-shrink-0"
              onClick={handleResetFadeIn}
              title={t('editor.audioSection.resetToZero')}
            >
              <RotateCcw className="w-3.5 h-3.5" />
            </Button>
          </div>
        </PropertyRow>

        <PropertyRow label={t('editor.audioSection.fadeOut')}>
          <div className="flex items-center gap-1 w-full">
            <SliderInput
              value={fadeOut}
              onChange={handleFadeOutChange}
              onLiveChange={handleFadeOutLiveChange}
              min={0}
              max={5}
              step={0.1}
              unit="s"
              className="flex-1 min-w-0"
            />
            <Button
              variant="ghost"
              size="icon"
              className="h-7 w-7 flex-shrink-0"
              onClick={handleResetFadeOut}
              title={t('editor.audioSection.resetToZero')}
            >
              <RotateCcw className="w-3.5 h-3.5" />
            </Button>
          </div>
        </PropertyRow>
      </PropertySection>

      <PropertySection title={t('editor.audioSection.pitch')} icon={Music} defaultOpen={true}>
        <PropertyRow label={t('editor.audioSection.semitones')}>
          <div className="flex items-center gap-1 w-full">
            <SliderInput
              value={pitchSemitones}
              onChange={(value) => handleAudioPitchChange('audioPitchSemitones', value)}
              onLiveChange={(value) => handleAudioPitchLiveChange('audioPitchSemitones', value)}
              liveChangeThrottleMs={AUDIO_PITCH_LIVE_THROTTLE_MS}
              min={AUDIO_PITCH_SEMITONES_MIN}
              max={AUDIO_PITCH_SEMITONES_MAX}
              step={1}
              unit="st"
              className="flex-1 min-w-0"
            />
            <Button
              variant="ghost"
              size="icon"
              className="h-7 w-7 flex-shrink-0"
              onClick={handleResetPitchSemitones}
              title={t('editor.audioSection.resetSemitones')}
            >
              <RotateCcw className="w-3.5 h-3.5" />
            </Button>
          </div>
        </PropertyRow>

        <PropertyRow label={t('editor.audioSection.cents')}>
          <div className="flex items-center gap-1 w-full">
            <SliderInput
              value={pitchCents}
              onChange={(value) => handleAudioPitchChange('audioPitchCents', value)}
              onLiveChange={(value) => handleAudioPitchLiveChange('audioPitchCents', value)}
              liveChangeThrottleMs={AUDIO_PITCH_LIVE_THROTTLE_MS}
              min={AUDIO_PITCH_CENTS_MIN}
              max={AUDIO_PITCH_CENTS_MAX}
              step={1}
              unit="ct"
              className="flex-1 min-w-0"
            />
            <Button
              variant="ghost"
              size="icon"
              className="h-7 w-7 flex-shrink-0"
              onClick={handleResetPitchCents}
              title={t('editor.audioSection.resetCents')}
            >
              <RotateCcw className="w-3.5 h-3.5" />
            </Button>
          </div>
        </PropertyRow>
      </PropertySection>

      <PropertySection title={t('editor.audioSection.ducking')} icon={VolumeX} defaultOpen={true}>
        <PropertyRow label={t('editor.audioSection.duckingEnable')}>
          <div className="flex items-center justify-between w-full">
            <Switch
              checked={duckingEnabled}
              onCheckedChange={(enabled) => updateDucking({ enabled })}
              aria-label={t('editor.audioSection.duckingEnable')}
              data-testid="clip-ducking-switch"
            />
            {duckingEnabled ? (
              <Button
                variant="ghost"
                size="icon"
                className="h-7 w-7 flex-shrink-0"
                onClick={() => updateDucking({ ...DEFAULT_AUDIO_DUCKING, enabled: true })}
                title={t('editor.audioSection.duckingReset')}
                aria-label={t('editor.audioSection.duckingReset')}
              >
                <RotateCcw className="w-3.5 h-3.5" />
              </Button>
            ) : null}
          </div>
        </PropertyRow>

        {duckingEnabled ? (
          <>
            <PropertyRow label={t('editor.audioSection.duckingLowerUnder')}>
              <Select
                value={duckingTriggerSelectValue}
                onValueChange={(value) => {
                  if (value === MULTI_TRIGGER_TRACKS) return
                  updateDucking({
                    triggerTrackIds: value === ALL_OTHER_TRACKS ? [] : [value],
                  })
                }}
              >
                <SelectTrigger
                  className="h-7 text-xs flex-1 min-w-0"
                  data-testid="clip-ducking-trigger-select"
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value={ALL_OTHER_TRACKS}>
                    {t('editor.audioSection.duckingAllOtherTracks')}
                  </SelectItem>
                  {duckingTriggerSelectValue === MULTI_TRIGGER_TRACKS ? (
                    <SelectItem value={MULTI_TRIGGER_TRACKS}>
                      {t('editor.audioSection.duckingSelectedTracks', {
                        count: primaryDucking.triggerTrackIds.length,
                      })}
                    </SelectItem>
                  ) : null}
                  {duckingTrackOptions.map((track) => (
                    <SelectItem key={track.id} value={track.id}>
                      {track.name}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </PropertyRow>

            <PropertyRow label={t('editor.audioSection.duckingAmount')}>
              <SliderInput
                value={duckingAmount}
                onChange={(targetGainDb) => updateDucking({ targetGainDb })}
                onLiveChange={(targetGainDb) => previewDucking({ targetGainDb })}
                min={-48}
                max={0}
                step={0.5}
                unit="dB"
                className="flex-1 min-w-0"
              />
            </PropertyRow>

            <PropertyRow label={t('editor.audioSection.duckingThreshold')}>
              <SliderInput
                value={duckingThreshold}
                onChange={(thresholdDb) => updateDucking({ thresholdDb })}
                onLiveChange={(thresholdDb) => previewDucking({ thresholdDb })}
                min={-60}
                max={0}
                step={0.5}
                unit="dB"
                className="flex-1 min-w-0"
              />
            </PropertyRow>

            <PropertyRow label={t('editor.audioSection.duckingAttack')}>
              <SliderInput
                value={duckingAttack}
                onChange={(attackMs) => updateDucking({ attackMs })}
                onLiveChange={(attackMs) => previewDucking({ attackMs })}
                min={1}
                max={500}
                step={1}
                unit="ms"
                className="flex-1 min-w-0"
              />
            </PropertyRow>

            <PropertyRow label={t('editor.audioSection.duckingRelease')}>
              <SliderInput
                value={duckingRelease}
                onChange={(releaseMs) => updateDucking({ releaseMs })}
                onLiveChange={(releaseMs) => previewDucking({ releaseMs })}
                min={10}
                max={2000}
                step={5}
                unit="ms"
                className="flex-1 min-w-0"
              />
            </PropertyRow>
          </>
        ) : null}
      </PropertySection>

      <PropertySection title={t('editor.audioSection.equalizer')} defaultOpen={true}>
        <AudioEqPanelContent items={items} targetLabel="" layoutMode="compact" />
      </PropertySection>
    </>
  )
}
