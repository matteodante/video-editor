import type {
  EditorCommand,
  RateStretchRippleModeCommand,
  RateStretchTargetCommand,
} from '@editor/host-bridge'
import type {
  AudioItem,
  CompositionItem,
  TimelineItem,
  TimelineTrack,
  VideoItem,
} from '@/types/timeline'
import type { ItemKeyframes } from '@/types/keyframe'
import { useCompositionsStore, type SubComposition } from '../../compositions-store'
import { useCompositionNavigationStore } from '../../composition-navigation-store'
import { useKeyframesStore } from '../../keyframes-store'
import { getSynchronizedLinkedItemsForEdit } from '../linked-edit'
import { serializeItemPatchesForSession, type ItemPatchEntry } from '../shared'
import { expandItemIdsWithAttachedCaptions, getLinkedItemIds } from '../../../utils/linked-items'
import { sourceToTimelineFrames, timelineToSourceFrames } from '../../../utils/source-calculations'

const SPEED_TOLERANCE = 0.01
const DURATION_MATCH_TOLERANCE_FRAMES = 2
const MIN_SPEED = 0.1
const MAX_SPEED = 10.0

type KeyframesLookup =
  | ReadonlyMap<string, ItemKeyframes | null | undefined>
  | Record<string, ItemKeyframes | undefined>

export interface SingleVideoMotionDelegate {
  readonly composition: SubComposition
  readonly videoItem: VideoItem
}

function readItemKeyframes(
  lookup: KeyframesLookup,
  itemId: string,
): ItemKeyframes | null | undefined {
  if (lookup instanceof Map) return lookup.get(itemId)
  return (lookup as Record<string, ItemKeyframes | undefined>)[itemId]
}

export function hasActiveTimeRemapOnItem(
  item: TimelineItem,
  keyframesByItemId: KeyframesLookup,
): boolean {
  if (item.type !== 'composition') return false
  if (item.timeRemap !== undefined) return true
  const entry = readItemKeyframes(keyframesByItemId, item.id)
  return Boolean(
    entry?.properties.some((prop) => prop.property === 'timeRemap' && prop.keyframes.length > 0),
  )
}

export function findSoleVisualVideoInComposition(
  items: readonly TimelineItem[],
): VideoItem | null {
  let sole: VideoItem | null = null
  for (const item of items) {
    if (item.type === 'audio') continue
    if (item.type !== 'video' || sole !== null) return null
    sole = item
  }
  return sole
}

export function resolveSingleVideoMotionDelegate(
  item: TimelineItem,
  compositionById: Record<string, SubComposition>,
  keyframesByItemId: KeyframesLookup,
): SingleVideoMotionDelegate | null {
  if (item.type !== 'composition') return null
  const composition = compositionById[item.compositionId]
  if (!composition || composition.editorKind !== 'composite-2d') return null
  if (hasActiveTimeRemapOnItem(item, keyframesByItemId)) return null
  if (Math.abs((item.speed ?? 1) - 1) > SPEED_TOLERANCE) return null
  const videoItem = findSoleVisualVideoInComposition(composition.items)
  if (!videoItem) return null
  return { composition, videoItem }
}

export function resolveEffectiveItemSpeed(
  item: TimelineItem,
  compositionById: Record<string, SubComposition>,
  keyframesByItemId: KeyframesLookup,
): number {
  const delegate = resolveSingleVideoMotionDelegate(item, compositionById, keyframesByItemId)
  if (delegate) return delegate.videoItem.speed ?? 1
  return item.speed ?? 1
}

export function clampPlaybackSpeed(speed: number): number {
  const rounded = Math.round(speed * 100) / 100
  return Math.max(MIN_SPEED, Math.min(MAX_SPEED, rounded))
}

export function computeSpeedTargetDuration(
  item: VideoItem | AudioItem | CompositionItem,
  newSpeed: number,
  fps: number,
): number {
  const currentSpeed = item.speed || 1
  const sourceFps = item.sourceFps ?? fps
  const effectiveSourceFrames =
    item.sourceEnd !== undefined && item.sourceStart !== undefined
      ? item.sourceEnd - item.sourceStart
      : timelineToSourceFrames(item.durationInFrames, currentSpeed, fps, sourceFps)
  return Math.max(
    1,
    Math.round(sourceToTimelineFrames(effectiveSourceFrames, newSpeed, sourceFps, fps)),
  )
}

function resolveNextCompositionDuration(
  currentCompDuration: number,
  oldVideoEnd: number,
  newVideoEnd: number,
): number {
  const matchesOldEnd = Math.abs(currentCompDuration - oldVideoEnd) <= DURATION_MATCH_TOLERANCE_FRAMES
  if (matchesOldEnd || newVideoEnd > currentCompDuration) {
    return Math.max(1, Math.round(newVideoEnd))
  }
  return currentCompDuration
}

function lockedTrackIdSet(tracks: readonly TimelineTrack[]): Set<string> {
  return new Set(tracks.filter((track) => track.locked).map((track) => track.id))
}

interface PrimaryWrapperOverride {
  readonly itemId: string
  readonly newFrom: number
  readonly linkedIds: ReadonlySet<string>
}

export function buildCompositionWrapperDurationPatches(params: {
  rootItems: readonly TimelineItem[]
  rootTracks: readonly TimelineTrack[]
  compositionId: string
  oldCompDuration: number
  nextCompDuration: number
  rippleMode: RateStretchRippleModeCommand
  primaryWrapperOverride?: PrimaryWrapperOverride
}): ItemPatchEntry[] {
  const {
    rootItems,
    rootTracks,
    compositionId,
    oldCompDuration,
    nextCompDuration,
    rippleMode,
    primaryWrapperOverride,
  } = params
  const wrappers = rootItems.filter(
    (item) =>
      item.compositionId === compositionId &&
      (item.type === 'composition' || item.type === 'audio'),
  )
  if (wrappers.length === 0) return []

  const lockedTracks = lockedTrackIdSet(rootTracks)
  const wrapperIds = new Set(wrappers.map((item) => item.id))
  const patchesById = new Map<string, ItemPatchEntry>()
  const endShiftsByTrack = new Map<string, { oldEnd: number; nextEnd: number; delta: number }>()

  for (const wrapper of wrappers) {
    const wSpeed =
      typeof wrapper.speed === 'number' && Number.isFinite(wrapper.speed) && wrapper.speed > 0
        ? wrapper.speed
        : 1
    const wSourceStart =
      typeof wrapper.sourceStart === 'number' && Number.isFinite(wrapper.sourceStart)
        ? wrapper.sourceStart
        : 0
    const clampedSourceStart = Math.min(wSourceStart, Math.max(0, nextCompDuration - 1))
    const oldFullDur = Math.max(1, Math.round(Math.max(1, oldCompDuration - wSourceStart) / wSpeed))
    const newFullDur = Math.max(
      1,
      Math.round(Math.max(1, nextCompDuration - clampedSourceStart) / wSpeed),
    )
    const wasUntrimmed =
      Math.abs(wrapper.durationInFrames - oldFullDur) <= DURATION_MATCH_TOLERANCE_FRAMES
    const nextDuration = wasUntrimmed
      ? newFullDur
      : Math.min(wrapper.durationInFrames, newFullDur)
    const isOverridden =
      primaryWrapperOverride !== undefined &&
      (wrapper.id === primaryWrapperOverride.itemId ||
        primaryWrapperOverride.linkedIds.has(wrapper.id))
    const nextFrom = isOverridden
      ? Math.max(0, Math.round(primaryWrapperOverride.newFrom))
      : wrapper.from

    const patch: ItemPatchEntry = {
      id: wrapper.id,
      durationInFrames: nextDuration,
      sourceDuration: nextCompDuration,
      ...(clampedSourceStart !== wSourceStart ? { sourceStart: clampedSourceStart } : {}),
      ...(nextFrom !== wrapper.from ? { from: nextFrom } : {}),
    }
    patchesById.set(wrapper.id, patch)

    const oldEnd = wrapper.from + wrapper.durationInFrames
    const nextEnd = nextFrom + nextDuration
    const delta = nextEnd - oldEnd
    if (delta !== 0 && !lockedTracks.has(wrapper.trackId)) {
      const existing = endShiftsByTrack.get(wrapper.trackId)
      if (!existing || Math.abs(delta) > Math.abs(existing.delta)) {
        endShiftsByTrack.set(wrapper.trackId, { oldEnd, nextEnd, delta })
      }
    }
  }

  const shiftedIds = new Set<string>()
  const mutableRootItems = [...rootItems]
  for (const [trackId, shift] of endShiftsByTrack) {
    const shouldRipple =
      rippleMode === 'always'
        ? shift.delta !== 0
        : rippleMode === 'growthOnly'
          ? shift.delta > 0
          : shift.delta > 0 &&
            rootItems.some(
              (other) =>
                other.trackId === trackId &&
                !wrapperIds.has(other.id) &&
                other.from >= shift.oldEnd &&
                other.from < shift.nextEnd,
            )
    if (!shouldRipple) continue

    for (const other of rootItems) {
      if (other.trackId !== trackId || wrapperIds.has(other.id) || other.from < shift.oldEnd) {
        continue
      }
      const groupIds = [
        other.id,
        ...expandItemIdsWithAttachedCaptions(mutableRootItems, getLinkedItemIds(mutableRootItems, other.id)),
      ]
      for (const candidateId of groupIds) {
        if (wrapperIds.has(candidateId) || shiftedIds.has(candidateId)) continue
        const candidate = rootItems.find((entry) => entry.id === candidateId)
        if (!candidate || lockedTracks.has(candidate.trackId)) continue
        shiftedIds.add(candidateId)
        patchesById.set(candidateId, {
          id: candidateId,
          from: Math.max(0, Math.round(candidate.from + shift.delta)),
        })
      }
    }
  }

  return [...patchesById.values()]
}

function mergePatchEntries(
  base: Map<string, ItemPatchEntry>,
  incoming: readonly ItemPatchEntry[],
): void {
  for (const entry of incoming) {
    const prev = base.get(entry.id)
    base.set(entry.id, prev ? { ...prev, ...entry } : entry)
  }
}

export interface MotionSyncedRateStretchPlan {
  readonly command: EditorCommand
  readonly nextActiveCompositionDuration?: number
}

export function buildMotionSyncedRateStretchCommand(params: {
  activeCompId: string | null
  items: readonly TimelineItem[]
  tracks: readonly TimelineTrack[]
  targets: readonly RateStretchTargetCommand[]
  rippleMode: RateStretchRippleModeCommand
  linkedEnabled: boolean
  lockedTrackIds: readonly string[]
}): MotionSyncedRateStretchPlan {
  const { activeCompId, items, tracks, targets, rippleMode, linkedEnabled, lockedTrackIds } = params
  const mutableItems = [...items]
  const resolveTargetLinks = (target: RateStretchTargetCommand): RateStretchTargetCommand => {
    if (target.linked_item_ids !== undefined) return target
    const synced = getSynchronizedLinkedItemsForEdit(mutableItems, target.item_id, linkedEnabled)
    return {
      ...target,
      linked_item_ids: synced.filter((item) => item.id !== target.item_id).map((item) => item.id),
    }
  }

  if (activeCompId !== null) {
    const resolvedTargets = targets.map(resolveTargetLinks)
    const activeComp = useCompositionsStore.getState().compositionById[activeCompId]
    const soleVideo =
      activeComp?.editorKind === 'composite-2d'
        ? findSoleVisualVideoInComposition(items)
        : null
    const videoTarget = soleVideo
      ? resolvedTargets.find((target) => target.item_id === soleVideo.id)
      : undefined
    if (activeComp && soleVideo && videoTarget) {
      const oldVideoEnd = soleVideo.from + soleVideo.durationInFrames
      const newVideoEnd = Math.max(1, Math.round(videoTarget.new_from + videoTarget.new_duration))
      const nextCompDuration = resolveNextCompositionDuration(
        activeComp.durationInFrames,
        oldVideoEnd,
        newVideoEnd,
      )
      if (nextCompDuration !== activeComp.durationInFrames) {
        const commands: EditorCommand[] = [
          {
            op: 'rateStretch',
            composition_id: activeCompId,
            targets: resolvedTargets,
            ripple_mode: rippleMode,
            locked_track_ids: lockedTrackIds,
          },
          {
            op: 'updateComposition',
            id: activeCompId,
            composition_id: activeCompId,
            duration_in_frames: nextCompDuration,
          },
        ]
        const nav = useCompositionNavigationStore.getState()
        const rootHolder = nav.mainHolder ?? nav.stashStack[0] ?? null
        if (rootHolder) {
          const rootPatches = buildCompositionWrapperDurationPatches({
            rootItems: rootHolder.items,
            rootTracks: rootHolder.tracks,
            compositionId: activeCompId,
            oldCompDuration: activeComp.durationInFrames,
            nextCompDuration,
            rippleMode: 'growthOnly',
          })
          if (rootPatches.length > 0) {
            commands.push({
              op: 'patchItems',
              composition_id: null,
              patches_json: serializeItemPatchesForSession(rootPatches),
              repair_transitions: false,
            })
          }
        }
        return {
          command: {
            op: 'batch',
            composition_id: activeCompId,
            cross_scope: true,
            commands,
          },
          nextActiveCompositionDuration: nextCompDuration,
        }
      }
    }
    return {
      command: {
        op: 'rateStretch',
        composition_id: activeCompId,
        targets: resolvedTargets,
        ripple_mode: rippleMode,
        locked_track_ids: lockedTrackIds,
      },
    }
  }

  const compositionById = useCompositionsStore.getState().compositionById
  const keyframesByItemId = useKeyframesStore.getState().keyframesByItemId
  const delegated: Array<{
    item: CompositionItem
    target: RateStretchTargetCommand
    delegate: SingleVideoMotionDelegate
  }> = []
  const delegatedCompIds = new Set<string>()
  const directCandidates: RateStretchTargetCommand[] = []

  for (const target of targets) {
    const item = items.find((candidate) => candidate.id === target.item_id)
    if (item && item.type === 'composition') {
      const delegate = resolveSingleVideoMotionDelegate(item, compositionById, keyframesByItemId)
      if (delegate) {
        delegated.push({ item, target, delegate })
        delegatedCompIds.add(delegate.composition.id)
        continue
      }
    }
    directCandidates.push(target)
  }

  if (delegated.length === 0) {
    return {
      command: {
        op: 'rateStretch',
        composition_id: undefined,
        targets: directCandidates.map(resolveTargetLinks),
        ripple_mode: rippleMode,
        locked_track_ids: lockedTrackIds,
      },
    }
  }

  const commands: EditorCommand[] = []
  const rootPatchesById = new Map<string, ItemPatchEntry>()
  const processedCompIds = new Set<string>()

  for (const entry of delegated) {
    const { item, target, delegate } = entry
    const { composition, videoItem } = delegate
    if (processedCompIds.has(composition.id)) continue
    processedCompIds.add(composition.id)

    const clampedSpeed = clampPlaybackSpeed(target.new_speed)
    const newInnerDuration = computeSpeedTargetDuration(videoItem, clampedSpeed, composition.fps)
    const innerLinked = getSynchronizedLinkedItemsForEdit(
      composition.items,
      videoItem.id,
      linkedEnabled,
    )
      .filter((candidate) => candidate.id !== videoItem.id)
      .map((candidate) => candidate.id)
    const innerLockedTracks = composition.tracks
      .filter((track) => track.locked)
      .map((track) => track.id)

    commands.push({
      op: 'rateStretch',
      composition_id: composition.id,
      targets: [
        {
          item_id: videoItem.id,
          new_from: Math.max(0, Math.round(videoItem.from)),
          new_duration: newInnerDuration,
          new_speed: clampedSpeed,
          linked_item_ids: innerLinked,
          keep_speed_curve: target.keep_speed_curve === true,
        },
      ],
      ripple_mode: rippleMode,
      locked_track_ids: innerLockedTracks,
    })

    const oldVideoEnd = videoItem.from + videoItem.durationInFrames
    const newVideoEnd = Math.max(1, Math.round(videoItem.from) + newInnerDuration)
    const nextCompDuration = resolveNextCompositionDuration(
      composition.durationInFrames,
      oldVideoEnd,
      newVideoEnd,
    )

    if (nextCompDuration !== composition.durationInFrames) {
      commands.push({
        op: 'updateComposition',
        id: composition.id,
        composition_id: null,
        duration_in_frames: nextCompDuration,
      })
    }

    const syncedRootLinks = new Set(
      target.linked_item_ids ??
        getSynchronizedLinkedItemsForEdit(mutableItems, item.id, linkedEnabled)
          .filter((candidate) => candidate.id !== item.id)
          .map((candidate) => candidate.id),
    )
    const hasFromOverride = Math.round(target.new_from) !== Math.round(item.from)
    if (nextCompDuration !== composition.durationInFrames || hasFromOverride) {
      const patches = buildCompositionWrapperDurationPatches({
        rootItems: items,
        rootTracks: tracks,
        compositionId: composition.id,
        oldCompDuration: composition.durationInFrames,
        nextCompDuration,
        rippleMode,
        ...(hasFromOverride
          ? {
              primaryWrapperOverride: {
                itemId: item.id,
                newFrom: target.new_from,
                linkedIds: syncedRootLinks,
              },
            }
          : {}),
      })
      mergePatchEntries(rootPatchesById, patches)
    }
  }

  if (rootPatchesById.size > 0) {
    commands.push({
      op: 'patchItems',
      composition_id: null,
      patches_json: serializeItemPatchesForSession([...rootPatchesById.values()]),
      repair_transitions: false,
    })
  }

  const remainingDirect = directCandidates
    .filter((target) => {
      const candidate = items.find((entry) => entry.id === target.item_id)
      return !(candidate?.compositionId && delegatedCompIds.has(candidate.compositionId))
    })
    .map(resolveTargetLinks)

  if (remainingDirect.length > 0) {
    commands.push({
      op: 'rateStretch',
      composition_id: null,
      targets: remainingDirect,
      ripple_mode: rippleMode,
      locked_track_ids: lockedTrackIds,
    })
  }

  return {
    command: {
      op: 'batch',
      composition_id: null,
      cross_scope: true,
      commands,
    },
  }
}
