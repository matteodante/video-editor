import type { Project, ProjectTimeline } from '@/types/project'
import { DEFAULT_TRACK_HEIGHT, DEFAULT_FPS } from '@/shared/timeline/defaults'
import { normalizeAudioEqSettings } from '@/shared/utils/audio-eq'
import { applyOptionalClamps } from '@/shared/timeline/item-clamps'
import { sanitizeTextMotion } from './sanitize-text-motion'
import type { ProjectWarning } from './types'

function normalizeTrack(
  track: ProjectTimeline['tracks'][number],
  index: number,
): ProjectTimeline['tracks'][number] {
  const normalizedVolume = track.volume
  const normalizedKind = track.kind === 'video' || track.kind === 'audio' ? track.kind : undefined
  return {
    ...track,
    height: DEFAULT_TRACK_HEIGHT,
    locked: track.locked ?? false,
    syncLock: track.syncLock ?? true,
    visible: track.visible ?? true,
    muted: track.muted ?? false,
    solo: track.solo ?? false,
    volume: normalizedVolume === undefined ? 0 : Math.max(-60, Math.min(12, normalizedVolume)),
    audioEq: normalizeAudioEqSettings(track.audioEq),
    kind: normalizedKind,
    order: track.order ?? index,
  }
}

function normalizeItem(
  item: ProjectTimeline['items'][number],
  warnings?: ProjectWarning[],
  compositionId?: string,
): ProjectTimeline['items'][number] {
  const normalized = { ...item }

  normalized.from = Math.max(0, Math.round(normalized.from ?? 0))
  normalized.durationInFrames = Math.max(1, Math.round(normalized.durationInFrames ?? 1))

  if (normalized.type === 'shape' && !(normalized as { shapeType?: unknown }).shapeType) {
    warnings?.push({
      code: 'SHAPE_MISSING_TYPE',
      message: `Shape item "${normalized.id}" has no "shapeType" (e.g. 'rectangle') and will not render`,
      itemIds: [normalized.id],
      trackId: normalized.trackId,
      compositionId,
    })
  }

  applyOptionalClamps(normalized as Record<string, unknown>)

  if (normalized.textMotion !== undefined) {
    normalized.textMotion = sanitizeTextMotion(normalized.textMotion)
  }

  if (normalized.speed !== undefined) {
    normalized.speed = Math.max(0.1, Math.min(10.0, normalized.speed))
  }

  if (normalized.volume !== undefined) {
    normalized.volume = Math.max(-60, Math.min(12, normalized.volume))
  }

  if (normalized.fadeIn !== undefined) {
    normalized.fadeIn = Math.max(0, normalized.fadeIn)
  }
  if (normalized.fadeOut !== undefined) {
    normalized.fadeOut = Math.max(0, normalized.fadeOut)
  }
  if (normalized.audioFadeIn !== undefined) {
    normalized.audioFadeIn = Math.max(0, normalized.audioFadeIn)
  }
  if (normalized.audioFadeOut !== undefined) {
    normalized.audioFadeOut = Math.max(0, normalized.audioFadeOut)
  }

  if (normalized.transform) {
    normalized.transform = {
      ...normalized.transform,
      rotation:
        normalized.transform.rotation !== undefined
          ? ((normalized.transform.rotation % 360) + 360) % 360
          : undefined,
      anchorX: normalized.transform.anchorX,
      anchorY: normalized.transform.anchorY,
      flipHorizontal:
        normalized.transform.flipHorizontal !== undefined
          ? !!normalized.transform.flipHorizontal
          : undefined,
      flipVertical:
        normalized.transform.flipVertical !== undefined
          ? !!normalized.transform.flipVertical
          : undefined,
      opacity:
        normalized.transform.opacity !== undefined
          ? Math.max(0, Math.min(1, normalized.transform.opacity))
          : undefined,
      cornerRadius:
        normalized.transform.cornerRadius !== undefined
          ? Math.max(0, normalized.transform.cornerRadius)
          : undefined,
    }
  }

  return normalized
}

function normalizeTransition(
  transition: NonNullable<ProjectTimeline['transitions']>[number],
): NonNullable<ProjectTimeline['transitions']>[number] {
  const timing =
    (transition.timing as string | undefined) === 'spring' ? 'linear' : transition.timing

  return {
    ...transition,
    durationInFrames: Math.max(1, Math.round(transition.durationInFrames)),
    timing: timing ?? 'linear',
  }
}

function flattenTrackGroups(tracks: ProjectTimeline['tracks']): ProjectTimeline['tracks'] {
  return tracks
    .filter((track) => !track.isGroup)
    .map((track) => ({
      ...track,
      parentTrackId: undefined,
      isGroup: undefined,
      isCollapsed: undefined,
    }))
    .sort((a, b) => a.order - b.order)
}

function buildTransitionPairs(
  transitions?: NonNullable<ProjectTimeline['transitions']>,
): Set<string> {
  const pairs = new Set<string>()
  if (!transitions) return pairs
  for (const t of transitions) {
    pairs.add(`${t.leftClipId}:${t.rightClipId}`)
    pairs.add(`${t.rightClipId}:${t.leftClipId}`)
  }
  return pairs
}

function repairOverlappingItems(
  items: ProjectTimeline['items'],
  transitions?: NonNullable<ProjectTimeline['transitions']>,
  warnings?: ProjectWarning[],
  compositionId?: string,
): ProjectTimeline['items'] {
  const transitionPairs = buildTransitionPairs(transitions)

  const byTrack = new Map<
    string,
    Array<{ index: number; item: ProjectTimeline['items'][number] }>
  >()
  for (let i = 0; i < items.length; i++) {
    const item = items[i]!
    let group = byTrack.get(item.trackId)
    if (!group) {
      group = []
      byTrack.set(item.trackId, group)
    }
    group.push({ index: i, item })
  }

  const repaired = [...items]

  for (const [, group] of byTrack) {
    group.sort((a, b) => a.item.from - b.item.from)

    for (let i = 0; i < group.length; i++) {
      const current = group[i]!
      const currentEnd = current.item.from + current.item.durationInFrames

      for (let j = i + 1; j < group.length; j++) {
        const next = group[j]!
        if (next.item.from >= currentEnd) break

        const pairKey = `${current.item.id}:${next.item.id}`
        if (transitionPairs.has(pairKey)) continue

        warnings?.push({
          code: 'TRACK_OVERLAP_REPAIRED',
          message:
            `Items "${current.item.id}" and "${next.item.id}" overlap on track ` +
            `"${current.item.trackId}" (frames ${next.item.from}-${currentEnd}); ` +
            `"${next.item.id}" was shifted to frame ${currentEnd}`,
          itemIds: [current.item.id, next.item.id],
          trackId: current.item.trackId,
          compositionId,
        })
        const repairedItem = { ...next.item, from: currentEnd }
        repaired[next.index] = repairedItem
        next.item = repairedItem
      }
    }
  }

  return repaired
}

function normalizeTimeline(
  timeline: ProjectTimeline,
  warnings?: ProjectWarning[],
): ProjectTimeline {
  const normalizedTracks = flattenTrackGroups(
    timeline.tracks.map((track, index) => normalizeTrack(track, index)),
  )

  const normalizedItems = timeline.items.map((item) => normalizeItem(item, warnings))
  const normalizedTransitions = timeline.transitions?.map(normalizeTransition)

  const validSequenceIds = new Set(
    (timeline.compositions ?? [])
      .filter((comp) => comp.editorKind !== 'composite-2d')
      .map((comp) => comp.id),
  )
  const normalizedTopLevelSequenceIds = timeline.topLevelSequenceIds
    ? [...new Set(timeline.topLevelSequenceIds.filter((id) => validSequenceIds.has(id)))]
    : undefined

  return {
    ...timeline,
    topLevelSequenceIds: normalizedTopLevelSequenceIds,
    tracks: normalizedTracks,
    busAudioEq: normalizeAudioEqSettings(timeline.busAudioEq),
    items: repairOverlappingItems(normalizedItems, normalizedTransitions, warnings),
    transitions: normalizedTransitions,
    compositions: timeline.compositions?.map((comp) => {
      const compItems = comp.items.map((item) => normalizeItem(item, warnings, comp.id))
      const compTransitions = comp.transitions?.map(normalizeTransition)
      return {
        ...comp,
        editorKind: comp.editorKind === 'composite-2d' ? 'composite-2d' : 'sequence',
        tracks: flattenTrackGroups(comp.tracks.map((track, index) => normalizeTrack(track, index))),
        busAudioEq: normalizeAudioEqSettings(comp.busAudioEq),
        items: repairOverlappingItems(compItems, compTransitions, warnings, comp.id),
        transitions: compTransitions,
      }
    }),
    currentFrame: Math.max(0, Math.floor(timeline.currentFrame ?? 0)),
    zoomLevel: Math.max(0.01, timeline.zoomLevel ?? 1),
    scrollPosition: Math.max(0, timeline.scrollPosition ?? 0),
  }
}

function normalizeMetadata(metadata: Project['metadata']): Project['metadata'] {
  return {
    ...metadata,
    width: Math.max(1, metadata.width),
    height: Math.max(1, metadata.height),
    fps: Math.max(1, Math.min(240, metadata.fps ?? DEFAULT_FPS)),
  }
}

export function normalizeProject(project: Project, warnings?: ProjectWarning[]): Project {
  const normalized: Project = {
    ...project,
    metadata: normalizeMetadata(project.metadata),
  }

  if (normalized.timeline) {
    normalized.timeline = normalizeTimeline(normalized.timeline, warnings)
  }

  return normalized
}

export function didNormalizationChange(original: Project, normalized: Project): boolean {
  return JSON.stringify(original) !== JSON.stringify(normalized)
}
