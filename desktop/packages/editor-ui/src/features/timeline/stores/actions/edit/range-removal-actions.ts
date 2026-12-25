import type { EditorCommand } from '@editor/host-bridge'
import { i18n } from '@/i18n'
import type { TimelineItem } from '@/types/timeline'
import { usePlaybackStore } from '@/shared/state/playback'
import { rateValue, toRate } from '@/studio/time'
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

interface SourceRangeCut {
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
  const exactFps = rateValue(toRate(fps))
  const span = getItemSourceSpanSeconds(item, exactFps)
  if (!span) return null
  return {
    from: item.from,
    duration: item.durationInFrames,
    sourceStart: span.start,
    speed,
    fps: exactFps,
  }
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

  // With linked selection on, a linked partner that cannot move/cut with the target (either on a
  // locked track, or of different media on an unlocked non-sync-locked track) would be left out of
  // sync, so refuse before modifying the timeline.
  const linkedLeftBehind = linkedSelection
    ? cuts.flatMap((cut) => {
        const cutItem = itemById[cut.itemId]
        const cutFrames = framesByItemId.get(cut.itemId)!
        return getLinkedItemIds(items, cut.itemId)
          .flatMap((id) => itemById[id] ?? [])
          .filter((partner) => {
            if (framesByItemId.has(partner.id)) return false
            const overlapsCut = cutFrames.some(
              ([f0, f1]) => partner.from < f1 && partner.from + partner.durationInFrames > f0,
            )
            if (!overlapsCut) return false
            if (lockedTrackSet.has(partner.trackId)) return true
            return (
              !closingTrackIds.has(partner.trackId) &&
              !(
                (partner.type === 'video' || partner.type === 'audio') &&
                partner.mediaId === cut.mediaId
              ) &&
              !(
                cutItem?.type === 'audio' &&
                partner.type === 'audio' &&
                partner.linkedGroupId === cutItem.linkedGroupId
              )
            )
          })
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

const UI_DISPLAY_KEYS = ['label', 'src', 'audioSrc', 'thumbnailUrl', 'transcriptCaptions'] as const

function findCutParent(id: string, before: ReadonlyMap<string, TimelineItem>): TimelineItem | undefined {
  let candidate = id
  while (/(?:~cut\d+)$/.test(candidate)) {
    candidate = candidate.replace(/~cut\d+$/, '')
    const found = before.get(candidate)
    if (found) return found
  }
  return undefined
}

function mergeFrameSpans(spans: ReadonlyArray<[number, number]>): Array<[number, number]> {
  const sorted = [...spans].sort((a, b) => a[0] - b[0] || a[1] - b[1])
  const out: Array<[number, number]> = []
  for (const [start, end] of sorted) {
    if (end <= start) continue
    const last = out[out.length - 1]
    if (last && start <= last[1]) {
      last[1] = Math.max(last[1], end)
    } else {
      out.push([start, end])
    }
  }
  return out
}

function remapFrameAfterRemovedSpans(
  frame: number,
  removedSpans: ReadonlyArray<[number, number]>,
  maxTimelineFrame: number,
): number {
  let shifted = frame
  for (const [start, end] of removedSpans) {
    if (frame >= end) {
      shifted -= end - start
    } else if (frame > start) {
      shifted -= frame - start
      break
    } else {
      break
    }
  }
  return Math.max(0, Math.min(shifted, maxTimelineFrame))
}

/**
 * The engine names a piece it splits off `<parent id>~cut<n>` but keeps an item's display keys only under its id,
 * so a new piece arrives without label, sources, virtual captions, or (on video) link. Copy pure display keys from
 * the parent into the items and the session's display metadata (never writing Rust-owned `originId`/`linkedGroupId`
 * into `displayMeta`), and pair split linked slices by per-parent cut lineage index so J/L-cuts stay linked.
 */
function carryDisplayKeys(before: ReadonlyMap<string, TimelineItem>): void {
  const { items, setItems } = useItemsStore.getState()
  const repairs = new Map<string, Record<string, unknown>>()
  const displayMetaRepairs = new Map<string, Record<string, unknown>>()
  const mergeRepair = (id: string, patch: Record<string, unknown>) => {
    repairs.set(id, { ...(repairs.get(id) ?? {}), ...patch })
  }
  const mergeDisplayRepair = (id: string, patch: Record<string, unknown>) => {
    displayMetaRepairs.set(id, { ...(displayMetaRepairs.get(id) ?? {}), ...patch })
  }

  const origGroupByItemId = new Map<string, string>()
  const parentIdByItemId = new Map<string, string>()
  const groupsWithNewPieces = new Set<string>()
  const usedGroups = new Set<string>()
  for (const item of items) {
    if (item.linkedGroupId) usedGroups.add(item.linkedGroupId)
  }

  for (const item of items) {
    const prior = before.get(item.id)
    if (prior) {
      parentIdByItemId.set(item.id, item.id)
      if (prior.linkedGroupId) origGroupByItemId.set(item.id, prior.linkedGroupId)
      continue
    }
    const parent = findCutParent(item.id, before)
    if (!parent) continue
    parentIdByItemId.set(item.id, parent.id)
    const displayPatch: Record<string, unknown> = {}
    for (const key of UI_DISPLAY_KEYS) {
      const value = (parent as Record<string, unknown>)[key]
      if (value) displayPatch[key] = value
    }
    const itemRepair: Record<string, unknown> = { ...displayPatch }
    if (!item.originId) {
      itemRepair.originId = parent.originId ?? parent.id
    }
    if (Object.keys(itemRepair).length > 0) mergeRepair(item.id, itemRepair)
    if (Object.keys(displayPatch).length > 0) mergeDisplayRepair(item.id, displayPatch)
    if (!parent.originId) {
      const liveParent = items.find((candidate) => candidate.id === parent.id)
      if (liveParent && !liveParent.originId) {
        mergeRepair(parent.id, { originId: parent.id })
      }
    }
    if (parent.linkedGroupId) {
      origGroupByItemId.set(item.id, parent.linkedGroupId)
      groupsWithNewPieces.add(parent.linkedGroupId)
    }
  }

  // Assign one distinct linkedGroupId per cut-lineage slice index for every original link group that split,
  // preserving J/L-cut pairings where linked video and audio start on different frames.
  for (const origGroup of groupsWithNewPieces) {
    const members = items.filter((item) => origGroupByItemId.get(item.id) === origGroup)
    const piecesByParent = new Map<string, TimelineItem[]>()
    for (const member of members) {
      const parentId = parentIdByItemId.get(member.id) ?? member.id
      const list = piecesByParent.get(parentId) ?? []
      list.push(member)
      piecesByParent.set(parentId, list)
    }
    let maxLineageCount = 0
    for (const list of piecesByParent.values()) {
      list.sort((a, b) => a.from - b.from)
      if (list.length > maxLineageCount) maxLineageCount = list.length
    }
    if (maxLineageCount <= 1) {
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
    for (let sliceIndex = 0; sliceIndex < maxLineageCount; sliceIndex++) {
      const sliceItems: TimelineItem[] = []
      for (const list of piecesByParent.values()) {
        const piece = list[sliceIndex]
        if (piece) sliceItems.push(piece)
      }
      if (sliceItems.length === 0) continue
      // Prefer the engine-assigned linkedGroupId on an audio item in this lineage slice so video & audio stay paired.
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

  if (repairs.size === 0 && displayMetaRepairs.size === 0) return
  if (repairs.size > 0) {
    setItems(items.map((item) => (repairs.has(item.id) ? ({ ...item, ...repairs.get(item.id) } as TimelineItem) : item)))
  }
  if (displayMetaRepairs.size > 0) {
    useSessionStore.setState((state) => {
      if (!state.displayMeta) return {}
      const itemsById = { ...state.displayMeta.itemsById }
      for (const [id, repair] of displayMetaRepairs) {
        itemsById[id] = { ...itemsById[id], ...repair } as Partial<TimelineItem>
      }
      return { displayMeta: { ...state.displayMeta, itemsById } }
    })
  }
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

  const beforeState = useItemsStore.getState()
  const before = new Map(beforeState.items.map((item) => [item.id, item]))
  const fps = useTimelineSettingsStore.getState().fps
  const rawRemovedSpans: Array<[number, number]> = []
  for (const cut of plan.cuts) {
    const item = beforeState.itemById[cut.itemId]
    if (!item) continue
    const win = sourceWindow(item, fps)
    if (!win) continue
    for (const range of cut.ranges) {
      const span = recordFrames(win, range)
      if (span) rawRemovedSpans.push(span)
    }
  }
  const removedSpans = mergeFrameSpans(rawRemovedSpans)
  const frameBeforeCut = usePlaybackStore.getState().currentFrame
  const transitionsBefore = useTransitionsStore.getState().transitions
  const sessionState = useSessionStore.getState()
  const baseRevision = sessionState.sessionOpen ? sessionState.revision : undefined
  try {
    const delta = await sessionState.dispatchCommand(
      command,
      { type: label, payload: { id: plan.cuts[0]!.itemId } },
      undefined,
      baseRevision,
    )
    if (!delta) throw new Error(i18n.t('textCut.engineMissing'))
    reportSessionTransitionBreakages(delta, transitionsBefore)
    carryDisplayKeys(before)
    result.cutClipCount = plan.cuts.length
    result.removedRangeCount = plan.rangeCount
    const { items, itemById } = useItemsStore.getState()
    result.newItemIds = items
      .filter((item) => !before.has(item.id) && !!itemById[item.id])
      .map((item) => item.id)
    if (removedSpans.length > 0) {
      const maxTimelineFrame = items.reduce(
        (max, item) => Math.max(max, item.from + item.durationInFrames),
        0,
      )
      const remapped = remapFrameAfterRemovedSpans(frameBeforeCut, removedSpans, maxTimelineFrame)
      if (remapped !== usePlaybackStore.getState().currentFrame) {
        usePlaybackStore.getState().setCurrentFrame(remapped)
      }
    }
  } catch (error) {
    const rawMessage = error instanceof Error ? error.message : String(error)
    const unmappedMatch = rawMessage.match(
      /item `([^`]+)` is not a video or audio clip playing its media forward at a constant speed/,
    )
    if (unmappedMatch) {
      const id = unmappedMatch[1]!
      const label = before.get(id)?.label ?? id
      result.refusals = [{ kind: 'unmappedClips', names: [label] }]
    } else {
      result.error = rawMessage
    }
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
