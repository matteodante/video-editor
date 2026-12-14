import type { EditorCommand } from '@editor/host-bridge'
import type { TimelineItem } from '@/types/timeline'
import type { ItemKeyframes } from '@/types/keyframe'
import { usePlaybackStore } from '@/shared/state/playback'
import { getActiveCompositionId } from '../composition-navigation-active'
import { useCompositionsStore } from '../compositions-store'
import { useItemsStore } from '../items-store'
import { trimSubtitleCuesAtStart } from '../items-store-normalize'
import { useKeyframesStore } from '../keyframes-store'
import { useMarkersStore } from '../markers-store'
import { getActiveSessionCompositionId } from '../session-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { calculateTrimSourceUpdate } from '../../utils/trim-utils'
import {
  serializeItemKeyframesForSession,
  serializeItemPatchesForSession,
  submitTyped,
  type ItemPatchEntry,
} from './shared'

export function setCompositionDuration(compositionId: string, durationInFrames: number): void {
  const composition = useCompositionsStore.getState().getComposition(compositionId)
  if (!composition || !Number.isFinite(durationInFrames)) return

  const next = Math.max(1, Math.round(durationInFrames))
  if (next === composition.durationInFrames) return

  const activeComp = getActiveSessionCompositionId()
  const clampedRange = computeClampedCompositionRange(compositionId, next)
  const commands: EditorCommand[] = [
    {
      op: 'updateComposition',
      id: compositionId,
      composition_id: activeComp,
      duration_in_frames: next,
    },
  ]
  if (clampedRange) {
    commands.push({
      op: 'setTimelineInOut',
      composition_id: compositionId,
      in_point: clampedRange.inPoint,
      out_point: clampedRange.outPoint,
      auto_mark: clampedRange.autoMark,
    })
  }

  submitTyped(
    'SET_COMPOSITION_DURATION',
    commands,
    {
      crossScope: Boolean(clampedRange && activeComp !== compositionId),
      payload: { compositionId, durationInFrames },
      optimisticApply: () => {
        useCompositionsStore.getState().updateComposition(compositionId, { durationInFrames: next })
        sanitizeCompositionRange(compositionId, next)
        clampPlayheadToComposition(compositionId, next)
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

function computeClampedCompositionRange(
  compositionId: string,
  durationInFrames: number,
): { inPoint: number; outPoint: number; autoMark: 'in' | 'out' | null } | null {
  const isActive = getActiveCompositionId() === compositionId
  const state = isActive ? useMarkersStore.getState() : null
  const composition = isActive ? null : useCompositionsStore.getState().getComposition(compositionId)
  const inPoint = isActive ? state!.inPoint : (composition?.inPoint ?? null)
  const outPoint = isActive ? state!.outPoint : (composition?.outPoint ?? null)
  if (inPoint === null || outPoint === null) return null
  if (inPoint <= durationInFrames && outPoint <= durationInFrames) return null
  return {
    inPoint: Math.min(inPoint, Math.max(0, durationInFrames - 1)),
    outPoint: Math.min(outPoint, durationInFrames),
    autoMark: isActive ? state!.autoMark : null,
  }
}

function sanitizeCompositionRange(compositionId: string, durationInFrames: number): void {
  const isActive = getActiveCompositionId() === compositionId

  if (isActive) {
    const { inPoint, outPoint, autoMark, setInOutPoints } = useMarkersStore.getState()
    if (inPoint === null || outPoint === null) return
    if (inPoint <= durationInFrames && outPoint <= durationInFrames) return
    const nextIn = Math.min(inPoint, Math.max(0, durationInFrames - 1))
    setInOutPoints(nextIn, Math.min(outPoint, durationInFrames), autoMark)
    return
  }

  const composition = useCompositionsStore.getState().getComposition(compositionId)
  const inPoint = composition?.inPoint ?? null
  const outPoint = composition?.outPoint ?? null
  if (inPoint === null || outPoint === null) return
  if (inPoint <= durationInFrames && outPoint <= durationInFrames) return
  useCompositionsStore.getState().updateComposition(compositionId, {
    inPoint: Math.min(inPoint, Math.max(0, durationInFrames - 1)),
    outPoint: Math.min(outPoint, durationInFrames),
  })
}

function rebaseKeyframesOnTrimmedItems(
  keyframes: ItemKeyframes[],
  keptItemIds: ReadonlySet<string>,
  headTrimByItemId: ReadonlyMap<string, number>,
): ItemKeyframes[] {
  return keyframes.flatMap((entry) => {
    if (!keptItemIds.has(entry.itemId)) return []
    const trimAmount = headTrimByItemId.get(entry.itemId)
    if (trimAmount === undefined || trimAmount === 0) return [entry]

    const shift = <TKeyframe extends { frame: number }>(items: TKeyframe[]): TKeyframe[] =>
      items.map((keyframe) => ({ ...keyframe, frame: keyframe.frame - trimAmount }))

    return [
      {
        ...entry,
        properties: entry.properties.map((property) => ({
          ...property,
          keyframes: shift(property.keyframes),
        })),
        ...(entry.separatedVectorProperties
          ? { separatedVectorProperties: [...entry.separatedVectorProperties] }
          : {}),
        ...(entry.vectorProperties
          ? {
              vectorProperties: entry.vectorProperties.map((property) => ({
                ...property,
                keyframes: shift(property.keyframes),
              })),
            }
          : {}),
      },
    ]
  })
}

function clampPlayheadToComposition(compositionId: string, durationInFrames: number): void {
  if (getActiveCompositionId() !== compositionId) return
  const lastFrame = Math.max(0, durationInFrames - 1)
  const playback = usePlaybackStore.getState()
  if (playback.currentFrame <= lastFrame) return
  playback.setCurrentFrame(lastFrame)
}

export function trimCompositionToActiveRegion(): boolean {
  const compositionId = getActiveCompositionId()
  if (compositionId === null) return false

  const composition = useCompositionsStore.getState().getComposition(compositionId)
  if (!composition || composition.editorKind !== 'composite-2d') return false

  const { inPoint, outPoint } = useMarkersStore.getState()
  if (inPoint === null || outPoint === null || outPoint <= inPoint) return false
  if (inPoint === 0 && outPoint === composition.durationInFrames) return false

  const fps = composition.fps
  const currentItems = useItemsStore.getState().items
  const nextItems: TimelineItem[] = []
  const itemPatches: ItemPatchEntry[] = []
  const keptItemIds = new Set<string>()
  const removedItemIds: string[] = []
  const headTrimByItemId = new Map<string, number>()

  for (const item of currentItems) {
    const itemEnd = item.from + item.durationInFrames
    if (itemEnd <= inPoint || item.from >= outPoint) {
      removedItemIds.push(item.id)
      continue
    }
    keptItemIds.add(item.id)

    if (item.from >= inPoint) {
      const shiftedFrom = item.from - inPoint
      nextItems.push({ ...item, from: shiftedFrom })
      itemPatches.push({ id: item.id, from: shiftedFrom })
      continue
    }

    const trimAmount = inPoint - item.from
    const nextDuration = item.durationInFrames - trimAmount
    const sourceUpdate = calculateTrimSourceUpdate(item, 'start', trimAmount, nextDuration, fps)
    const cueUpdate =
      item.type === 'subtitle' ? trimSubtitleCuesAtStart(item, trimAmount, fps) : null

    headTrimByItemId.set(item.id, trimAmount)
    itemPatches.push({
      id: item.id,
      from: 0,
      durationInFrames: nextDuration,
      ...sourceUpdate,
      ...(cueUpdate ?? {}),
    })
    nextItems.push({
      ...item,
      from: 0,
      durationInFrames: nextDuration,
      ...sourceUpdate,
      ...(cueUpdate ?? {}),
    } as TimelineItem)
  }

  const nextDuration = outPoint - inPoint
  const currentKeyframes = useKeyframesStore.getState().keyframes
  const nextKeyframes = rebaseKeyframesOnTrimmedItems(
    currentKeyframes,
    keptItemIds,
    headTrimByItemId,
  )
  const markersState = useMarkersStore.getState()
  const nextMarkers = markersState.markers
    .map((marker) => ({ ...marker, frame: marker.frame - inPoint }))
    .filter((marker) => marker.frame >= 0 && marker.frame <= nextDuration)

  const commands: EditorCommand[] = []
  if (removedItemIds.length > 0) {
    commands.push({
      op: 'removeItems',
      composition_id: compositionId,
      item_ids: removedItemIds,
      repair_transitions: false,
    })
  }
  if (itemPatches.length > 0) {
    commands.push({
      op: 'patchItems',
      composition_id: compositionId,
      patches_json: serializeItemPatchesForSession(itemPatches),
      repair_transitions: false,
    })
  }
  for (const kf of nextKeyframes) {
    if (headTrimByItemId.has(kf.itemId)) {
      commands.push({
        op: 'setItemKeyframes',
        composition_id: compositionId,
        item_id: kf.itemId,
        keyframes_json: serializeItemKeyframesForSession(kf),
      })
    }
  }
  commands.push({
    op: 'updateComposition',
    id: compositionId,
    composition_id: compositionId,
    duration_in_frames: nextDuration,
  })
  commands.push({
    op: 'setMarkers',
    composition_id: compositionId,
    markers: nextMarkers.map((m) => ({
      id: m.id,
      frame: m.frame,
      color: m.color,
      ...(m.label ? { label: m.label } : {}),
    })),
  })
  commands.push({
    op: 'setTimelineInOut',
    composition_id: compositionId,
    in_point: 0,
    out_point: nextDuration,
    auto_mark: null,
  })

  return submitTyped(
    'TRIM_COMPOSITION_TO_ACTIVE_REGION',
    commands,
    {
      payload: { compositionId, inPoint, outPoint },
      optimisticApply: () => {
        useItemsStore.getState().setItems(nextItems)
        useKeyframesStore.getState().setKeyframes(nextKeyframes)
        markersState.setMarkers(nextMarkers)
        const playback = usePlaybackStore.getState()
        playback.setCurrentFrame(
          Math.max(0, Math.min(nextDuration - 1, playback.currentFrame - inPoint)),
        )
        useCompositionsStore
          .getState()
          .updateComposition(compositionId, { durationInFrames: nextDuration })
        markersState.setInOutPoints(0, nextDuration)
        useTimelineSettingsStore.getState().markDirty()
        return true
      },
    },
  )
}
