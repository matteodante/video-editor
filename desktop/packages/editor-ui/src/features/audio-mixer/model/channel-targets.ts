import type { EditorCommand } from '@editor/host-bridge'

/** The engine maps source channels 0..63 (`MAX_SOURCE_CHANNELS`). */
export const MAX_MAPPABLE_CHANNELS = 64

export type TrackChoice = { kind: 'existing'; trackId: string } | { kind: 'new'; name: string }

/** One row of the dialog: a mono channel or a stereo pair (0-based) onto a track. */
export interface ChannelTargetDraft {
  key: string
  channels: number[]
  track: TrackChoice
}

export type TargetIssue =
  | { kind: 'noTargets' }
  | { kind: 'channelCount'; key: string }
  | { kind: 'channelRange'; key: string; channel: number }
  | { kind: 'emptyName'; key: string }
  | { kind: 'unknownTrack'; key: string }
  | { kind: 'sharedTrack'; key: string }
  | { kind: 'busyTrack'; key: string }

interface PresetOptions {
  /** The track the first target keeps (an audio clip stays on its own track); absent for a video clip. */
  firstTrackId?: string
  /** The name of the n-th new track the preset creates (0-based). */
  newTrackName: (n: number) => string
  createKey: () => string
}

function presetDrafts(groups: number[][], options: PresetOptions): ChannelTargetDraft[] {
  let created = 0
  return groups.map((channels, i) => ({
    key: options.createKey(),
    channels,
    track:
      i === 0 && options.firstTrackId
        ? { kind: 'existing', trackId: options.firstTrackId }
        : { kind: 'new', name: options.newTrackName(created++) },
  }))
}

/** Every source channel onto its own mono track. */
export function eachChannelMono(count: number, options: PresetOptions): ChannelTargetDraft[] {
  const channels = Math.min(count, MAX_MAPPABLE_CHANNELS)
  return presetDrafts(
    Array.from({ length: channels }, (_, c) => [c]),
    options,
  )
}

/** Channels 1+2, 3+4, … onto stereo tracks; an odd last channel onto a mono track. */
export function stereoPairs(count: number, options: PresetOptions): ChannelTargetDraft[] {
  const channels = Math.min(count, MAX_MAPPABLE_CHANNELS)
  const groups: number[][] = []
  for (let c = 0; c < channels; c += 2) {
    groups.push(c + 1 < channels ? [c, c + 1] : [c])
  }
  return presetDrafts(groups, options)
}

/**
 * What stops the drafts from being sent, in row order; empty when they are valid. Every target is a clip
 * over the source's span, so two targets cannot share a track, nor go to a track with a clip there
 * (`busyTrackIds`).
 */
export function validateTargets(
  drafts: readonly ChannelTargetDraft[],
  sourceChannels: number,
  trackIds: ReadonlySet<string>,
  busyTrackIds: ReadonlySet<string> = new Set(),
): TargetIssue[] {
  if (drafts.length === 0) return [{ kind: 'noTargets' }]
  const limit = Math.min(sourceChannels, MAX_MAPPABLE_CHANNELS)
  const issues: TargetIssue[] = []
  const used = new Set<string>()
  for (const draft of drafts) {
    if (draft.channels.length < 1 || draft.channels.length > 2) {
      issues.push({ kind: 'channelCount', key: draft.key })
    }
    const outOfRange = draft.channels.find((c) => !Number.isInteger(c) || c < 0 || c >= limit)
    if (outOfRange !== undefined) {
      issues.push({ kind: 'channelRange', key: draft.key, channel: outOfRange })
    }
    if (draft.track.kind === 'new' && draft.track.name.trim() === '') {
      issues.push({ kind: 'emptyName', key: draft.key })
    }
    if (draft.track.kind === 'existing') {
      const id = draft.track.trackId
      if (!trackIds.has(id)) issues.push({ kind: 'unknownTrack', key: draft.key })
      else if (used.has(id)) issues.push({ kind: 'sharedTrack', key: draft.key })
      else if (busyTrackIds.has(id)) issues.push({ kind: 'busyTrack', key: draft.key })
      used.add(id)
    }
  }
  return issues
}

export interface ChannelMapPlan {
  command: Extract<EditorCommand, { op: 'mapClipChannels' }>
  /** Tracks the engine creates, with the names the timeline shows. */
  newTracks: { id: string; name: string }[]
  /** Audio clips the engine creates. */
  newItemIds: string[]
}

/**
 * The `mapClipChannels` command for valid drafts. An audio clip keeps the first target itself; a video
 * clip mutes its embedded audio and every target becomes a new audio clip, which needs an id.
 */
export function buildChannelMapPlan(params: {
  itemId: string
  itemType: 'audio' | 'video'
  compositionId: string | null
  drafts: readonly ChannelTargetDraft[]
  createTrackId: () => string
  createItemId: () => string
}): ChannelMapPlan {
  const newTracks: ChannelMapPlan['newTracks'] = []
  const newItemIds: string[] = []
  const targets = params.drafts.map((draft, i) => {
    let trackId: string
    if (draft.track.kind === 'existing') {
      trackId = draft.track.trackId
    } else {
      trackId = params.createTrackId()
      newTracks.push({ id: trackId, name: draft.track.name.trim() })
    }
    const keepsItem = params.itemType === 'audio' && i === 0
    if (keepsItem) return { channels: [...draft.channels], trackId }
    const newItemId = params.createItemId()
    newItemIds.push(newItemId)
    return { channels: [...draft.channels], trackId, newItemId }
  })
  return {
    command: {
      op: 'mapClipChannels',
      composition_id: params.compositionId,
      item_id: params.itemId,
      targets,
    },
    newTracks,
    newItemIds,
  }
}
