import type {
  AnimatableProperty,
  ItemKeyframes,
  KeyframeRef,
  VectorAnimatableProperty,
} from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import {
  getStoredVectorKeyframeId,
  getVectorPropertyProxy,
} from '@/features/editor/deps/keyframes-contract'

type MotionSelectionStorage =
  | {
      kind: 'scalar'
      property: AnimatableProperty
      keyframeId: string
    }
  | {
      kind: 'vector'
      property: VectorAnimatableProperty
      keyframeId: string
    }

interface MotionSelectionDragEntry {
  ref: KeyframeRef
  storage: MotionSelectionStorage
  initialFrame: number
  occupiedFrames: readonly number[]
}

export interface MotionSelectionDragState {
  entries: MotionSelectionDragEntry[]
  spansMultipleItems: boolean
  minDeltaFrames: number
  maxDeltaFrames: number
}

export interface MotionSelectionFrameUpdates {
  scalar: Array<{
    itemId: string
    property: AnimatableProperty
    keyframeId: string
    frame: number
  }>
  vector: Array<{
    itemId: string
    property: VectorAnimatableProperty
    keyframeId: string
    frame: number
  }>
}

export interface MotionSelectionTimeRange {
  startFrame: number
  endFrame: number
  keyframeCount: number
  itemCount: number
}

function getVectorStorage(ref: KeyframeRef): MotionSelectionStorage | null {
  const proxy = getVectorPropertyProxy(ref.property)
  return proxy
    ? {
        kind: 'vector',
        property: proxy.property,
        keyframeId: getStoredVectorKeyframeId(ref.keyframeId, proxy.axis),
      }
    : null
}

function getStorageKey(itemId: string, storage: MotionSelectionStorage): string {
  return `${itemId}:${storage.kind}:${storage.property}:${storage.keyframeId}`
}

function getStorageGroupKey(itemId: string, storage: MotionSelectionStorage): string {
  return `${itemId}:${storage.kind}:${storage.property}`
}

function resolveStorage(
  itemKeyframes: ItemKeyframes,
  ref: KeyframeRef,
): { storage: MotionSelectionStorage; frame: number } | null {
  const scalarKeyframe = itemKeyframes.properties
    .find((property) => property.property === ref.property)
    ?.keyframes.find((keyframe) => keyframe.id === ref.keyframeId)
  if (scalarKeyframe) {
    return {
      storage: { kind: 'scalar', property: ref.property, keyframeId: ref.keyframeId },
      frame: scalarKeyframe.frame,
    }
  }

  const vectorStorage = getVectorStorage(ref)
  if (!vectorStorage || vectorStorage.kind !== 'vector') return null
  const vectorKeyframe = itemKeyframes.vectorProperties
    ?.find((property) => property.property === vectorStorage.property)
    ?.keyframes.find((keyframe) => keyframe.id === vectorStorage.keyframeId)
  return vectorKeyframe ? { storage: vectorStorage, frame: vectorKeyframe.frame } : null
}

function getStorageKeyframes(itemKeyframes: ItemKeyframes, storage: MotionSelectionStorage) {
  return storage.kind === 'scalar'
    ? (itemKeyframes.properties.find((property) => property.property === storage.property)
        ?.keyframes ?? [])
    : (itemKeyframes.vectorProperties?.find(
        (property) => property.property === storage.property,
      )?.keyframes ?? [])
}

export function mergeMotionKeyframeSelection(
  currentSelection: readonly KeyframeRef[],
  itemId: string,
  nextItemSelection: readonly KeyframeRef[],
  preserveExternalSelection: boolean,
): KeyframeRef[] {
  if (!preserveExternalSelection) return [...nextItemSelection]
  return [
    ...currentSelection.filter((reference) => reference.itemId !== itemId),
    ...nextItemSelection,
  ]
}

function collectMotionSelectionEntries(
  selection: readonly KeyframeRef[],
  keyframesByItemId: Readonly<Record<string, ItemKeyframes>>,
  itemById: Readonly<Record<string, TimelineItem>>,
): MotionSelectionDragEntry[] {
  const entries: MotionSelectionDragEntry[] = []
  const seenStorageKeys = new Set<string>()
  for (const ref of selection) {
    const itemKeyframes = keyframesByItemId[ref.itemId]
    if (!itemKeyframes || !itemById[ref.itemId]) continue
    const resolved = resolveStorage(itemKeyframes, ref)
    if (!resolved) continue
    const storageKey = getStorageKey(ref.itemId, resolved.storage)
    if (seenStorageKeys.has(storageKey)) continue
    seenStorageKeys.add(storageKey)
    entries.push({
      ref,
      storage: resolved.storage,
      initialFrame: resolved.frame,
      occupiedFrames: [],
    })
  }
  return entries
}

function lowerBound(frames: readonly number[], target: number): number {
  let low = 0
  let high = frames.length
  while (low < high) {
    const mid = Math.floor((low + high) / 2)
    if (frames[mid]! < target) low = mid + 1
    else high = mid
  }
  return low
}

export function buildMotionSelectionDragState(
  selection: readonly KeyframeRef[],
  keyframesByItemId: Readonly<Record<string, ItemKeyframes>>,
  itemById: Readonly<Record<string, TimelineItem>>,
): MotionSelectionDragState | null {
  const entries = collectMotionSelectionEntries(selection, keyframesByItemId, itemById)
  if (entries.length === 0) return null
  let minDeltaFrames = -Infinity
  let maxDeltaFrames = Infinity
  for (const group of groupMotionSelectionEntries(entries).values()) {
    const first = group[0]!
    const item = itemById[first.ref.itemId]!
    const itemKeyframes = keyframesByItemId[first.ref.itemId]!
    const selectedIds = new Set(group.map((entry) => entry.storage.keyframeId))
    const stationary = getStorageKeyframes(itemKeyframes, first.storage)
      .filter((key) => !selectedIds.has(key.id))
      .map((key) => key.frame)
      .sort((a, b) => a - b)
    const lastFrame = Math.max(0, item.durationInFrames - 1)
    // Share one sparse list per lane. Enumerating all free frames for every
    // selected key can exhaust renderer memory on long compositions.
    const occupied = stationary.filter((frame, index) =>
      Number.isInteger(frame) && frame >= 0 && frame <= lastFrame && frame !== stationary[index - 1])
    for (const entry of group) {
      entry.occupiedFrames = occupied
      const next = lowerBound(stationary, entry.initialFrame)
      // Join can leave subframe keys less than one frame apart. Bound the
      // integer displacement strictly between neighbours and keep zero valid.
      const previousDelta = (stationary[next - 1] ?? -Infinity) - entry.initialFrame
      const nextDelta = (stationary[next] ?? Infinity) - entry.initialFrame
      const min = Math.max(Math.ceil(-entry.initialFrame), Math.floor(previousDelta) + 1)
      const max = Math.min(Math.floor(lastFrame - entry.initialFrame), Math.ceil(nextDelta) - 1)
      minDeltaFrames = Math.max(minDeltaFrames, Math.min(0, min))
      maxDeltaFrames = Math.min(maxDeltaFrames, Math.max(0, max))
    }
  }

  return {
    entries,
    spansMultipleItems: new Set(entries.map((entry) => entry.ref.itemId)).size > 1,
    minDeltaFrames,
    maxDeltaFrames,
  }
}

// The i-th occupied frame has occupied[i] - i free frames before it. Find
// how many such obstacles precede the requested index in the free-frame list.
function freeFrameAt(occupied: readonly number[], index: number): number {
  let low = 0
  let high = occupied.length
  while (low < high) {
    const mid = Math.floor((low + high) / 2)
    if (occupied[mid]! - mid <= index) low = mid + 1
    else high = mid
  }
  return index + low
}

function findClosestFrameIndex(
  occupied: readonly number[],
  targetFrame: number,
  minIndex: number,
  maxIndex: number,
): number {
  const before = Math.ceil(targetFrame) - lowerBound(occupied, targetFrame)
  const upperIndex = Math.max(minIndex, Math.min(maxIndex, before))
  const lowerIndex = Math.max(minIndex, upperIndex - 1)
  const upperDistance = Math.abs(freeFrameAt(occupied, upperIndex) - targetFrame)
  const lowerDistance = Math.abs(freeFrameAt(occupied, lowerIndex) - targetFrame)
  return lowerDistance <= upperDistance ? lowerIndex : upperIndex
}

export function getMotionSelectionTimeRange(
  state: MotionSelectionDragState,
  itemById: Readonly<Record<string, TimelineItem>>,
): MotionSelectionTimeRange | null {
  const absoluteFrames = state.entries.flatMap((entry) => {
    const item = itemById[entry.ref.itemId]
    return item ? [item.from + entry.initialFrame] : []
  })
  if (absoluteFrames.length === 0) return null
  return {
    startFrame: Math.min(...absoluteFrames),
    endFrame: Math.max(...absoluteFrames),
    keyframeCount: state.entries.length,
    itemCount: new Set(state.entries.map((entry) => entry.ref.itemId)).size,
  }
}

function getMotionRetimeScale(
  range: MotionSelectionTimeRange,
  edge: 'start' | 'end',
  requestedEdgeFrame: number,
  compositionDurationInFrames: number,
): { pivotFrame: number; scale: number } {
  const maxCompositionFrame = Math.max(0, compositionDurationInFrames - 1)
  const nextEdgeFrame =
    edge === 'start'
      ? Math.max(0, Math.min(range.endFrame - 1, Math.round(requestedEdgeFrame)))
      : Math.max(range.startFrame + 1, Math.min(maxCompositionFrame, Math.round(requestedEdgeFrame)))
  const pivotFrame = edge === 'start' ? range.endFrame : range.startFrame
  const initialEdgeFrame = edge === 'start' ? range.startFrame : range.endFrame
  return {
    pivotFrame,
    scale: (nextEdgeFrame - pivotFrame) / (initialEdgeFrame - pivotFrame),
  }
}

function groupMotionSelectionEntries(
  entries: readonly MotionSelectionDragEntry[],
): Map<string, MotionSelectionDragEntry[]> {
  const entriesByGroup = new Map<string, MotionSelectionDragEntry[]>()
  for (const entry of entries) {
    const groupKey = getStorageGroupKey(entry.ref.itemId, entry.storage)
    const groupEntries = entriesByGroup.get(groupKey) ?? []
    groupEntries.push(entry)
    entriesByGroup.set(groupKey, groupEntries)
  }
  return entriesByGroup
}

function buildRetimedFrameMap(
  entriesByGroup: ReadonlyMap<string, MotionSelectionDragEntry[]>,
  itemById: Readonly<Record<string, TimelineItem>>,
  pivotFrame: number,
  scale: number,
): Map<string, number> {
  const nextFrameByStorageKey = new Map<string, number>()
  for (const entries of entriesByGroup.values()) {
    const sortedEntries = entries.toSorted((left, right) => left.initialFrame - right.initialFrame)
    const occupied = sortedEntries[0]!.occupiedFrames
    const item = itemById[sortedEntries[0]!.ref.itemId]!
    const availableCount = Math.max(1, item.durationInFrames) - occupied.length
    if (availableCount < sortedEntries.length) continue
    let previousAvailableIndex = -1
    for (let index = 0; index < sortedEntries.length; index += 1) {
      const entry = sortedEntries[index]!
      const initialAbsoluteFrame = item.from + entry.initialFrame
      const targetLocalFrame =
        pivotFrame + Math.round((initialAbsoluteFrame - pivotFrame) * scale) - item.from
      const availableIndex = findClosestFrameIndex(
        occupied,
        targetLocalFrame,
        previousAvailableIndex + 1,
        availableCount - (sortedEntries.length - index),
      )
      previousAvailableIndex = availableIndex
      nextFrameByStorageKey.set(
        getStorageKey(entry.ref.itemId, entry.storage),
        freeFrameAt(occupied, availableIndex),
      )
    }
  }
  return nextFrameByStorageKey
}

function appendMotionFrameUpdate(
  updates: MotionSelectionFrameUpdates,
  entry: MotionSelectionDragEntry,
  frame: number,
): void {
  if (entry.storage.kind === 'scalar') {
    updates.scalar.push({
      itemId: entry.ref.itemId,
      property: entry.storage.property,
      keyframeId: entry.storage.keyframeId,
      frame,
    })
    return
  }
  updates.vector.push({
    itemId: entry.ref.itemId,
    property: entry.storage.property,
    keyframeId: entry.storage.keyframeId,
    frame,
  })
}

export function buildMotionSelectionRetimeUpdates(
  state: MotionSelectionDragState,
  itemById: Readonly<Record<string, TimelineItem>>,
  edge: 'start' | 'end',
  requestedEdgeFrame: number,
  compositionDurationInFrames: number,
): MotionSelectionFrameUpdates {
  const range = getMotionSelectionTimeRange(state, itemById)
  if (!range || range.startFrame === range.endFrame) {
    return buildMotionSelectionFrameUpdates(state, 0)
  }
  const retime = getMotionRetimeScale(
    range,
    edge,
    requestedEdgeFrame,
    compositionDurationInFrames,
  )
  const entriesByGroup = groupMotionSelectionEntries(state.entries)
  const nextFrameByStorageKey = buildRetimedFrameMap(
    entriesByGroup,
    itemById,
    retime.pivotFrame,
    retime.scale,
  )
  const updates: MotionSelectionFrameUpdates = { scalar: [], vector: [] }
  for (const entry of state.entries) {
    const frame =
      nextFrameByStorageKey.get(getStorageKey(entry.ref.itemId, entry.storage)) ??
      entry.initialFrame
    appendMotionFrameUpdate(updates, entry, frame)
  }
  return updates
}

function constrainMotionSelectionDelta(
  state: MotionSelectionDragState,
  requestedDeltaFrames: number,
): number {
  return Math.max(
    state.minDeltaFrames,
    Math.min(state.maxDeltaFrames, Math.round(requestedDeltaFrames)),
  )
}

export function buildMotionSelectionFrameUpdates(
  state: MotionSelectionDragState,
  requestedDeltaFrames: number,
): MotionSelectionFrameUpdates {
  const deltaFrames = constrainMotionSelectionDelta(state, requestedDeltaFrames)
  const updates: MotionSelectionFrameUpdates = { scalar: [], vector: [] }
  for (const entry of state.entries) {
    appendMotionFrameUpdate(updates, entry, entry.initialFrame + deltaFrames)
  }
  return updates
}

function getSelectedStorageKeys(
  keyframesByItemId: Readonly<Record<string, ItemKeyframes>>,
  selectedKeyframes: readonly KeyframeRef[],
): Set<string> {
  const selectedStorageKeys = new Set<string>()
  for (const ref of selectedKeyframes) {
    const itemKeyframes = keyframesByItemId[ref.itemId]
    if (!itemKeyframes) continue
    const resolved = resolveStorage(itemKeyframes, ref)
    if (resolved) selectedStorageKeys.add(getStorageKey(ref.itemId, resolved.storage))
  }
  return selectedStorageKeys
}

function addScalarSnapFrames(
  frames: Set<number>,
  selectedStorageKeys: ReadonlySet<string>,
  itemId: string,
  item: TimelineItem,
  itemKeyframes: ItemKeyframes,
): void {
  for (const property of itemKeyframes.properties) {
    for (const keyframe of property.keyframes) {
      const storage: MotionSelectionStorage = {
        kind: 'scalar',
        property: property.property,
        keyframeId: keyframe.id,
      }
      if (!selectedStorageKeys.has(getStorageKey(itemId, storage))) {
        frames.add(item.from + keyframe.frame)
      }
    }
  }
}

function addVectorSnapFrames(
  frames: Set<number>,
  selectedStorageKeys: ReadonlySet<string>,
  itemId: string,
  item: TimelineItem,
  itemKeyframes: ItemKeyframes,
): void {
  for (const property of itemKeyframes.vectorProperties ?? []) {
    for (const keyframe of property.keyframes) {
      const storage: MotionSelectionStorage = {
        kind: 'vector',
        property: property.property,
        keyframeId: keyframe.id,
      }
      if (!selectedStorageKeys.has(getStorageKey(itemId, storage))) {
        frames.add(item.from + keyframe.frame)
      }
    }
  }
}

export function getMotionCompositionSnapFrames(
  keyframesByItemId: Readonly<Record<string, ItemKeyframes>>,
  itemById: Readonly<Record<string, TimelineItem>>,
  selectedKeyframes: readonly KeyframeRef[],
): number[] {
  const selectedStorageKeys = getSelectedStorageKeys(keyframesByItemId, selectedKeyframes)
  const frames = new Set<number>()
  for (const [itemId, itemKeyframes] of Object.entries(keyframesByItemId)) {
    const item = itemById[itemId]
    if (!item) continue
    frames.add(item.from)
    frames.add(item.from + Math.max(0, item.durationInFrames - 1))
    addScalarSnapFrames(frames, selectedStorageKeys, itemId, item, itemKeyframes)
    addVectorSnapFrames(frames, selectedStorageKeys, itemId, item, itemKeyframes)
  }
  return [...frames]
}
