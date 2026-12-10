import { memo, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Plus, X } from 'lucide-react'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import type { AudioItem, TimelineTrack, VideoItem } from '@/types/timeline'
import {
  captureUiDisplayMeta,
  DEFAULT_TRACK_HEIGHT,
  getNextClassicTrackName,
  useCompositionNavigationStore,
  useItemsStore,
  useSessionStore,
} from '../deps/timeline'
import { useSourceChannelCount } from '../hooks/use-source-channel-count'
import { runMixerCommand } from '../mixer-commands'
import {
  buildChannelMapPlan,
  eachChannelMono,
  MAX_MAPPABLE_CHANNELS,
  stereoPairs,
  validateTargets,
  type ChannelMapPlan,
  type ChannelTargetDraft,
  type TargetIssue,
} from '../model/channel-targets'
import { useMixerStore } from '../stores/mixer-store'

const NEW_TRACK = '__new__'
type MappableItem = AudioItem | VideoItem

const createKey = () => crypto.randomUUID()

/** The next `count` free audio track names (A3, A4, …) after the scope's tracks. */
function nextAudioTrackNames(tracks: readonly TimelineTrack[], template: TimelineTrack, count: number): string[] {
  const pool = [...tracks]
  const names: string[] = []
  for (let i = 0; i < count; i += 1) {
    const name = getNextClassicTrackName(pool, 'audio')
    names.push(name)
    pool.push({ ...template, id: `${template.id}:${name}`, name, kind: 'audio' })
  }
  return names
}

/** Names the tracks and clips the engine is about to create, so the timeline shows them as audio. */
function seedDisplayMeta(plan: ChannelMapPlan, item: MappableItem): void {
  const meta = useSessionStore.getState().displayMeta ?? captureUiDisplayMeta()
  const src = item.type === 'audio' ? item.src : (item.audioSrc ?? item.src)
  const tracksById = { ...meta.tracksById }
  for (const track of plan.newTracks) {
    tracksById[track.id] = {
      name: track.name,
      kind: 'audio',
      height: DEFAULT_TRACK_HEIGHT,
      locked: false,
      syncLock: true,
    }
  }
  const itemsById = { ...meta.itemsById }
  for (const id of plan.newItemIds) itemsById[id] = { label: item.label, src }
  useSessionStore.setState({ displayMeta: { ...meta, tracksById, itemsById } })
}

export const ChannelMapDialog = memo(function ChannelMapDialog({ itemId }: { itemId: string }) {
  const item = useItemsStore((s) => s.itemById[itemId])
  if (!item || (item.type !== 'audio' && item.type !== 'video')) return null
  return <ChannelMapForm item={item} />
})

const ChannelMapForm = memo(function ChannelMapForm({ item }: { item: MappableItem }) {
  const { t } = useTranslation()
  const tracks = useItemsStore((s) => s.tracks)
  const itemsByTrackId = useItemsStore((s) => s.itemsByTrackId)
  const compositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const channelCount = useSourceChannelCount(item.mediaId)
  const [busy, setBusy] = useState(false)
  const close = () => useMixerStore.getState().closeChannelMap()

  const itemTrack = tracks.find((track) => track.id === item.trackId)
  const audioTracks = useMemo(
    () =>
      tracks.filter(
        (track) =>
          track.kind === 'audio' || (item.type === 'audio' && track.id === item.trackId),
      ),
    [item.trackId, item.type, tracks],
  )
  const trackIds = useMemo(() => new Set(audioTracks.map((track) => track.id)), [audioTracks])
  // Tracks with another clip over the source's span: a target there would overlap it.
  const busyTrackIds = useMemo(() => {
    const end = item.from + item.durationInFrames
    return new Set(
      audioTracks
        .filter((track) =>
          (itemsByTrackId[track.id] ?? []).some(
            (other) => other.id !== item.id && other.from < end && other.from + other.durationInFrames > item.from,
          ),
        )
        .map((track) => track.id),
    )
  }, [audioTracks, item.durationInFrames, item.from, item.id, itemsByTrackId])
  const newNames = useMemo(
    () => (itemTrack ? nextAudioTrackNames(tracks, itemTrack, MAX_MAPPABLE_CHANNELS) : []),
    [itemTrack, tracks],
  )
  const presetOptions = useMemo(
    () => ({
      firstTrackId: item.type === 'audio' ? item.trackId : undefined,
      newTrackName: (n: number) => newNames[n] ?? '',
      createKey,
    }),
    [item.trackId, item.type, newNames],
  )
  // Every channel onto its own mono track until the user edits the rows.
  const defaultRows = useMemo(
    () => (channelCount ? eachChannelMono(channelCount, presetOptions) : []),
    [channelCount, presetOptions],
  )

  const [drafts, setDrafts] = useState<ChannelTargetDraft[] | null>(null)
  const rows = drafts ?? defaultRows
  const issues = channelCount ? validateTargets(rows, channelCount, trackIds, busyTrackIds) : []
  const channelOptions = Array.from(
    { length: Math.min(channelCount ?? 0, MAX_MAPPABLE_CHANNELS) },
    (_, c) => c,
  )

  const update = (key: string, change: (draft: ChannelTargetDraft) => ChannelTargetDraft) =>
    setDrafts(rows.map((draft) => (draft.key === key ? change(draft) : draft)))

  const newTrackCount = (list: readonly ChannelTargetDraft[]) =>
    list.filter((draft) => draft.track.kind === 'new').length

  const addRow = () =>
    setDrafts([
      ...rows,
      {
        key: createKey(),
        channels: [0],
        track: { kind: 'new', name: newNames[newTrackCount(rows)] ?? '' },
      },
    ])

  const issueText = (issue: TargetIssue): string => {
    const row = 'key' in issue ? rows.findIndex((draft) => draft.key === issue.key) + 1 : 0
    switch (issue.kind) {
      case 'noTargets':
        return t('audioMixer.channelMap.issues.noTargets')
      case 'channelCount':
        return t('audioMixer.channelMap.issues.channelCount', { row })
      case 'channelRange':
        return t('audioMixer.channelMap.issues.channelRange', {
          row,
          channel: issue.channel + 1,
          total: channelCount ?? 0,
        })
      case 'emptyName':
        return t('audioMixer.channelMap.issues.emptyName', { row })
      case 'unknownTrack':
        return t('audioMixer.channelMap.issues.unknownTrack', { row })
      case 'sharedTrack':
        return t('audioMixer.channelMap.issues.sharedTrack', { row })
      case 'busyTrack':
        return t('audioMixer.channelMap.issues.busyTrack', { row })
    }
  }

  const apply = async () => {
    const plan = buildChannelMapPlan({
      itemId: item.id,
      itemType: item.type,
      compositionId,
      drafts: rows,
      createTrackId: () => `track-${crypto.randomUUID()}`,
      createItemId: () => crypto.randomUUID(),
    })
    seedDisplayMeta(plan, item)
    setBusy(true)
    const applied = await runMixerCommand(plan.command, 'MAP_CLIP_CHANNELS')
    setBusy(false)
    if (applied) close()
  }

  const channelSelect = (draft: ChannelTargetDraft, slot: number, label: string) => (
    <Select
      value={String(draft.channels[slot] ?? 0)}
      onValueChange={(value) =>
        update(draft.key, (d) => {
          const channels = [...d.channels]
          channels[slot] = Number(value)
          return { ...d, channels }
        })
      }
    >
      <SelectTrigger className="h-7 w-[64px] px-2 text-xs" aria-label={label}>
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {channelOptions.map((c) => (
          <SelectItem key={c} value={String(c)} className="text-xs">
            {c + 1}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  )

  return (
    <Dialog open onOpenChange={(open) => !open && close()}>
      <DialogContent className="max-w-[620px]" data-channel-map-dialog="true">
        <DialogHeader>
          <DialogTitle>{t('audioMixer.channelMap.title')}</DialogTitle>
          <DialogDescription>
            {channelCount === null
              ? t('audioMixer.channelMap.reading', { name: item.label })
              : t('audioMixer.channelMap.description', { name: item.label, channels: channelCount })}
          </DialogDescription>
        </DialogHeader>

        {channelCount !== null && (
          <div className="flex flex-col gap-3 text-xs">
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-muted-foreground">{t('audioMixer.channelMap.presets')}</span>
              <Button
                variant="outline"
                size="sm"
                className="h-7 text-xs"
                onClick={() => setDrafts(eachChannelMono(channelCount, presetOptions))}
              >
                {t('audioMixer.channelMap.presetMono')}
              </Button>
              <Button
                variant="outline"
                size="sm"
                className="h-7 text-xs"
                onClick={() => setDrafts(stereoPairs(channelCount, presetOptions))}
              >
                {t('audioMixer.channelMap.presetStereo')}
              </Button>
            </div>

            <div className="flex max-h-[320px] flex-col gap-1.5 overflow-y-auto pr-1">
              {rows.map((draft, index) => {
                const stereo = draft.channels.length === 2
                const trackValue = draft.track.kind === 'existing' ? draft.track.trackId : NEW_TRACK
                return (
                  <div
                    key={draft.key}
                    className="flex items-center gap-1.5 rounded-md border border-border/60 bg-muted/20 px-2 py-1.5"
                    data-channel-target={index}
                  >
                    <span className="w-5 shrink-0 text-right font-mono text-muted-foreground">{index + 1}</span>
                    <Select
                      value={stereo ? 'stereo' : 'mono'}
                      onValueChange={(value) =>
                        update(draft.key, (d) => {
                          const first = d.channels[0] ?? 0
                          const second = Math.min(first + 1, channelOptions.length - 1)
                          return { ...d, channels: value === 'stereo' ? [first, second] : [first] }
                        })
                      }
                    >
                      <SelectTrigger
                        className="h-7 w-[92px] px-2 text-xs"
                        aria-label={t('audioMixer.channelMap.format', { row: index + 1 })}
                      >
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value="mono" className="text-xs">
                          {t('audioMixer.channelMap.mono')}
                        </SelectItem>
                        <SelectItem value="stereo" className="text-xs">
                          {t('audioMixer.channelMap.stereo')}
                        </SelectItem>
                      </SelectContent>
                    </Select>
                    {stereo ? (
                      <>
                        {channelSelect(draft, 0, t('audioMixer.channelMap.leftChannel', { row: index + 1 }))}
                        {channelSelect(draft, 1, t('audioMixer.channelMap.rightChannel', { row: index + 1 }))}
                      </>
                    ) : (
                      channelSelect(draft, 0, t('audioMixer.channelMap.channel', { row: index + 1 }))
                    )}
                    <span className="shrink-0 text-muted-foreground">→</span>
                    <Select
                      value={trackValue}
                      onValueChange={(value) =>
                        update(draft.key, (d) => ({
                          ...d,
                          track:
                            value === NEW_TRACK
                              ? { kind: 'new', name: newNames[newTrackCount(rows)] ?? '' }
                              : { kind: 'existing', trackId: value },
                        }))
                      }
                    >
                      <SelectTrigger
                        className="h-7 w-[132px] px-2 text-xs"
                        aria-label={t('audioMixer.channelMap.track', { row: index + 1 })}
                      >
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value={NEW_TRACK} className="text-xs">
                          {t('audioMixer.channelMap.newTrack')}
                        </SelectItem>
                        {audioTracks.map((track) => (
                          <SelectItem key={track.id} value={track.id} className="text-xs">
                            {track.name}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                    {draft.track.kind === 'new' && (
                      <Input
                        className="h-7 min-w-0 flex-1 px-2 text-xs"
                        value={draft.track.name}
                        aria-label={t('audioMixer.channelMap.newTrackName', { row: index + 1 })}
                        onChange={(e) => {
                          const name = e.currentTarget.value
                          update(draft.key, (d) => ({ ...d, track: { kind: 'new', name } }))
                        }}
                      />
                    )}
                    {rows.length > 1 && (
                      <button
                        type="button"
                        className="ml-auto flex h-6 w-6 shrink-0 items-center justify-center rounded text-muted-foreground hover:bg-muted hover:text-foreground"
                        aria-label={t('audioMixer.channelMap.removeTarget', { row: index + 1 })}
                        data-tooltip={t('audioMixer.channelMap.removeTarget', { row: index + 1 })}
                        onClick={() => setDrafts(rows.filter((d) => d.key !== draft.key))}
                      >
                        <X className="h-3.5 w-3.5" />
                      </button>
                    )}
                  </div>
                )
              })}
            </div>

            <Button variant="ghost" size="sm" className="h-7 w-fit gap-1 text-xs" onClick={addRow}>
              <Plus className="h-3.5 w-3.5" />
              {t('audioMixer.channelMap.addTarget')}
            </Button>

            <p className="text-muted-foreground">
              {item.type === 'audio'
                ? t('audioMixer.channelMap.audioNote')
                : t('audioMixer.channelMap.videoNote')}
            </p>

            {issues.length > 0 && (
              <ul className="flex flex-col gap-0.5 text-destructive" role="alert">
                {issues.map((issue, i) => (
                  <li key={i}>{issueText(issue)}</li>
                ))}
              </ul>
            )}
          </div>
        )}

        <DialogFooter>
          <Button variant="outline" onClick={close} disabled={busy}>
            {t('audioMixer.channelMap.cancel')}
          </Button>
          <Button
            onClick={() => void apply()}
            disabled={busy || channelCount === null || issues.length > 0}
          >
            {t('audioMixer.channelMap.apply')}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
})
