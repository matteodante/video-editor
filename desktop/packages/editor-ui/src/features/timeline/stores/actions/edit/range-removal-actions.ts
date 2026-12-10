import type { EditorCommand } from '@editor/host-bridge'
import { i18n } from '@/i18n'
import type { TimelineItem } from '@/types/timeline'
import type { ItemKeyframes } from '@/types/keyframe'
import { useItemsStore } from '../../items-store'
import { useTransitionsStore } from '../../transitions-store'
import { reportSessionTransitionBreakages } from '../shared'
import { useKeyframesStore } from '../../keyframes-store'
import { useTimelineSettingsStore } from '../../timeline-settings-store'
import { useSessionStore } from '../../session-store'
import { useCompositionNavigationStore } from '../../composition-navigation-store'
import { getItemSourceSpanSeconds } from '../../../utils/media-item-frames'
import { getLinkedItemIds } from '../../../utils/linked-items'
import { isTrackSyncLockEnabled } from '../../../utils/track-sync-lock'
import { normalizeRanges, type SourceRange } from '../../../utils/source-range-intervals'
import { isLinkedSelectionEnabled } from './shared'

export type SourceRangesByMediaId = Readonly<Record<string, readonly SourceRange[]>>

export type SourceRangeCutLabel =
  | 'REMOVE_SILENCE'
  | 'REMOVE_FILLER_WORDS'
  | 'REMOVE_TRANSCRIPT_SELECTION'
  | 'REMOVE_TRANSCRIPT_PAUSES'

/**
 * A case the engine's `deleteSourceRanges` would get wrong, so the cut is refused before anything changes:
 * it drops keyframes on the pieces after a cut (on the clips it cuts and on what it splits on the sync-locked
 * tracks), follows a link only from an audio clip, and maps only forward constant-speed clips. Transitions are
 * repaired by the engine, which reports the ones it removes.
 */
export type SourceRangeCutRefusal =
  | { kind: 'keyframes'; names: string[] }
  | { kind: 'linkedClips'; names: string[] }
  | { kind: 'unmappedClips'; names: string[] }

interface IndexedRange extends SourceRange {
  index: number
}

export interface SourceRangeCut {
  itemId: string
  mediaId: string
  /** The requested ranges of the clip's media that it plays, by their index in the request. */
  ranges: IndexedRange[]
}

export interface SourceRangeCutPlan {
  /** One `deleteSourceRanges` per clip, audio clips first so a link to other audio is followed. */
  cuts: SourceRangeCut[]
  /** The sync-locked tracks every dispatch names, so each removed span closes on them too. */
  rippleTrackIds: string[]
  refusals: SourceRangeCutRefusal[]
  /** Requested ranges some clip plays. */
  rangeCount: number
  /** Source seconds of those ranges inside the clips, overlaps counted once per media. */
  seconds: number
}

export interface SourceRangeCutResult {
  /** Clips the session cut, one undo step each. */
  cutClipCount: number
  /** Requested ranges those cuts removed. */
  removedRangeCount: number
  /** The pieces the cuts left after each removed range, still on the timeline. */
  newItemIds: string[]
  refusals: SourceRangeCutRefusal[]
  /** Why the run stopped; the clips cut before it stay cut. */
  error: string | null
}

/** How an item plays its media, as the engine's `media_window` reads it; `null` for what it cannot map. */
interface SourceWindow {
  from: number
  duration: number
  sourceStart: number
  speed: number
  fps: number
}

function sourceWindow(item: TimelineItem, fps: number): SourceWindow | null {
  if (item.type !== 'video' && item.type !== 'audio') return null
  if (!item.mediaId || item.isReversed || item.speedCurve) return null
  if (item.type === 'audio' && item.compositionId) return null
  const speed = item.speed ?? 1
  if (!Number.isFinite(speed) || speed <= 0) return null
  const span = getItemSourceSpanSeconds(item, fps)
  if (!span) return null
  return { from: item.from, duration: item.durationInFrames, sourceStart: span.start, speed, fps }
}

/** The record frames that play any part of `range`, rounded outward and clipped to the item (`record_frames`). */
function recordFrames(window: SourceWindow, range: SourceRange): [number, number] | null {
  const EPS = 1e-6
  const local = (seconds: number) => ((seconds - window.sourceStart) * window.fps) / window.speed
  const k0 = Math.max(0, Math.floor(local(range.start) + EPS))
  const k1 = Math.min(window.duration, Math.ceil(local(range.end) - EPS))
  return k1 > k0 ? [window.from + k0, window.from + k1] : null
}

function syncOffset(window: SourceWindow): number {
  return window.from / window.fps - window.sourceStart / window.speed
}

/** What one dispatch on `anchor` cuts (`synced_items`): its audio link group and the clips playing its media in sync. */
function engineCutGroup(
  items: readonly TimelineItem[],
  anchor: TimelineItem,
  window: SourceWindow,
): TimelineItem[] {
  const link = anchor.type === 'audio' ? anchor.linkedGroupId : undefined
  return items.filter((other) => {
    if (other.id === anchor.id) return true
    if (link && other.type === 'audio' && other.linkedGroupId === link) return true
    const w = sourceWindow(other, window.fps)
    return (
      w !== null &&
      other.mediaId === anchor.mediaId &&
      w.from < window.from + window.duration &&
      w.from + w.duration > window.from &&
      Math.abs(w.speed - window.speed) < 1e-9 &&
      Math.abs(syncOffset(w) - syncOffset(window)) < 0.5 / window.fps
    )
  })
}

function isAnimated(entry: ItemKeyframes | undefined): boolean {
  if (!entry) return false
  return (
    entry.properties.some((property) => property.keyframes.length > 0) ||
    (entry.vectorProperties ?? []).some((property) => property.keyframes.length > 0) ||
    (entry.expressions?.length ?? 0) > 0
  )
}

function uniqueNames(values: Iterable<string>): string[] {
  return Array.from(new Set(values))
}

function overlapsSpan(range: SourceRange, span: { start: number; end: number } | null): boolean {
  return span !== null && range.end > span.start && range.start < span.end
}

/** The cuts `cutSourceRanges` would dispatch for `rangesByMediaId` (source seconds) on `itemIds`, and what blocks them. */
export function planSourceRangeCut(
  itemIds: readonly string[],
  rangesByMediaId: SourceRangesByMediaId,
): SourceRangeCutPlan {
  const { items, itemById, tracks } = useItemsStore.getState()
  const fps = useTimelineSettingsStore.getState().fps
  const linkedSelection = isLinkedSelectionEnabled()

  const targets = Array.from(new Set(itemIds))
    .flatMap((id) => itemById[id] ?? [])
    .filter((item) => item.type === 'video' || item.type === 'audio')
    .toSorted((a, b) => Number(a.type !== 'audio') - Number(b.type !== 'audio'))

  const cuts: SourceRangeCut[] = []
  const framesByItemId = new Map<string, Array<[number, number]>>()
  const covered = new Map<string, TimelineItem>()
  const unmapped: string[] = []

  for (const item of targets) {
    const ranges = (item.mediaId ? rangesByMediaId[item.mediaId] : undefined) ?? []
    if (ranges.length === 0 || !item.mediaId) continue
    const window = sourceWindow(item, fps)
    if (!window) {
      const span = getItemSourceSpanSeconds(item, fps)
      if (ranges.some((range) => overlapsSpan(range, span))) unmapped.push(item.label)
      continue
    }
    const hits: IndexedRange[] = []
    const frames: Array<[number, number]> = []
    ranges.forEach((range, index) => {
      const span = recordFrames(window, range)
      if (!span) return
      hits.push({ start: range.start, end: range.end, index })
      frames.push(span)
    })
    if (hits.length === 0) continue
    cuts.push({ itemId: item.id, mediaId: item.mediaId, ranges: hits })
    framesByItemId.set(item.id, frames)
    for (const member of engineCutGroup(items, item, window)) covered.set(member.id, member)
  }

  const members = Array.from(covered.values())

  // The sync-locked tracks, and the tracks of the clips cut, lose the same frames: what lies across a cut edge
  // there is split (or, for an adjustment layer, shortened), so it must not carry keyframes either.
  const rippleTrackIds = tracks.filter((track) => isTrackSyncLockEnabled(track)).map((track) => track.id)
  const closingTrackIds = new Set([...rippleTrackIds, ...members.map((member) => member.trackId)])
  const cutFrames = Array.from(framesByItemId.values()).flat()
  const crossesEdge = (item: TimelineItem) =>
    cutFrames.some(([f0, f1]) => {
      const end = item.from + item.durationInFrames
      return (item.from < f0 && end > f0) || (item.from < f1 && end > f1)
    })
  const rippleSplits = items.filter(
    (item) => !covered.has(item.id) && closingTrackIds.has(item.trackId) && crossesEdge(item),
  )

  // With linked selection on, a linked clip over the cut frames has to go with the cut: one dispatch takes what
  // `engineCutGroup` names, and a track that loses the frames takes the rest (a clip's generated captions, a
  // separately recorded sound); a linked clip on a track that keeps them would be left out of sync.
  const linkedLeftBehind = linkedSelection
    ? cuts.flatMap((cut) =>
        getLinkedItemIds(items, cut.itemId)
          .flatMap((id) => itemById[id] ?? [])
          .filter(
            (partner) =>
              !covered.has(partner.id) &&
              !framesByItemId.has(partner.id) &&
              !closingTrackIds.has(partner.trackId) &&
              framesByItemId
                .get(cut.itemId)!
                .some(([f0, f1]) => partner.from < f1 && partner.from + partner.durationInFrames > f0),
          )
          .map((partner) => partner.label),
      )
    : []

  const touched = [...members, ...rippleSplits]

  const refusals: SourceRangeCutRefusal[] = []
  if (unmapped.length > 0) refusals.push({ kind: 'unmappedClips', names: uniqueNames(unmapped) })
  if (linkedLeftBehind.length > 0) refusals.push({ kind: 'linkedClips', names: uniqueNames(linkedLeftBehind) })
  const keyframesByItemId = useKeyframesStore.getState().keyframesByItemId
  const animated = touched.filter((item) => isAnimated(keyframesByItemId[item.id]))
  if (animated.length > 0) refusals.push({ kind: 'keyframes', names: uniqueNames(animated.map((m) => m.label)) })

  const hitKeys = new Set<string>()
  const insideByMedia = new Map<string, SourceRange[]>()
  for (const cut of cuts) {
    const span = getItemSourceSpanSeconds(itemById[cut.itemId]!, fps)!
    const inside = insideByMedia.get(cut.mediaId) ?? []
    for (const range of cut.ranges) {
      hitKeys.add(`${cut.mediaId}:${range.index}`)
      inside.push({ start: Math.max(range.start, span.start), end: Math.min(range.end, span.end) })
    }
    insideByMedia.set(cut.mediaId, inside)
  }
  const seconds = Array.from(insideByMedia.values()).reduce(
    (sum, ranges) => sum + normalizeRanges(ranges).reduce((s, r) => s + (r.end - r.start), 0),
    0,
  )

  return { cuts, rippleTrackIds, refusals, rangeCount: hitKeys.size, seconds }
}

const UI_DISPLAY_KEYS = ['label', 'src', 'audioSrc', 'thumbnailUrl'] as const

/**
 * The engine names a piece it splits off `<parent id>~cut<n>` but keeps an item's display keys only under its id,
 * so a new piece arrives without label, sources, origin or (on video) link. Copy them from the parent, as a split
 * in the editor does, into the items and the session's display metadata: display keys add no undo step.
 */
function carryDisplayKeys(before: ReadonlyMap<string, TimelineItem>): void {
  const { items, setItems } = useItemsStore.getState()
  const repairs = new Map<string, Record<string, unknown>>()
  for (const item of items) {
    if (before.has(item.id)) continue
    const parent = before.get(item.id.replace(/~cut\d+$/, ''))
    if (!parent) continue
    const repair: Record<string, unknown> = { originId: parent.originId ?? parent.id }
    for (const key of UI_DISPLAY_KEYS) {
      const value = (parent as Record<string, unknown>)[key]
      if (value) repair[key] = value
    }
    if (parent.linkedGroupId && !item.linkedGroupId) repair.linkedGroupId = parent.linkedGroupId
    repairs.set(item.id, repair)
    if (!parent.originId) repairs.set(parent.id, { originId: parent.id })
  }
  if (repairs.size === 0) return
  setItems(items.map((item) => (repairs.has(item.id) ? ({ ...item, ...repairs.get(item.id) } as TimelineItem) : item)))
  useSessionStore.setState((state) => {
    if (!state.displayMeta) return {}
    const itemsById = { ...state.displayMeta.itemsById }
    for (const [id, repair] of repairs) itemsById[id] = { ...itemsById[id], ...repair } as Partial<TimelineItem>
    return { displayMeta: { ...state.displayMeta, itemsById } }
  })
}

function hasSessionBridge(): boolean {
  return typeof window !== 'undefined' && !!window.editorHost?.session
}

/**
 * Removes `rangesByMediaId` (source seconds) from `itemIds` through the session's `deleteSourceRanges`: one
 * dispatch per clip that still plays a range when its turn comes (a dispatch also cuts the clips linked or synced
 * to it), awaited in order. A refusal changes nothing; an engine error stops the run.
 */
export async function cutSourceRanges(
  itemIds: readonly string[],
  rangesByMediaId: SourceRangesByMediaId,
  label: SourceRangeCutLabel,
): Promise<SourceRangeCutResult> {
  const plan = planSourceRangeCut(itemIds, rangesByMediaId)
  const result: SourceRangeCutResult = {
    cutClipCount: 0,
    removedRangeCount: 0,
    newItemIds: [],
    refusals: plan.refusals,
    error: null,
  }
  if (plan.refusals.length > 0 || plan.cuts.length === 0) return result
  if (!hasSessionBridge()) return { ...result, error: i18n.t('textCut.engineMissing') }

  const compositionId = useCompositionNavigationStore.getState().activeCompositionId
  const removed = new Set<string>()
  const added = new Set<string>()
  try {
    for (const cut of plan.cuts) {
      const live = useItemsStore.getState().itemById[cut.itemId]
      const window = live ? sourceWindow(live, useTimelineSettingsStore.getState().fps) : null
      const ranges = window ? cut.ranges.filter((range) => recordFrames(window, range) !== null) : []
      if (ranges.length === 0) continue
      const command: EditorCommand = {
        op: 'deleteSourceRanges',
        ...(compositionId ? { composition_id: compositionId } : {}),
        item_id: cut.itemId,
        ranges: ranges.map(({ start, end }) => ({ start, end })),
        ripple_track_ids: plan.rippleTrackIds,
      }
      const before = new Map(useItemsStore.getState().items.map((item) => [item.id, item]))
      const transitionsBefore = useTransitionsStore.getState().transitions
      const delta = await useSessionStore
        .getState()
        .dispatchCommand(command, { type: label, payload: { id: cut.itemId } })
      if (!delta) throw new Error(i18n.t('textCut.engineMissing'))
      reportSessionTransitionBreakages(delta, transitionsBefore)
      result.cutClipCount += 1
      for (const range of ranges) removed.add(`${cut.mediaId}:${range.index}`)
      carryDisplayKeys(before)
      for (const item of useItemsStore.getState().items) if (!before.has(item.id)) added.add(item.id)
    }
  } catch (error) {
    result.error = error instanceof Error ? error.message : String(error)
  }
  if (result.cutClipCount > 0) useTimelineSettingsStore.getState().markDirty()
  result.removedRangeCount = removed.size
  const { itemById } = useItemsStore.getState()
  result.newItemIds = Array.from(added).filter((id) => itemById[id])
  return result
}

/** The refusals as one message for a toast. */
export function sourceRangeCutRefusalMessage(refusals: readonly SourceRangeCutRefusal[]): string {
  return refusals
    .map((refusal) => i18n.t(`textCut.refusal.${refusal.kind}`, { names: refusal.names.join(', ') }))
    .join(' ')
}
