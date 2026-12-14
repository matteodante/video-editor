import type { EditorCommand } from '@editor/host-bridge'
import type { AudioItem, CompositionItem, TimelineItem, TimelineTrack } from '@/types/timeline'
import { repairTransitions } from '../../utils/transition-auto-repair'
import {
  createClassicTrack,
  findNearestTrackByKind,
  getAdjacentTrackOrder,
  getTrackKind,
  type TrackKind,
} from '../../utils/classic-tracks'
import { mapSourceWindowOverlap, timelineToSourceFrames } from '../../utils/source-calculations'
import { useItemsStore } from '../items-store'
import { useTransitionsStore } from '../transitions-store'
import { useKeyframesStore } from '../keyframes-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { useCompositionsStore } from '../compositions-store'
import { getActiveSessionCompositionId } from '../session-store'
import { useSelectionStore } from '@/shared/state/selection'
import { DEFAULT_TRACK_HEIGHT } from '../../constants'
import {
  getLinkedCompositionAudioCompanion,
  getLinkedCompositionVisualCompanion,
  isCompositionAudioItem,
} from '@/shared/utils/linked-media'
import {
  applyTransitionRepairs,
  serializeItemKeyframesForSession,
  serializeItemsForSession,
  serializeTracksForSession,
  submitTyped,
  transitionToNewSpec,
} from './shared'
import {
  getCompoundClipDeletionImpact,
  getTrackKindForSelectedItems,
} from './composition-lifecycle-actions'

function mapRestoredTrackGroup(params: {
  subTracks: TimelineTrack[]
  subItems: TimelineItem[]
  anchorTrackId: string | null
  kind: TrackKind
  compFrom: number
  existingTracks: TimelineTrack[]
  currentItems: TimelineItem[]
  trackIdMapping: Map<string, string>
  newTracks: TimelineTrack[]
}): void {
  const {
    subTracks,
    subItems,
    anchorTrackId,
    kind,
    compFrom,
    existingTracks,
    currentItems,
    trackIdMapping,
    newTracks,
  } = params
  if (subTracks.length === 0 || !anchorTrackId) return

  const sortedSubTracks = [...subTracks].sort(
    (left, right) => (left.order ?? 0) - (right.order ?? 0),
  )
  const anchorTrack = [...existingTracks, ...newTracks].find((track) => track.id === anchorTrackId)
  if (!anchorTrack) return

  const usedTrackIds = new Set<string>(trackIdMapping.values())
  const lastIdx = sortedSubTracks.length - 1
  trackIdMapping.set(sortedSubTracks[lastIdx]!.id, anchorTrackId)
  usedTrackIds.add(anchorTrackId)

  const candidatesAbove = [...existingTracks, ...newTracks]
    .filter((track) => track.id !== anchorTrackId && getTrackKind(track) === kind)
    .filter((track) => (track.order ?? 0) < (anchorTrack.order ?? 0))
    .sort((left, right) => (right.order ?? 0) - (left.order ?? 0))

  for (let i = lastIdx - 1; i >= 0; i -= 1) {
    const subTrack = sortedSubTracks[i]!
    const restoredRanges = subItems
      .filter((item) => item.trackId === subTrack.id)
      .map((item) => ({
        from: item.from + compFrom,
        end: item.from + compFrom + item.durationInFrames,
      }))

    let foundTrackId: string | null = null
    for (const candidate of candidatesAbove) {
      if (usedTrackIds.has(candidate.id)) continue

      const existingOnTrack = currentItems.filter((item) => item.trackId === candidate.id)
      const overlaps = existingOnTrack.some((existing) => {
        const existingEnd = existing.from + existing.durationInFrames
        return restoredRanges.some((range) => range.from < existingEnd && existing.from < range.end)
      })

      if (!overlaps) {
        foundTrackId = candidate.id
        usedTrackIds.add(candidate.id)
        break
      }
    }

    if (foundTrackId) {
      trackIdMapping.set(subTrack.id, foundTrackId)
      continue
    }

    const distanceFromBottom = lastIdx - i
    const newTrackId = crypto.randomUUID()
    trackIdMapping.set(subTrack.id, newTrackId)
    usedTrackIds.add(newTrackId)
    newTracks.push({
      ...subTrack,
      id: newTrackId,
      kind,
      order: (anchorTrack.order ?? 0) - distanceFromBottom * 0.01,
    })
  }
}

function mapSubCompItemToWrapperWindow(params: {
  subItem: TimelineItem
  wrapper: CompositionItem | (AudioItem & { compositionId: string })
  timelineFps: number
  subCompFps: number
}): TimelineItem | null {
  const { subItem, wrapper, timelineFps, subCompFps } = params
  const wrapperSourceStart = wrapper.sourceStart ?? wrapper.trimStart ?? 0
  const mapping = mapSourceWindowOverlap({
    itemStart: subItem.from,
    itemDuration: subItem.durationInFrames,
    wrapperDuration: wrapper.durationInFrames,
    wrapperSpeed: wrapper.speed,
    wrapperSourceFps: wrapper.sourceFps,
    wrapperSourceStart,
    wrapperSourceEnd: wrapper.sourceEnd,
    timelineFps,
    fallbackSourceFps: subCompFps,
  })

  if (!mapping) return null

  const mappedFrom = wrapper.from + mapping.mappedFrom
  const mappedItem: TimelineItem = {
    ...subItem,
    from: mappedFrom,
    durationInFrames: mapping.mappedDuration,
    speed: (subItem.speed ?? 1) * mapping.wrapperSpeed,
  }

  if (subItem.type === 'video' || subItem.type === 'audio' || subItem.type === 'composition') {
    const childSourceFps = subItem.sourceFps ?? subCompFps
    const childSpeed = subItem.speed ?? 1
    const nextSourceStart =
      (subItem.sourceStart ?? 0) +
      timelineToSourceFrames(mapping.clippedStartFrames, childSpeed, subCompFps, childSourceFps)

    mappedItem.sourceStart = nextSourceStart
    if (subItem.sourceEnd !== undefined) {
      mappedItem.sourceEnd = Math.max(
        nextSourceStart + 1,
        subItem.sourceEnd -
          timelineToSourceFrames(mapping.clippedEndFrames, childSpeed, subCompFps, childSourceFps),
      )
    }
  }

  return mappedItem
}

export function dissolvePreComp(compositionItemId: string): boolean {
  const { items, tracks } = useItemsStore.getState()
  const wrapperItem = items.find(
    (item) =>
      item.id === compositionItemId &&
      (item.type === 'composition' || isCompositionAudioItem(item)),
  )
  if (!wrapperItem) return false

  const compositionId = wrapperItem.compositionId
  if (!compositionId) return false
  const isAudioWrapper = isCompositionAudioItem(wrapperItem)

  const visualWrapper =
    wrapperItem.type === 'composition'
      ? wrapperItem
      : isAudioWrapper
        ? getLinkedCompositionVisualCompanion(items, wrapperItem)
        : null
  const audioWrapper =
    wrapperItem.type === 'composition'
      ? getLinkedCompositionAudioCompanion(items, wrapperItem)
      : isAudioWrapper
        ? wrapperItem
        : null

  const subComp = useCompositionsStore.getState().getComposition(compositionId)
  if (!subComp) return false

  const wrapperIds = [visualWrapper?.id, audioWrapper?.id].filter((id): id is string => !!id)
  const wrapperWindowAnchor = visualWrapper ?? audioWrapper
  if (!wrapperWindowAnchor) return false
  const compFrom = wrapperWindowAnchor.from
  const timelineFps = useTimelineSettingsStore.getState().fps

  let nextTracks = tracks

  const resolveAnchorTrackId = (
    wrapperTrackId: string | null,
    fallbackTrackId: string | null,
    kind: TrackKind,
    direction: 'above' | 'below',
  ): string | null => {
    if (wrapperTrackId) return wrapperTrackId
    if (!fallbackTrackId) return null

    const fallbackTrack = nextTracks.find((track) => track.id === fallbackTrackId) ?? null
    if (!fallbackTrack) return null

    const nearestTrack = findNearestTrackByKind({
      tracks: nextTracks,
      targetTrack: fallbackTrack,
      kind,
      direction,
    })
    if (nearestTrack) return nearestTrack.id

    const createdTrack = createClassicTrack({
      tracks: nextTracks,
      kind,
      order: getAdjacentTrackOrder(nextTracks, fallbackTrack, direction),
      height: fallbackTrack.height ?? DEFAULT_TRACK_HEIGHT,
    })
    nextTracks = [...nextTracks, createdTrack]
    return createdTrack.id
  }

  const sortedSubTracks = [...subComp.tracks].sort(
    (left, right) => (left.order ?? 0) - (right.order ?? 0),
  )
  const visualSubTracks = sortedSubTracks.filter((track) => {
    const trackItems = subComp.items.filter((item) => item.trackId === track.id)
    return getTrackKindForSelectedItems(track, trackItems) === 'video'
  })
  const audioSubTracks = sortedSubTracks.filter((track) => {
    const trackItems = subComp.items.filter((item) => item.trackId === track.id)
    return getTrackKindForSelectedItems(track, trackItems) === 'audio'
  })

  const visualAnchorTrackId = resolveAnchorTrackId(
    visualWrapper?.trackId ?? null,
    audioWrapper?.trackId ?? null,
    'video',
    'above',
  )
  const audioAnchorTrackId = resolveAnchorTrackId(
    audioWrapper?.trackId ?? null,
    visualWrapper?.trackId ?? null,
    'audio',
    'below',
  )

  const trackIdMapping = new Map<string, string>()
  const newTracks: TimelineTrack[] = []
  const currentItems = items.filter((item) => !wrapperIds.includes(item.id))

  mapRestoredTrackGroup({
    subTracks: visualSubTracks,
    subItems: subComp.items,
    anchorTrackId: visualAnchorTrackId,
    kind: 'video',
    compFrom,
    existingTracks: nextTracks,
    currentItems,
    trackIdMapping,
    newTracks,
  })
  mapRestoredTrackGroup({
    subTracks: audioSubTracks,
    subItems: subComp.items,
    anchorTrackId: audioAnchorTrackId,
    kind: 'audio',
    compFrom,
    existingTracks: nextTracks,
    currentItems,
    trackIdMapping,
    newTracks,
  })

  if (newTracks.length > 0) {
    nextTracks = [...nextTracks, ...newTracks]
  }
  const tracksChanged = nextTracks !== tracks

  const itemIdMapping = new Map<string, string>()
  const restoredItems: TimelineItem[] = subComp.items.flatMap((item) => {
    const mappedItem = mapSubCompItemToWrapperWindow({
      subItem: item,
      wrapper: wrapperWindowAnchor,
      timelineFps,
      subCompFps: subComp.fps,
    })
    if (!mappedItem) return []

    const newId = crypto.randomUUID()
    itemIdMapping.set(item.id, newId)
    return [
      {
        ...mappedItem,
        id: newId,
        trackId:
          trackIdMapping.get(item.trackId) ??
          visualAnchorTrackId ??
          audioAnchorTrackId ??
          item.trackId,
      },
    ]
  })

  const subTransitions = subComp.transitions ?? []
  const candidateRestoredTransitions = subTransitions.flatMap((t) => {
    const leftClipId = itemIdMapping.get(t.leftClipId)
    const rightClipId = itemIdMapping.get(t.rightClipId)
    if (!leftClipId || !rightClipId) return []

    return [
      {
        ...t,
        id: crypto.randomUUID(),
        leftClipId,
        rightClipId,
        trackId: trackIdMapping.get(t.trackId) ?? t.trackId,
      },
    ]
  })
  const repairedSubTransitions =
    candidateRestoredTransitions.length > 0
      ? (() => {
          const { valid, repaired } = repairTransitions(
            restoredItems.map((item) => item.id),
            [...currentItems, ...restoredItems],
            candidateRestoredTransitions,
            undefined,
            timelineFps,
          )
          return [...valid, ...repaired.map((r) => r.repaired)]
        })()
      : []

  const subKeyframes = subComp.keyframes ?? []
  const restoredKeyframes = subKeyframes.flatMap((kf) => {
    const mappedId = itemIdMapping.get(kf.itemId)
    if (!mappedId) return []
    return [{ ...kf, itemId: mappedId }]
  })

  const shouldDeleteComp =
    getCompoundClipDeletionImpact([compositionId]).totalReferenceCount <= wrapperIds.length

  const compId = getActiveSessionCompositionId()
  const commands: EditorCommand[] = []
  if (tracksChanged) {
    commands.push({
      op: 'setTracks',
      composition_id: compId,
      tracks_json: serializeTracksForSession(nextTracks),
    })
  }
  if (wrapperIds.length > 0) {
    commands.push({
      op: 'removeItems',
      composition_id: compId,
      item_ids: wrapperIds,
      repair_transitions: true,
    })
  }
  if (restoredItems.length > 0) {
    commands.push({
      op: 'upsertItems',
      composition_id: compId,
      items_json: serializeItemsForSession(restoredItems),
      repair_transitions: false,
    })
  }
  for (const transition of repairedSubTransitions) {
    commands.push({
      op: 'addTransition',
      composition_id: compId,
      transition: transitionToNewSpec(transition),
    })
  }
  for (const kf of restoredKeyframes) {
    commands.push({
      op: 'setItemKeyframes',
      composition_id: compId,
      item_id: kf.itemId,
      keyframes_json: serializeItemKeyframesForSession(kf),
    })
  }
  if (shouldDeleteComp) {
    commands.push({
      op: 'deleteComposition',
      id: compositionId,
    })
  }

  return submitTyped<boolean>('DISSOLVE_PRE_COMP', commands, {
    crossScope: shouldDeleteComp,
    payload: { compositionItemId },
    optimisticApply: () => {
      if (tracksChanged) {
        useItemsStore.getState().setTracks(nextTracks)
      }
      if (wrapperIds.length > 0) {
        useItemsStore.getState()._removeItems(wrapperIds)
      }
      if (restoredItems.length > 0) {
        useItemsStore.getState()._addItems(restoredItems)
      }
      applyTransitionRepairs(wrapperIds, new Set(wrapperIds))

      if (repairedSubTransitions.length > 0) {
        const currentTransitions = useTransitionsStore.getState().transitions
        useTransitionsStore
          .getState()
          .setTransitions([...currentTransitions, ...repairedSubTransitions])
      }

      if (restoredKeyframes.length > 0) {
        const currentKeyframes = useKeyframesStore.getState().keyframes
        useKeyframesStore.getState().setKeyframes([...currentKeyframes, ...restoredKeyframes])
      }

      if (shouldDeleteComp) {
        useCompositionsStore.getState().removeComposition(compositionId)
      }

      useSelectionStore.getState().selectItems(restoredItems.map((i) => i.id))
      useTimelineSettingsStore.getState().markDirty()
      return true
    },
  })
}
