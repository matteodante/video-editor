import type {
  EditorCommand,
  NewTransitionSpec,
  SessionDelta,
  TransitionPropertyValueCommand,
} from '@editor/host-bridge'
import type { TimelineItem, TimelineTrack } from '@/types/timeline'
import type { Transition, TransitionBreakage } from '@/types/transition'
import type { ItemKeyframes } from '@/types/keyframe'
import { createLogger } from '@/shared/logging/logger'
import { withPerfMeasure } from '@/shared/logging/perf-marks'
import { emitDomainEvent } from '@/shared/utils/domain-events'
import { useSessionStore, type SubmitTypedCommandOptions } from '../session-store'
import { uiKeyframesToCanonical21 } from '../session-projection'
import { useItemsStore } from '../items-store'
import { useTransitionsStore } from '../transitions-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { useKeyframesStore } from '../keyframes-store'
import { useCompositionsStore, type SubComposition } from '../compositions-store'
import { useCompositionNavigationStore } from '../composition-navigation-store'
import { repairTransitions } from '../../utils/transition-auto-repair'
import { isFrameInTransitionRegion } from '@/features/timeline/deps/keyframes'

export function getLogger() {
  return createLogger('TimelineActions')
}

export function submitTyped<T = void>(
  type: string,
  command: EditorCommand | readonly EditorCommand[],
  options?: SubmitTypedCommandOptions<T> & { payload?: Record<string, unknown> },
): T {
  const { payload, ...rest } = options ?? {}
  return withPerfMeasure(`tl.action.${type}`, () =>
    useSessionStore.getState().submitTypedCommand<T>(command, { type, payload }, rest),
  )
}

export function recordUi<T>(
  type: string,
  action: () => T,
  payload?: Record<string, unknown>,
  undoRedo?: { undo: () => void; redo: () => void },
): T {
  return withPerfMeasure(`tl.action.${type}`, () =>
    useSessionStore.getState().recordUiHistory({ type, payload }, action, undoRedo),
  )
}

export function serializeTracksForSession(tracks: readonly TimelineTrack[]): string {
  return JSON.stringify(tracks.map((track) => ({ ...track, items: [] })))
}

export function serializeItemsForSession(items: readonly TimelineItem[]): string {
  return JSON.stringify(items)
}

export interface ItemPatchEntry {
  readonly id: string
  readonly metadataPatch?: Readonly<Record<string, unknown>>
  readonly [key: string]: unknown
}

/**
 * Serializes partial item patches for Rust `patchItems`, converting explicit `undefined` field
 * values to `null` so Rust clears those optional fields while leaving omitted fields untouched
 * on the engine's authoritative item.
 */
export function serializeItemPatchesForSession(patches: readonly ItemPatchEntry[]): string {
  return JSON.stringify(
    patches.map((patch) => {
      const out: Record<string, unknown> = { id: patch.id }
      for (const [key, value] of Object.entries(patch)) {
        if (key === 'id') continue
        if (
          key === 'metadataPatch' &&
          value !== null &&
          typeof value === 'object' &&
          !Array.isArray(value)
        ) {
          const metaOut: Record<string, unknown> = {}
          for (const [mk, mv] of Object.entries(value as Record<string, unknown>)) {
            metaOut[mk] = mv === undefined ? null : mv
          }
          out.metadataPatch = metaOut
          continue
        }
        out[key] = value === undefined ? null : value
      }
      return out
    }),
  )
}

export function serializeItemKeyframesForSession(kf: ItemKeyframes): string {
  return JSON.stringify(uiKeyframesToCanonical21([kf])[0])
}

export function buildSetItemKeyframesCommands(
  itemIds: Iterable<string>,
  compositionId: string | undefined,
): EditorCommand[] {
  const uniqueIds = Array.from(new Set(itemIds))
  const byId = useKeyframesStore.getState().keyframesByItemId
  return uniqueIds.map((itemId) => {
    const kf = byId[itemId]
    return {
      op: 'setItemKeyframes',
      composition_id: compositionId,
      item_id: itemId,
      keyframes_json: kf ? serializeItemKeyframesForSession(kf) : null,
    }
  })
}

export function serializeCompositionForSession(comp: SubComposition): string {
  return JSON.stringify({
    ...comp,
    tracks: comp.tracks.map((track) => ({ ...track, items: [] })),
    keyframes: comp.keyframes?.length ? uiKeyframesToCanonical21(comp.keyframes) : [],
  })
}

export function parseHexRgbForSession(hex: string | undefined): [number, number, number] | undefined {
  if (!hex) return undefined
  const trimmed = hex.trim()
  const full = /^#([0-9a-f]{6})$/i.exec(trimmed)
  if (full) {
    const value = Number.parseInt(full[1]!, 16)
    return [(value >> 16) & 0xff, (value >> 8) & 0xff, value & 0xff]
  }
  const short = /^#([0-9a-f]{3})$/i.exec(trimmed)
  if (short) {
    const digits = short[1]!
    return [
      Number.parseInt(digits[0]! + digits[0]!, 16),
      Number.parseInt(digits[1]! + digits[1]!, 16),
      Number.parseInt(digits[2]! + digits[2]!, 16),
    ]
  }
  return undefined
}

export function toSessionTransitionProperties(
  properties: Record<string, unknown> | undefined,
): Record<string, TransitionPropertyValueCommand> | undefined {
  if (!properties) return undefined
  const out: Record<string, TransitionPropertyValueCommand> = {}
  for (const [key, val] of Object.entries(properties)) {
    if (typeof val === 'number' && Number.isFinite(val)) {
      out[key] = val
    } else if (
      Array.isArray(val) &&
      val.every((entry) => entry === null || (typeof entry === 'number' && Number.isFinite(entry)))
    ) {
      out[key] = val as (number | null)[]
    }
  }
  return out
}

export function transitionToNewSpec(transition: Transition): NewTransitionSpec {
  const bezier = transition.bezierPoints
  const props = toSessionTransitionProperties(transition.properties)
  return {
    id: transition.id,
    trackId: transition.trackId,
    leftClipId: transition.leftClipId,
    rightClipId: transition.rightClipId,
    presentation: transition.presentation,
    durationInFrames: transition.durationInFrames,
    timing: transition.timing,
    ...(transition.direction !== undefined ? { direction: transition.direction } : {}),
    alignment: transition.alignment ?? 0.5,
    ...(bezier ? { bezierPoints: [bezier.x1, bezier.y1, bezier.x2, bezier.y2] } : {}),
    ...(props && Object.keys(props).length > 0 ? { properties: props } : {}),
  }
}

export function applyTransitionRepairs(
  changedClipIds: string[],
  deletedClipIds?: Set<string>,
): void {
  const items = useItemsStore.getState().items
  const transitions = useTransitionsStore.getState().transitions
  const { valid, repaired, broken } = withPerfMeasure('tl.repairTransitions', () =>
    repairTransitions(
      changedClipIds,
      items,
      transitions,
      deletedClipIds,
      useTimelineSettingsStore.getState().fps,
    ),
  )

  const repairedTransitions = repaired.map((r) => r.repaired)
  useTransitionsStore.getState().setTransitions([...valid, ...repairedTransitions])

  if (repaired.length > 0) {
    for (const r of repaired) {
      getLogger().info(`[TransitionRepair] ${r.action}`)
    }
  }

  if (broken.length > 0) {
    emitDomainEvent('timeline.transitionBreakagesDetected', {
      breakages: [...broken],
    })
  }
}

/**
 * Shows the transitions a session edit removed, as `applyTransitionRepairs` reported its own:
 * the reasons come from the edit's delta and each transition as it was from `before`, the
 * transitions the timeline held when the edit was sent.
 */
export function reportSessionTransitionBreakages(
  delta: SessionDelta,
  before: readonly Transition[],
): void {
  const reported = delta.transitionBreakages ?? []
  if (reported.length === 0) return
  const byId = new Map(before.map((transition) => [transition.id, transition]))
  const breakages: TransitionBreakage[] = reported.flatMap((breakage) => {
    const transition = byId.get(breakage.transitionId)
    return transition
      ? [{ ...breakage, transition, affectedClipIds: [...breakage.affectedClipIds] }]
      : []
  })
  if (breakages.length > 0) {
    emitDomainEvent('timeline.transitionBreakagesDetected', { breakages })
  }
}

/** 3D cameras carry keyframes too, but no clip and no transition. */
function isOpenSceneCamera(id: string): boolean {
  const compositionId = useCompositionNavigationStore.getState().activeCompositionId
  const cameras = compositionId
    ? useCompositionsStore.getState().compositionById[compositionId]?.cameras
    : useTimelineSettingsStore.getState().rootCameras
  return (cameras ?? []).some((camera) => (camera as { id?: unknown }).id === id)
}

export function canAddKeyframeAtFrame(itemId: string, frame: number): boolean {
  const items = useItemsStore.getState().items
  const item = items.find((i) => i.id === itemId)
  if (!item) return isOpenSceneCamera(itemId)

  const transitions = useTransitionsStore.getState().transitions
  const blocked = isFrameInTransitionRegion(frame, itemId, item, transitions)
  return blocked === undefined
}

export type TimelineSnapshotLike = {
  items: TimelineItem[]
  tracks: TimelineTrack[]
  transitions: Transition[]
  keyframes: ItemKeyframes[]
}

export type TimelineScopeSnapshot = TimelineSnapshotLike & {
  compositionId: string | null
}

export function getCurrentTimelineSnapshot(): TimelineSnapshotLike {
  return {
    items: useItemsStore.getState().items,
    tracks: useItemsStore.getState().tracks,
    transitions: useTransitionsStore.getState().transitions,
    keyframes: useKeyframesStore.getState().keyframes,
  }
}

export function getRootTimelineSnapshot(
  currentSnapshot: TimelineSnapshotLike,
): TimelineScopeSnapshot {
  const navState = useCompositionNavigationStore.getState()
  const onMainTab = (navState.breadcrumbs[0]?.compositionId ?? null) === null

  const emptyRoot: TimelineScopeSnapshot = {
    compositionId: null,
    items: [],
    tracks: [],
    transitions: [],
    keyframes: [],
  }

  if (onMainTab) {
    if (navState.activeCompositionId === null) {
      return { compositionId: null, ...currentSnapshot }
    }
    const rootStash = navState.stashStack[0]
    return rootStash
      ? {
          compositionId: rootStash.compositionId,
          items: rootStash.items,
          tracks: rootStash.tracks,
          transitions: rootStash.transitions,
          keyframes: rootStash.keyframes,
        }
      : emptyRoot
  }

  const main = navState.mainHolder
  return main
    ? {
        compositionId: null,
        items: main.items,
        tracks: main.tracks,
        transitions: main.transitions,
        keyframes: main.keyframes,
      }
    : emptyRoot
}

export function getEffectiveCompositions(currentSnapshot: TimelineSnapshotLike): SubComposition[] {
  const { activeCompositionId } = useCompositionNavigationStore.getState()
  const compositions = useCompositionsStore.getState().compositions

  return compositions.map((composition) => {
    if (composition.id !== activeCompositionId) {
      return composition
    }

    return {
      ...composition,
      items: currentSnapshot.items,
      tracks: currentSnapshot.tracks,
      transitions: currentSnapshot.transitions,
      keyframes: currentSnapshot.keyframes,
    }
  })
}

export function computeCompositionDuration(
  items: TimelineItem[],
  fallbackDuration: number,
): number {
  if (items.length === 0) return 0
  return Math.max(fallbackDuration, ...items.map((item) => item.from + item.durationInFrames))
}

export function warnIfOverlapping(context: string): void {
  if (import.meta.env.PROD) return
  const items = useItemsStore.getState().items
  const transitions = useTransitionsStore.getState().transitions

  const transitionPairs = new Set<string>()
  for (const t of transitions) {
    transitionPairs.add(`${t.leftClipId}:${t.rightClipId}`)
    transitionPairs.add(`${t.rightClipId}:${t.leftClipId}`)
  }

  const byTrack = new Map<string, TimelineItem[]>()
  for (const item of items) {
    let group = byTrack.get(item.trackId)
    if (!group) {
      group = []
      byTrack.set(item.trackId, group)
    }
    group.push(item)
  }

  for (const [trackId, trackItems] of byTrack) {
    const sorted = [...trackItems].sort((a, b) => a.from - b.from)
    for (let i = 0; i < sorted.length; i++) {
      const current = sorted[i]!
      const currentEnd = current.from + current.durationInFrames
      for (let j = i + 1; j < sorted.length; j++) {
        const next = sorted[j]!
        if (next.from >= currentEnd) break
        if (transitionPairs.has(`${current.id}:${next.id}`)) continue

        getLogger().warn(
          `[OverlapDetected] ${context}: items "${current.label}" and "${next.label}" overlap by ${currentEnd - next.from} frames on track ${trackId}`,
          { itemA: current.id, itemB: next.id, trackId, overlapFrames: currentEnd - next.from },
        )
        return
      }
    }
  }
}
