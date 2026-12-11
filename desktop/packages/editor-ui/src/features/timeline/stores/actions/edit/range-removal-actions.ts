import type { EditorCommand } from '@editor/host-bridge'
import { i18n } from '@/i18n'
import type { TimelineItem } from '@/types/timeline'
import { useItemsStore } from '../../items-store'
import { useTransitionsStore } from '../../transitions-store'
import { reportSessionTransitionBreakages } from '../shared'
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
 * A case the engine's `deleteSourceRanges` cannot map, so the cut is refused before anything changes:
 * a linked clip of other media sitting on an unlocked track that does not keep sync, or a reversed /
 * speed-ramped / composition clip that cannot map source seconds linearly. Keyframes and transitions
 * are handled directly by the engine.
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
  /** Per-clip targets passed atomically to a single `deleteSourceRanges` engine command. */
  cuts: SourceRangeCut[]
  /** The unlocked sync-locked tracks the command names, so each removed span closes on them too. */
  rippleTrackIds: string[]
  /** The locked tracks the command names, so they are never cut or rippled. */
  lockedTrackIds: string[]
  refusals: SourceRangeCutRefusal[]
  /** Requested ranges some clip plays. */
  rangeCount: number
  /** Source seconds of those ranges inside the clips, overlaps counted once per media. */
  seconds: number
}

export interface SourceRangeCutResult {
  /** Target clips cut by the atomic command (0 on refusal or error). */
  cutClipCount: number
  /** Requested ranges the command removed. */
  removedRangeCount: number
  /** The pieces the cut left after each removed range, still on the timeline. */
  newItemIds: string[]
  refusals: SourceRangeCutRefusal[]
  /** Engine error if the atomic command failed; nothing changed when set. */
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

  const lockedTrackIds = tracks.filter((track) => track.locked).map((track) => track.id)
  const lockedTrackSet = new Set(lockedTrackIds)
  const rippleTrackIds = tracks
    .filter((track) => !track.locked && isTrackSyncLockEnabled(track))
    .map((track) => track.id)

  const targets = Array.from(new Set(itemIds))
    .flatMap((id) => itemById[id] ?? [])
    .filter((item) => (item.type === 'video' || item.type === 'audio') && !lockedTrackSet.has(item.trackId))
    .toSorted((a, b) => Number(a.type !== 'audio') - Number(b.type !== 'audio'))

  const cuts: SourceRangeCut[] = []
  const framesByItemId = new Map<string, Array<[number, number]>>()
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
  }

  const closingTrackIds = new Set([
    ...rippleTrackIds,
    ...cuts.flatMap((cut) => {
      const item = itemById[cut.itemId]
      return item ? [item.trackId] : []
    }),
  ])

  // With linked selection on, a linked partner of different media on an unlocked track that is not
  // closing with the cut would be left out of sync, so refuse before modifying the timeline.
  const linkedLeftBehind = linkedSelection
    ? cuts.flatMap((cut) => {
        const cutItem = itemById[cut.itemId]
        return getLinkedItemIds(items, cut.itemId)
          .flatMap((id) => itemById[id] ?? [])
          .filter(
            (partner) =>
              !framesByItemId.has(partner.id) &&
              !lockedTrackSet.has(partner.trackId) &&
              !closingTrackIds.has(partner.trackId) &&
              !(
                (partner.type === 'video' || partner.type === 'audio') &&
                partner.mediaId === cut.mediaId
              ) &&
              !(cutItem?.type === 'audio' && partner.type === 'audio' && partner.linkedGroupId === cutItem.linkedGroupId) &&
              framesByItemId
                .get(cut.itemId)!
                .some(([f0, f1]) => partner.from < f1 && partner.from + partner.durationInFrames > f0),
          )
          .map((partner) => partner.label)
      })
    : []

  const refusals: SourceRangeCutRefusal[] = []
  if (unmapped.length > 0) refusals.push({ kind: 'unmappedClips', names: uniqueNames(unmapped) })
  if (linkedLeftBehind.length > 0) refusals.push({ kind: 'linkedClips', names: uniqueNames(linkedLeftBehind) })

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

  return { cuts, rippleTrackIds, lockedTrackIds, refusals, rangeCount: hitKeys.size, seconds }
}

const UI_DISPLAY_KEYS = ['label', 'src', 'audioSrc', 'thumbnailUrl'] as const

function findCutParent(id: string, before: ReadonlyMap<string, TimelineItem>): TimelineItem | undefined {
  let candidate = id
  while (/(?:~cut\d+)$/.test(candidate)) {
    candidate = candidate.replace(/~cut\d+$/, '')
    const found = before.get(candidate)
    if (found) return found
  }
  return undefined
}

/**
 * The engine names a piece it splits off `<parent id>~cut<n>` but keeps an item's display keys only under its id,
 * so a new piece arrives without label, sources, origin or (on video) link. Copy them from the parent into the
 * items and the session's display metadata, assigning each cut slice its own distinct link group (matching any
 * engine-split audio sibling in the same slice) so deleting one piece never deletes other pieces of the clip.
 */
function carryDisplayKeys(before: ReadonlyMap<string, TimelineItem>): void {
  const { items, setItems } = useItemsStore.getState()
  const repairs = new Map<string, Record<string, unknown>>()
  const mergeRepair = (id: string, patch: Record<string, unknown>) => {
    repairs.set(id, { ...(repairs.get(id) ?? {}), ...patch })
  }

  const origGroupByItemId = new Map<string, string>()
  const groupsWithNewPieces = new Set<string>()
  const usedGroups = new Set<string>()
  for (const item of items) {
    if (item.linkedGroupId) usedGroups.add(item.linkedGroupId)
  }

  for (const item of items) {
    const prior = before.get(item.id)
    if (prior) {
      if (prior.linkedGroupId) origGroupByItemId.set(item.id, prior.linkedGroupId)
      continue
    }
    const parent = findCutParent(item.id, before)
    if (!parent) continue
    const repair: Record<string, unknown> = { originId: parent.originId ?? parent.id }
    for (const key of UI_DISPLAY_KEYS) {
      const value = (parent as Record<string, unknown>)[key]
      if (value) repair[key] = value
    }
    mergeRepair(item.id, repair)
    if (!parent.originId) mergeRepair(parent.id, { originId: parent.id })
    if (parent.linkedGroupId) {
      origGroupByItemId.set(item.id, parent.linkedGroupId)
      groupsWithNewPieces.add(parent.linkedGroupId)
    }
  }

  // Assign one distinct linkedGroupId per timeline slice (`from`) for every original link group that split.
  for (const origGroup of groupsWithNewPieces) {
    const members = items.filter((item) => origGroupByItemId.get(item.id) === origGroup)
    const starts = Array.from(new Set(members.map((item) => item.from))).toSorted((a, b) => a - b)
    if (starts.length <= 1) {
      for (const member of members) {
        if (!member.linkedGroupId) mergeRepair(member.id, { linkedGroupId: origGroup })
      }
      continue
    }
    let counter = 1
    const allocateGroup = () => {
      for (;;) {
        const candidate = `${origGroup}~cut${counter}`
        counter += 1
        if (!usedGroups.has(candidate)) {
          usedGroups.add(candidate)
          return candidate
        }
      }
    }
    const assignedGroups = new Set<string>()
    for (let sliceIndex = 0; sliceIndex < starts.length; sliceIndex++) {
      const start = starts[sliceIndex]!
      const sliceItems = members.filter((item) => item.from === start)
      // Prefer the engine-assigned linkedGroupId on an audio item in this slice so video & audio stay paired.
      const engineAudioGroup = sliceItems.find(
        (item) => item.type === 'audio' && item.linkedGroupId && !assignedGroups.has(item.linkedGroupId),
      )?.linkedGroupId
      const sliceGroup =
        engineAudioGroup ?? (sliceIndex === 0 && !assignedGroups.has(origGroup) ? origGroup : allocateGroup())
      assignedGroups.add(sliceGroup)
      usedGroups.add(sliceGroup)
      for (const member of sliceItems) {
        if (member.linkedGroupId !== sliceGroup) {
          mergeRepair(member.id, { linkedGroupId: sliceGroup })
        }
      }
    }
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
 * Removes `rangesByMediaId` (source seconds) from `itemIds` through a single atomic `deleteSourceRanges`
 * session command (one undo step, no partial failures). A refusal or engine error changes nothing.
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
  const lockedField = plan.lockedTrackIds.length > 0 ? { locked_track_ids: plan.lockedTrackIds } : {}
  const command: EditorCommand =
    plan.cuts.length === 1
      ? {
          op: 'deleteSourceRanges',
          ...(compositionId ? { composition_id: compositionId } : {}),
          item_id: plan.cuts[0]!.itemId,
          ranges: plan.cuts[0]!.ranges.map(({ start, end }) => ({ start, end })),
          ripple_track_ids: plan.rippleTrackIds,
          ...lockedField,
        }
      : {
          op: 'deleteSourceRanges',
          ...(compositionId ? { composition_id: compositionId } : {}),
          cuts: plan.cuts.map((cut) => ({
            item_id: cut.itemId,
            ranges: cut.ranges.map(({ start, end }) => ({ start, end })),
          })),
          ripple_track_ids: plan.rippleTrackIds,
          ...lockedField,
        }

  const before = new Map(useItemsStore.getState().items.map((item) => [item.id, item]))
  const transitionsBefore = useTransitionsStore.getState().transitions
  try {
    const delta = await useSessionStore
      .getState()
      .dispatchCommand(command, { type: label, payload: { id: plan.cuts[0]!.itemId } })
    if (!delta) throw new Error(i18n.t('textCut.engineMissing'))
    reportSessionTransitionBreakages(delta, transitionsBefore)
    carryDisplayKeys(before)
    result.cutClipCount = plan.cuts.length
    result.removedRangeCount = plan.rangeCount
    const { items, itemById } = useItemsStore.getState()
    result.newItemIds = items
      .filter((item) => !before.has(item.id) && !!itemById[item.id])
      .map((item) => item.id)
  } catch (error) {
    result.error = error instanceof Error ? error.message : String(error)
  }
  if (result.cutClipCount > 0) useTimelineSettingsStore.getState().markDirty()
  return result
}

/** The refusals as one message for a toast. */
export function sourceRangeCutRefusalMessage(refusals: readonly SourceRangeCutRefusal[]): string {
  return refusals
    .map((refusal) => i18n.t(`textCut.refusal.${refusal.kind}`, { names: refusal.names.join(', ') }))
    .join(' ')
}
