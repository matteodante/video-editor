import type { AudioItem, TextItem, TimelineItem, VideoItem } from '@/types/timeline'
import { getTextItemPlainText } from '@/shared/utils/text-item-spans'
import { useTransitionsStore } from './transitions-store'

export interface ItemsIndexState {
  items: TimelineItem[]
  itemsByTrackId: Record<string, TimelineItem[]>
  itemById: Record<string, TimelineItem>
  itemsByLinkedGroupId: Record<string, TimelineItem[]>
  linkedItemsByItemId: Record<string, TimelineItem[]>
  captionIdsByClipId: Record<string, string[]>
  maxItemEndFrame: number
}

type TrackRelationTarget = Pick<TimelineItem, 'id' | 'from' | 'durationInFrames'>

interface TrackBoundaryCandidate {
  item: TimelineItem
  order: number
}

interface TrackRelationIndex {
  candidatesByStart: Map<number, TrackBoundaryCandidate[]>
  candidatesByEnd: Map<number, TrackBoundaryCandidate[]>
  itemById: Map<string, TimelineItem>
  sortedEndFrames: number[]
  relationsByItemId: Map<string, TrackItemRelations>
}

export interface TrackItemRelations {
  neighborKey: string
  leftNeighbor: TimelineItem | null
  rightNeighbor: TimelineItem | null
  gapBeforeFrames: number
  dragNeighborIds: {
    leftId: string | null
    rightId: string | null
  }
}

const EMPTY_TRACK_ITEM_RELATIONS: TrackItemRelations = Object.freeze({
  neighborKey: '|',
  leftNeighbor: null,
  rightNeighbor: null,
  gapBeforeFrames: 0,
  dragNeighborIds: Object.freeze({
    leftId: null,
    rightId: null,
  }),
})

const trackRelationIndexCache = new WeakMap<ReadonlyArray<TimelineItem>, TrackRelationIndex>()

function appendBoundaryCandidate(
  map: Map<number, TrackBoundaryCandidate[]>,
  frame: number,
  candidate: TrackBoundaryCandidate,
) {
  const candidates = map.get(frame)
  if (candidates) {
    candidates.push(candidate)
  } else {
    map.set(frame, [candidate])
  }
}

function findFirstCandidate(
  candidates: TrackBoundaryCandidate[] | undefined,
  targetId: string,
  include: (candidate: TrackBoundaryCandidate) => boolean = () => true,
): TrackBoundaryCandidate | null {
  if (!candidates) return null
  for (const candidate of candidates) {
    if (candidate.item.id !== targetId && include(candidate)) {
      return candidate
    }
  }
  return null
}

function findLastCandidate(
  candidates: TrackBoundaryCandidate[] | undefined,
  targetId: string,
  include: (candidate: TrackBoundaryCandidate) => boolean = () => true,
  maxOrder = Number.POSITIVE_INFINITY,
): TrackBoundaryCandidate | null {
  if (!candidates) return null
  for (let index = candidates.length - 1; index >= 0; index--) {
    const candidate = candidates[index]!
    if (candidate.order <= maxOrder && candidate.item.id !== targetId && include(candidate)) {
      return candidate
    }
  }
  return null
}

function findPreviousEndFrame(
  index: TrackRelationIndex,
  targetId: string,
  targetStart: number,
): number {
  let low = 0
  let high = index.sortedEndFrames.length
  while (low < high) {
    const middle = (low + high) >>> 1
    if (index.sortedEndFrames[middle]! <= targetStart) {
      low = middle + 1
    } else {
      high = middle
    }
  }

  for (let frameIndex = low - 1; frameIndex >= 0; frameIndex--) {
    const endFrame = index.sortedEndFrames[frameIndex]!
    const candidates = index.candidatesByEnd.get(endFrame)
    if (candidates?.some((candidate) => candidate.item.id !== targetId)) {
      return endFrame
    }
  }
  return 0
}

function resolveTrackItemRelations(
  index: TrackRelationIndex,
  target: TrackRelationTarget,
): TrackItemRelations {
  const targetEnd = target.from + target.durationInFrames
  const leftCandidates = index.candidatesByEnd.get(target.from)
  const rightCandidates = index.candidatesByStart.get(targetEnd)
  const isRightOnlyCandidate = (candidate: TrackBoundaryCandidate) =>
    candidate.item.from + candidate.item.durationInFrames !== target.from

  const firstLeft = findFirstCandidate(leftCandidates, target.id)
  const firstRight = findFirstCandidate(rightCandidates, target.id)
  const keyLeft = findLastCandidate(leftCandidates, target.id)
  const keyRight = findLastCandidate(rightCandidates, target.id, isRightOnlyCandidate)

  const firstDragLeft = firstLeft
  const firstDragRight = findFirstCandidate(rightCandidates, target.id, isRightOnlyCandidate)
  const dragStopOrder =
    firstDragLeft && firstDragRight
      ? Math.max(firstDragLeft.order, firstDragRight.order)
      : Number.POSITIVE_INFINITY
  const dragLeft = findLastCandidate(leftCandidates, target.id, () => true, dragStopOrder)
  const dragRight = findLastCandidate(
    rightCandidates,
    target.id,
    isRightOnlyCandidate,
    dragStopOrder,
  )

  const previousEndFrame = findPreviousEndFrame(index, target.id, target.from)

  return {
    neighborKey: `${keyLeft?.item.id ?? ''}|${keyRight?.item.id ?? ''}`,
    leftNeighbor: firstLeft?.item ?? null,
    rightNeighbor: firstRight?.item ?? null,
    gapBeforeFrames: Math.max(0, target.from - previousEndFrame),
    dragNeighborIds: {
      leftId: dragLeft?.item.id ?? null,
      rightId: dragRight?.item.id ?? null,
    },
  }
}

function buildTrackRelationIndex(trackItems: ReadonlyArray<TimelineItem>): TrackRelationIndex {
  const index: TrackRelationIndex = {
    candidatesByStart: new Map(),
    candidatesByEnd: new Map(),
    itemById: new Map(),
    sortedEndFrames: [],
    relationsByItemId: new Map(),
  }

  for (let order = 0; order < trackItems.length; order++) {
    const item = trackItems[order]!
    const candidate = { item, order }
    index.itemById.set(item.id, item)
    appendBoundaryCandidate(index.candidatesByStart, item.from, candidate)
    appendBoundaryCandidate(index.candidatesByEnd, item.from + item.durationInFrames, candidate)
  }
  index.sortedEndFrames = [...index.candidatesByEnd.keys()].sort((left, right) => left - right)

  for (const item of trackItems) {
    index.relationsByItemId.set(item.id, resolveTrackItemRelations(index, item))
  }

  return index
}

export function getTrackItemRelations(
  trackItems: ReadonlyArray<TimelineItem> | undefined,
  target: TrackRelationTarget,
): TrackItemRelations {
  if (!trackItems || trackItems.length === 0) {
    if (target.from <= 0) return EMPTY_TRACK_ITEM_RELATIONS
    return {
      ...EMPTY_TRACK_ITEM_RELATIONS,
      gapBeforeFrames: target.from,
    }
  }

  let index = trackRelationIndexCache.get(trackItems)
  if (!index) {
    index = buildTrackRelationIndex(trackItems)
    trackRelationIndexCache.set(trackItems, index)
  }

  const storedItem = index.itemById.get(target.id)
  if (
    storedItem &&
    storedItem.from === target.from &&
    storedItem.durationInFrames === target.durationInFrames
  ) {
    return index.relationsByItemId.get(target.id) ?? EMPTY_TRACK_ITEM_RELATIONS
  }

  return resolveTrackItemRelations(index, target)
}

function areItemArraysEqual(a: TimelineItem[] | undefined, b: TimelineItem[]): boolean {
  if (!a || a.length !== b.length) return false
  for (let i = 0; i < b.length; i++) {
    if (a[i] !== b[i]) return false
  }
  return true
}

function areStringArraysEqual(a: string[] | undefined, b: string[]): boolean {
  if (!a || a.length !== b.length) return false
  for (let i = 0; i < b.length; i++) {
    if (a[i] !== b[i]) return false
  }
  return true
}

function buildItemsByTrackId(
  items: TimelineItem[],
  previous: Record<string, TimelineItem[]>,
): Record<string, TimelineItem[]> {
  const grouped: Record<string, TimelineItem[]> = {}
  for (const item of items) {
    ;(grouped[item.trackId] ??= []).push(item)
  }

  const next: Record<string, TimelineItem[]> = {}
  for (const [trackId, trackItems] of Object.entries(grouped)) {
    const previousTrackItems = previous[trackId]
    next[trackId] =
      previousTrackItems && areItemArraysEqual(previousTrackItems, trackItems)
        ? previousTrackItems
        : trackItems
  }

  return next
}

function buildItemsByLinkedGroupId(
  items: TimelineItem[],
  previous: Record<string, TimelineItem[]>,
): Record<string, TimelineItem[]> {
  const grouped: Record<string, TimelineItem[]> = {}
  for (const item of items) {
    if (item.linkedGroupId) {
      ;(grouped[item.linkedGroupId] ??= []).push(item)
    }
  }

  const next: Record<string, TimelineItem[]> = {}
  for (const [groupId, groupItems] of Object.entries(grouped)) {
    const previousGroupItems = previous[groupId]
    next[groupId] =
      previousGroupItems && areItemArraysEqual(previousGroupItems, groupItems)
        ? previousGroupItems
        : groupItems
  }

  return next
}

function isCaptionableClip(item: TimelineItem): item is AudioItem | VideoItem {
  return (
    (item.type === 'audio' || item.type === 'video') &&
    typeof item.mediaId === 'string' &&
    item.mediaId.length > 0
  )
}

function isLegacyGeneratedCaptionItem(item: TimelineItem): item is TextItem {
  const plainText = item.type === 'text' ? getTextItemPlainText(item) : ''
  return (
    item.type === 'text' &&
    !item.captionSource &&
    typeof item.mediaId === 'string' &&
    item.mediaId.length > 0 &&
    plainText.trim().length > 0 &&
    item.label === plainText.slice(0, 48)
  )
}

let captionCacheItems: TimelineItem[] | null = null
let captionCacheSet: Set<string> = new Set()

export function selectReplaceableCaptionClipIds(state: { items: TimelineItem[] }): Set<string> {
  if (captionCacheItems === state.items) return captionCacheSet
  captionCacheItems = state.items
  captionCacheSet = buildReplaceableCaptionClipIds(state.items, {
    includeVirtualTranscriptCaptions: true,
  })
  return captionCacheSet
}

let captionItemCacheItems: TimelineItem[] | null = null
let captionItemCacheSet: Set<string> = new Set()

export function selectCaptionItemClipIds(state: { items: TimelineItem[] }): Set<string> {
  if (captionItemCacheItems === state.items) return captionItemCacheSet
  captionItemCacheItems = state.items
  captionItemCacheSet = buildReplaceableCaptionClipIds(state.items, {
    includeVirtualTranscriptCaptions: false,
  })
  return captionItemCacheSet
}

let consolidatableCaptionItems: TimelineItem[] | null = null
let consolidatableCaptionClipIds: Set<string> = new Set()

export function selectConsolidatableCaptionClipIds(state: {
  items: TimelineItem[]
}): Set<string> {
  if (consolidatableCaptionItems === state.items) return consolidatableCaptionClipIds
  const ids = new Set<string>()
  for (const item of state.items) {
    if (item.type !== 'text') continue
    const source = item.captionSource
    if (
      source &&
      (source.type === 'embedded-subtitles' || source.type === 'subtitle-import') &&
      source.clipId
    ) {
      ids.add(source.clipId)
    }
  }
  consolidatableCaptionItems = state.items
  consolidatableCaptionClipIds = ids
  return ids
}

let audioGraphItemsCacheItems: TimelineItem[] | null = null
let audioGraphItemsCache: TimelineItem[] = []

export function selectAudioGraphItems(state: { items: TimelineItem[] }): TimelineItem[] {
  if (audioGraphItemsCacheItems === state.items) return audioGraphItemsCache
  audioGraphItemsCacheItems = state.items
  audioGraphItemsCache = state.items.filter(
    (item) => item.type === 'audio' || item.type === 'video' || item.type === 'composition',
  )
  return audioGraphItemsCache
}

let itemIdsCacheItems: TimelineItem[] | null = null
let itemIdsCache: string[] = []

export function selectItemIds(state: { items: TimelineItem[] }): string[] {
  if (itemIdsCacheItems === state.items) return itemIdsCache
  itemIdsCacheItems = state.items
  itemIdsCache = state.items.map((item) => item.id)
  return itemIdsCache
}

function hasVirtualTranscriptCaptions(item: TimelineItem): boolean {
  return (
    isCaptionableClip(item) &&
    item.transcriptCaptions?.type === 'transcript' &&
    item.transcriptCaptions.cues.length > 0
  )
}

function buildReplaceableCaptionClipIds(
  items: TimelineItem[],
  options: { includeVirtualTranscriptCaptions: boolean },
): Set<string> {
  const ids = new Set<string>()
  const clipsByMediaId: Record<string, Array<AudioItem | VideoItem>> = {}

  for (const item of items) {
    if (
      item.type === 'text' &&
      item.captionSource?.type === 'transcript' &&
      item.captionSource.clipId
    ) {
      ids.add(item.captionSource.clipId)
      continue
    }

    if (item.type === 'subtitle' && item.source?.type === 'transcript' && item.source.clipId) {
      ids.add(item.source.clipId)
      continue
    }

    if (options.includeVirtualTranscriptCaptions && hasVirtualTranscriptCaptions(item)) {
      ids.add(item.id)
    }

    if (isCaptionableClip(item)) {
      const mediaId = item.mediaId
      if (!mediaId) continue
      ;(clipsByMediaId[mediaId] ??= []).push(item)
    }
  }

  for (const clips of Object.values(clipsByMediaId)) {
    clips.sort((left, right) => left.from - right.from)
  }

  for (const item of items) {
    if (!isLegacyGeneratedCaptionItem(item) || !item.mediaId) {
      continue
    }

    const mediaId = item.mediaId
    const itemEnd = item.from + item.durationInFrames
    const candidateClips = clipsByMediaId[mediaId]
    if (!candidateClips) {
      continue
    }

    for (const clip of candidateClips) {
      if (clip.from > item.from) {
        break
      }

      const clipEnd = clip.from + clip.durationInFrames
      if (item.from >= clip.from && itemEnd <= clipEnd) {
        ids.add(clip.id)
      }
    }
  }

  return ids
}

function isMediaPair(left: TimelineItem, right: TimelineItem): boolean {
  return (
    (left.type === 'video' && right.type === 'audio') ||
    (left.type === 'audio' && right.type === 'video')
  )
}

function isLegacyLinkCandidate(item: TimelineItem): item is AudioItem | VideoItem {
  return (
    !item.linkedGroupId &&
    isCaptionableClip(item) &&
    typeof item.originId === 'string' &&
    item.originId.length > 0
  )
}

function isLegacyLinkedPair(anchor: TimelineItem, candidate: TimelineItem): boolean {
  if (!isMediaPair(anchor, candidate)) return false
  if (!anchor.originId || anchor.originId !== candidate.originId) return false
  if (!anchor.mediaId || anchor.mediaId !== candidate.mediaId) return false
  return anchor.from === candidate.from && anchor.durationInFrames === candidate.durationInFrames
}

function buildLinkedItemsByItemId(
  items: TimelineItem[],
  itemsByLinkedGroupId: Record<string, TimelineItem[]>,
  previous: Record<string, TimelineItem[]>,
): Record<string, TimelineItem[]> {
  const next: Record<string, TimelineItem[]> = {}

  for (const groupItems of Object.values(itemsByLinkedGroupId)) {
    if (groupItems.length <= 1) {
      continue
    }

    for (const item of groupItems) {
      next[item.id] = groupItems
    }
  }

  const legacyGroups: Record<string, TimelineItem[]> = {}
  for (const item of items) {
    if (!isLegacyLinkCandidate(item)) {
      continue
    }

    const key = `${item.originId}|${item.mediaId}|${item.from}|${item.durationInFrames}`
    ;(legacyGroups[key] ??= []).push(item)
  }

  for (const groupItems of Object.values(legacyGroups)) {
    if (groupItems.length <= 1) {
      continue
    }

    for (const anchor of groupItems) {
      const linkedItems = groupItems.filter(
        (candidate) => candidate.id === anchor.id || isLegacyLinkedPair(anchor, candidate),
      )

      if (linkedItems.length <= 1) {
        continue
      }

      const previousLinkedItems = previous[anchor.id]
      next[anchor.id] =
        previousLinkedItems && areItemArraysEqual(previousLinkedItems, linkedItems)
          ? previousLinkedItems
          : linkedItems
    }
  }

  return next
}

function buildItemById(
  items: TimelineItem[],
  previous: Record<string, TimelineItem>,
): Record<string, TimelineItem> {
  const next: Record<string, TimelineItem> = {}
  for (const item of items) {
    const previousItem = previous[item.id]
    next[item.id] = previousItem !== undefined && previousItem === item ? previousItem : item
  }
  return next
}

function buildCaptionIdsByClipId(
  items: TimelineItem[],
  previous: Record<string, string[]>,
): Record<string, string[]> {
  const grouped: Record<string, string[]> = {}
  for (const item of items) {
    if (item.type !== 'text') continue
    const clipId = item.captionSource?.clipId
    if (clipId) {
      ;(grouped[clipId] ??= []).push(item.id)
    }
  }

  const next: Record<string, string[]> = {}
  for (const [clipId, ids] of Object.entries(grouped)) {
    const previousIds = previous[clipId]
    next[clipId] = previousIds && areStringArraysEqual(previousIds, ids) ? previousIds : ids
  }
  return next
}

export function buildItemsMediaDependencyIds(items: TimelineItem[]): string[] {
  const mediaIds = new Set<string>()
  for (const item of items) {
    if (item.mediaId) {
      mediaIds.add(item.mediaId)
    }
  }
  return [...mediaIds].sort()
}

export function buildMediaDependencyKey(mediaDependencyIds: string[]): string {
  return mediaDependencyIds.join('|')
}

function computeMaxItemEndFrame(items: TimelineItem[]): number {
  let max = 0
  for (const item of items) {
    const end = item.from + item.durationInFrames
    if (end > max) max = end
  }
  return max
}

export function withItemIndexes(
  items: TimelineItem[],
  previous: Pick<
    ItemsIndexState,
    | 'itemsByTrackId'
    | 'itemById'
    | 'itemsByLinkedGroupId'
    | 'linkedItemsByItemId'
    | 'captionIdsByClipId'
  >,
): ItemsIndexState {
  const itemsByLinkedGroupId = buildItemsByLinkedGroupId(items, previous.itemsByLinkedGroupId)
  return {
    items,
    itemsByTrackId: buildItemsByTrackId(items, previous.itemsByTrackId),
    itemById: buildItemById(items, previous.itemById),
    itemsByLinkedGroupId,
    linkedItemsByItemId: buildLinkedItemsByItemId(
      items,
      itemsByLinkedGroupId,
      previous.linkedItemsByItemId,
    ),
    captionIdsByClipId: buildCaptionIdsByClipId(items, previous.captionIdsByClipId),
    maxItemEndFrame: computeMaxItemEndFrame(items),
  }
}

export function getTransitionLinkedIds(itemId: string): Set<string> {
  const transitions = useTransitionsStore.getState().transitions
  const linkedIds = new Set<string>()
  for (const t of transitions) {
    if (t.leftClipId === itemId) linkedIds.add(t.rightClipId)
    if (t.rightClipId === itemId) linkedIds.add(t.leftClipId)
  }
  return linkedIds
}

export function buildRippleShiftByItemId(
  items: TimelineItem[],
  deletedItems: TimelineItem[],
  linkedItemsByItemId: Record<string, TimelineItem[]> = {},
): Map<string, number> {
  const shiftByItemId = new Map<string, number>()

  for (const item of items) {
    let shiftAmount = 0
    for (const deletedItem of deletedItems) {
      if (
        deletedItem.trackId === item.trackId &&
        deletedItem.from + deletedItem.durationInFrames <= item.from
      ) {
        shiftAmount += deletedItem.durationInFrames
      }
    }
    shiftByItemId.set(item.id, shiftAmount)
  }

  const visited = new Set<string>()
  for (const item of items) {
    if (visited.has(item.id)) continue

    const linkedItems = linkedItemsByItemId[item.id] ?? [item]
    for (const linkedItem of linkedItems) {
      visited.add(linkedItem.id)
    }

    if (linkedItems.length <= 1) continue

    let groupShift = 0
    for (const linkedItem of linkedItems) {
      groupShift = Math.max(groupShift, shiftByItemId.get(linkedItem.id) ?? 0)
    }

    if (groupShift <= 0) continue

    for (const linkedItem of linkedItems) {
      shiftByItemId.set(linkedItem.id, groupShift)
    }
  }

  return shiftByItemId
}
