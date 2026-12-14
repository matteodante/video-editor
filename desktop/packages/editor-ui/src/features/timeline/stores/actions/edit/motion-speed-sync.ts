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
import type { Transition } from '@/types/transition'
import { useCompositionsStore, type SubComposition } from '../../compositions-store'
import { useCompositionNavigationStore } from '../../composition-navigation-store'
import { useKeyframesStore } from '../../keyframes-store'
import { useTimelineSettingsStore } from '../../timeline-settings-store'
import { useTransitionsStore } from '../../transitions-store'
import { getSynchronizedLinkedItemsForEdit } from '../linked-edit'
import { serializeItemPatchesForSession, type ItemPatchEntry } from '../shared'
import { sourceToTimelineFrames, timelineToSourceFrames } from '../../../utils/source-calculations'
import {
  hasActiveTimeRemapOnItem,
  planWrapperPatchesAndRipples,
  type KeyframesLookup,
  type PrimaryWrapperOverride,
  type WrapperStretchUpdate,
} from './motion-speed-ripple'

const SPEED_TOLERANCE = 0.01
const FPS_TOLERANCE = 1e-3
const DURATION_MATCH_TOLERANCE_FRAMES = 2
const MIN_SPEED = 0.1
const MAX_SPEED = 10.0

export { hasActiveTimeRemapOnItem }

export interface MotionDelegateContext {
  readonly activeCompositionId: string | null
  readonly timelineFps: number
  readonly items?: readonly TimelineItem[]
  readonly wrapperCount?: number
}

export interface SingleVideoMotionDelegate {
  readonly composition: SubComposition
  readonly videoItem: VideoItem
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

export function countVisualCompositionWrappers(
  items: readonly TimelineItem[],
  compositionId: string,
): number {
  let count = 0
  for (const item of items) {
    if (item.type === 'composition' && item.compositionId === compositionId) {
      count += 1
    }
  }
  return count
}

export function resolveSingleVideoMotionDelegate(
  item: TimelineItem,
  compositionById: Record<string, SubComposition>,
  keyframesByItemId: KeyframesLookup,
  context: MotionDelegateContext,
): SingleVideoMotionDelegate | null {
  if (context.activeCompositionId !== null) return null
  if (item.type !== 'composition') return null
  const composition = compositionById[item.compositionId]
  if (!composition || composition.editorKind !== 'composite-2d') return null
  if (Math.abs(composition.fps - context.timelineFps) > FPS_TOLERANCE) return null
  if (hasActiveTimeRemapOnItem(item, keyframesByItemId)) return null
  if (Math.abs((item.speed ?? 1) - 1) > SPEED_TOLERANCE) return null
  const visualCount =
    context.wrapperCount ??
    (context.items ? countVisualCompositionWrappers(context.items, item.compositionId) : 1)
  if (visualCount !== 1) return null
  const sourceStart =
    typeof item.sourceStart === 'number' && Number.isFinite(item.sourceStart) ? item.sourceStart : 0
  if (Math.abs(sourceStart) > 0) return null
  if (Math.abs(item.durationInFrames - composition.durationInFrames) > DURATION_MATCH_TOLERANCE_FRAMES) {
    return null
  }
  if (
    item.sourceEnd !== undefined &&
    Math.abs(item.sourceEnd - composition.durationInFrames) > DURATION_MATCH_TOLERANCE_FRAMES
  ) {
    return null
  }
  const videoItem = findSoleVisualVideoInComposition(composition.items)
  if (!videoItem) return null
  return { composition, videoItem }
}

export function resolveEffectiveItemSpeed(
  item: TimelineItem,
  compositionById: Record<string, SubComposition>,
  keyframesByItemId: KeyframesLookup,
  context: MotionDelegateContext,
): number {
  const delegate = resolveSingleVideoMotionDelegate(item, compositionById, keyframesByItemId, context)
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

export function buildCompositionWrapperDurationPatches(params: {
  rootItems: readonly TimelineItem[]
  rootTracks: readonly TimelineTrack[]
  compositionId: string
  oldCompDuration: number
  nextCompDuration: number
  rippleMode: RateStretchRippleModeCommand
  compFps?: number
  rootFps?: number
  rootKeyframesByItemId?: KeyframesLookup
  rootTransitions?: readonly Transition[]
  primaryWrapperOverride?: PrimaryWrapperOverride
}): ItemPatchEntry[] {
  const fps = params.rootFps ?? params.compFps ?? 30
  return planWrapperPatchesAndRipples({
    rootItems: params.rootItems,
    rootTracks: params.rootTracks,
    rootKeyframesByItemId: params.rootKeyframesByItemId ?? {},
    rootTransitions: params.rootTransitions ?? [],
    updates: [
      {
        compositionId: params.compositionId,
        oldCompDuration: params.oldCompDuration,
        nextCompDuration: params.nextCompDuration,
        compFps: params.compFps ?? fps,
        rootFps: params.rootFps ?? fps,
        primaryWrapperOverride: params.primaryWrapperOverride,
      },
    ],
    rippleMode: params.rippleMode,
  }).patches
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
  timelineFps?: number
  transitions?: readonly Transition[]
}): MotionSyncedRateStretchPlan {
  const { activeCompId, items, tracks, targets, rippleMode, linkedEnabled, lockedTrackIds } = params
  const timelineFps = params.timelineFps ?? useTimelineSettingsStore.getState().fps
  const transitions = params.transitions ?? useTransitionsStore.getState().transitions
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
        const rootHolder =
          nav.mainHolder ?? (nav.stashStack[0]?.compositionId === null ? nav.stashStack[0] : null)
        if (rootHolder) {
          const rootKeyframesMap = new Map(rootHolder.keyframes.map((k) => [k.itemId, k]))
          const rootPatches = buildCompositionWrapperDurationPatches({
            rootItems: rootHolder.items,
            rootTracks: rootHolder.tracks,
            rootKeyframesByItemId: rootKeyframesMap,
            rootTransitions: rootHolder.transitions,
            compositionId: activeCompId,
            oldCompDuration: activeComp.durationInFrames,
            nextCompDuration,
            compFps: activeComp.fps,
            rootFps: timelineFps,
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
  const delegateContext: MotionDelegateContext = {
    activeCompositionId: null,
    timelineFps,
    items,
  }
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
      const delegate = resolveSingleVideoMotionDelegate(
        item,
        compositionById,
        keyframesByItemId,
        delegateContext,
      )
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
  const wrapperUpdates: WrapperStretchUpdate[] = []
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
      wrapperUpdates.push({
        compositionId: composition.id,
        oldCompDuration: composition.durationInFrames,
        nextCompDuration,
        compFps: composition.fps,
        rootFps: timelineFps,
        ...(hasFromOverride
          ? {
              primaryWrapperOverride: {
                itemId: item.id,
                newFrom: target.new_from,
                targetDuration: target.new_duration,
                linkedIds: syncedRootLinks,
              },
            }
          : {}),
      })
    }
  }

  const ripplePlan = planWrapperPatchesAndRipples({
    rootItems: items,
    rootTracks: tracks,
    rootKeyframesByItemId: keyframesByItemId,
    rootTransitions: transitions,
    updates: wrapperUpdates,
    rippleMode,
  })

  if (ripplePlan.patches.length > 0) {
    commands.push({
      op: 'patchItems',
      composition_id: null,
      patches_json: serializeItemPatchesForSession(ripplePlan.patches),
      repair_transitions: false,
    })
  }

  const remainingDirect = directCandidates
    .filter((target) => {
      const candidate = items.find((entry) => entry.id === target.item_id)
      return !(candidate?.compositionId && delegatedCompIds.has(candidate.compositionId))
    })
    .map((target) => {
      const resolved = resolveTargetLinks(target)
      const shift = ripplePlan.itemFromDeltas.get(resolved.item_id) ?? 0
      if (shift === 0) return resolved
      return {
        ...resolved,
        new_from: Math.max(0, Math.round(resolved.new_from + shift)),
      }
    })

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
