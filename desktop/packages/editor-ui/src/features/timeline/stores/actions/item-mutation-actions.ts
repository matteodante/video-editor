import type { EditorCommand } from '@editor/host-bridge'
import type { ItemKeyframes } from '@/types/keyframe'
import type { GltfItem, TimelineItem, TimelineTrack, VideoItem } from '@/types/timeline'
import { useItemsStore } from '../items-store'
import { useTransitionsStore } from '../transitions-store'
import { useKeyframesStore } from '../keyframes-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { getActiveSessionCompositionId } from '../session-store'
import {
  applyTransitionRepairs,
  serializeItemKeyframesForSession,
  serializeItemPatchesForSession,
  serializeItemsForSession,
  serializeTracksForSession,
  submitTyped,
  type ItemPatchEntry,
} from './shared'
import { normalizeFrameFields, normalizeItemUpdates } from '../items-store-normalize'
import { placeItemsWithoutTimelineOverlap } from './item-placement'
import { buildLinkedAudioForVideo } from '../../utils/embedded-audio-split'

const ITEM_TIMING_AND_GEOMETRY_KEYS = new Set([
  'from',
  'durationInFrames',
  'trackId',
  'sourceStart',
  'sourceEnd',
  'sourceDuration',
  'sourceFps',
  'trimStart',
  'trimEnd',
  'offset',
  'speed',
  'speedCurve',
  'sourceFrameOffset',
  'isReversed',
  'motionBlur',
])

const SHAPE_NORMALIZATION_KEYS = new Set([
  'isMask',
  'shapeType',
  'pathClosed',
  'pathVertices',
  'fillEnabled',
  'strokeEnabled',
  'strokeWidth',
  'strokeLineCap',
  'strokeLineJoin',
  'strokeMiterLimit',
  'taperStartWidth',
  'taperEndWidth',
  'taperStartLength',
  'taperEndLength',
  'blendMode',
])

function deepEqualJsonValue(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true
  if (a === undefined || b === undefined) return false
  if (typeof a !== 'object' || typeof b !== 'object' || a === null || b === null) return false
  return JSON.stringify(a) === JSON.stringify(b)
}

function buildNormalizedItemPatch(
  existing: TimelineItem,
  updates: Partial<TimelineItem>,
): ItemPatchEntry {
  const normalizedUpdates = normalizeItemUpdates(updates, existing.type === 'audio')
  const explicitKeys = Object.keys(normalizedUpdates).filter((k) => k !== 'id')
  const normalizedFull = normalizeFrameFields({
    ...existing,
    ...normalizedUpdates,
  } as TimelineItem) as unknown as Record<string, unknown>
  const existingRecord = existing as unknown as Record<string, unknown>
  const patch: Record<string, unknown> = { id: existing.id }

  for (const key of explicitKeys) {
    patch[key] = normalizedFull[key]
  }

  // Only propagate derived normalization side effects for the exact domain touched by `updates`,
  // and compare by deep value so freshly-allocated unchanged objects (`speedCurve`,
  // `sourceFrameOffset`, `cornerPin`, `pathVertices`) are never re-emitted on unrelated edits.
  const allowSideEffectKeys = new Set<string>()
  const allowTimingSideEffects =
    'speedCurve' in normalizedUpdates ||
    'isReversed' in normalizedUpdates ||
    ('durationInFrames' in normalizedUpdates && existingRecord.speedCurve !== undefined)
  if ('speedCurve' in normalizedUpdates || 'isReversed' in normalizedUpdates) {
    allowSideEffectKeys.add('speed')
    allowSideEffectKeys.add('speedCurve')
  }
  if ('isReversed' in normalizedUpdates) {
    allowSideEffectKeys.add('motionBlur')
  }
  if ('durationInFrames' in normalizedUpdates && existingRecord.speedCurve !== undefined) {
    allowSideEffectKeys.add('speed')
    allowSideEffectKeys.add('speedCurve')
  }
  if ('cornerPin' in normalizedUpdates) {
    allowSideEffectKeys.add('cornerPin')
  }
  if (explicitKeys.some((k) => SHAPE_NORMALIZATION_KEYS.has(k))) {
    for (const k of SHAPE_NORMALIZATION_KEYS) allowSideEffectKeys.add(k)
  }

  for (const key of allowSideEffectKeys) {
    if (key in patch) continue
    const nextVal = normalizedFull[key]
    const prevVal = existingRecord[key]
    if (ITEM_TIMING_AND_GEOMETRY_KEYS.has(key) && !allowTimingSideEffects) {
      continue
    }
    if (!deepEqualJsonValue(nextVal, prevVal)) {
      patch[key] = nextVal
    }
  }
  return patch as ItemPatchEntry
}

function buildInsertCommands(
  items: readonly TimelineItem[],
  compositionId: string | undefined,
): EditorCommand[] {
  const gltfItems = items.filter((item): item is GltfItem => item.type === 'gltf')
  const regularItems = items.filter((item) => item.type !== 'gltf')
  const commands: EditorCommand[] = []
  if (regularItems.length > 0) {
    commands.push({
      op: 'insertItems',
      composition_id: compositionId,
      items_json: serializeItemsForSession(regularItems),
      repair_transitions: false,
    })
  }
  for (const model of gltfItems) {
    const pos = model.transform3d?.position
    const rot = model.transform3d?.rotation
    commands.push({
      op: 'addGltfModel',
      ...(compositionId ? { composition_id: compositionId } : {}),
      id: model.id,
      track_id: model.trackId,
      from: model.from,
      duration_in_frames: model.durationInFrames,
      media_id: model.mediaId,
      ...(model.scale !== undefined ? { scale: model.scale } : {}),
      ...(model.iblIntensity !== undefined ? { ibl_intensity: model.iblIntensity } : {}),
      ...(model.castsShadows !== undefined ? { casts_shadows: model.castsShadows } : {}),
      ...(model.receivesShadows !== undefined ? { receives_shadows: model.receivesShadows } : {}),
      ...(pos ? { position: [pos[0], pos[1], pos[2]] } : {}),
      ...(rot ? { rotation: [rot[0], rot[1], rot[2]] } : {}),
    })
  }
  return commands
}

export function addItem(item: TimelineItem): void {
  const [placedItem] = placeItemsWithoutTimelineOverlap([item])
  if (!placedItem) return
  const normalized = normalizeFrameFields(placedItem)
  const commands = buildInsertCommands([normalized], getActiveSessionCompositionId())

  submitTyped(
    normalized.type === 'gltf' ? 'ADD_GLTF_MODEL' : 'ADD_ITEM',
    commands.length === 1 ? commands[0]! : commands,
    {
      payload: { itemId: normalized.id, type: normalized.type },
      optimisticApply: () => {
        useItemsStore.getState()._addItem(normalized)
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

export function addItems(items: TimelineItem[]): void {
  if (items.length === 0) return
  const placedItems = placeItemsWithoutTimelineOverlap(items).map((item) =>
    normalizeFrameFields(item),
  )
  const commands = buildInsertCommands(placedItems, getActiveSessionCompositionId())

  submitTyped(
    'ADD_ITEMS',
    commands.length === 1 ? commands[0]! : commands,
    {
      payload: { count: placedItems.length },
      optimisticApply: () => {
        useItemsStore.getState()._addItems(placedItems)
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

export function addItemWithLinkedAudio(video: VideoItem): void {
  const itemsState = useItemsStore.getState()
  const itemsByTrackId = new Map<string, TimelineItem[]>()
  for (const item of itemsState.items) {
    const existing = itemsByTrackId.get(item.trackId)
    if (existing) {
      existing.push(item)
    } else {
      itemsByTrackId.set(item.trackId, [item])
    }
  }

  const { updatedVideo, audioItem, newTrack } = buildLinkedAudioForVideo({
    video,
    tracks: itemsState.tracks,
    itemsByTrackId,
  })
  const nextTracks = newTrack ? [...itemsState.tracks, newTrack] : null
  const normalizedItems = [normalizeFrameFields(updatedVideo), normalizeFrameFields(audioItem)]
  const compId = getActiveSessionCompositionId()
  const commands: EditorCommand[] = []
  if (nextTracks) {
    commands.push({
      op: 'setTracks',
      composition_id: compId,
      tracks_json: serializeTracksForSession(nextTracks),
      prune_orphans: false,
    })
  }
  commands.push({
    op: 'insertItems',
    composition_id: compId,
    items_json: serializeItemsForSession(normalizedItems),
    repair_transitions: false,
  })

  submitTyped('ADD_ITEM_WITH_LINKED_AUDIO', commands, {
    payload: { itemId: updatedVideo.id, audioId: audioItem.id, trackCreated: !!newTrack },
    optimisticApply: () => {
      const store = useItemsStore.getState()
      if (nextTracks) {
        store.setTracks(nextTracks)
      }
      store._addItems(normalizedItems)
      useTimelineSettingsStore.getState().markDirty()
    },
  })
}

export function addItemOnNewTrack(item: TimelineItem, tracks: TimelineTrack[]): void {
  const normalized = normalizeFrameFields(item)
  const compId = getActiveSessionCompositionId()
  submitTyped(
    'ADD_ITEM_ON_NEW_TRACK',
    [
      {
        op: 'setTracks',
        composition_id: compId,
        tracks_json: serializeTracksForSession(tracks),
        prune_orphans: false,
      },
      ...buildInsertCommands([normalized], compId),
    ],
    {
      payload: { itemId: normalized.id, type: normalized.type, trackId: normalized.trackId },
      optimisticApply: () => {
        const store = useItemsStore.getState()
        store.setTracks(tracks)
        store._addItem(normalized)
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

/** A 3D null: nothing to see, and a place in the scene for lights and layers to follow. */
export function addNull3dOnNewTrack(params: {
  id: string
  name: string
  trackId: string
  tracks: TimelineTrack[]
  durationInFrames: number
}): void {
  const composition_id = getActiveSessionCompositionId()
  submitTyped(
    'ADD_NULL_3D',
    [
      {
        op: 'setTracks',
        composition_id,
        tracks_json: serializeTracksForSession(params.tracks),
        prune_orphans: false,
      },
      {
        op: 'addNull3d',
        composition_id,
        id: params.id,
        name: params.name,
        track_id: params.trackId,
        from: 0,
        duration_in_frames: params.durationInFrames,
      },
    ],
    { payload: { itemId: params.id, trackId: params.trackId } },
  )
}

export function addItemsOnNewTracks(items: TimelineItem[], tracks: TimelineTrack[]): void {
  if (items.length === 0) return
  const normalized = items.map((item) => normalizeFrameFields(item))
  const compId = getActiveSessionCompositionId()
  submitTyped(
    'ADD_ITEMS_ON_NEW_TRACKS',
    [
      {
        op: 'setTracks',
        composition_id: compId,
        tracks_json: serializeTracksForSession(tracks),
        prune_orphans: false,
      },
      ...buildInsertCommands(normalized, compId),
    ],
    {
      payload: { count: normalized.length, trackCount: tracks.length },
      optimisticApply: () => {
        const store = useItemsStore.getState()
        store.setTracks(tracks)
        store._addItems(normalized)
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

export interface TimelineItemsCommit {
  items?: readonly TimelineItem[]
  insertedKeyframes?: readonly ItemKeyframes[]
  afterCommitUi?: () => void
  removeIds?: readonly string[]
  tracks?: readonly TimelineTrack[]
  patches?: ReadonlyArray<{ id: string; updates: Partial<TimelineItem> }>
}

export function commitTimelineItems({
  items = [],
  insertedKeyframes = [],
  afterCommitUi,
  removeIds = [],
  tracks,
  patches = [],
}: TimelineItemsCommit): void {
  const initialStore = useItemsStore.getState()
  const removedIds = removeIds.filter((id) => initialStore.itemById[id] !== undefined)
  if (items.length === 0 && removedIds.length === 0 && !tracks && patches.length === 0) return

  const compId = getActiveSessionCompositionId()
  const commands: EditorCommand[] = []
  if (removedIds.length > 0) {
    commands.push({
      op: 'removeItems',
      composition_id: compId,
      item_ids: removedIds,
      repair_transitions: false,
    })
  }
  if (tracks) {
    commands.push({
      op: 'setTracks',
      composition_id: compId,
      tracks_json: serializeTracksForSession(tracks),
      prune_orphans: false,
    })
  }
  const removedSet = new Set(removedIds)
  const patchedById = new Map<string, TimelineItem>()
  const mergedPatchEntries = new Map<string, Record<string, unknown>>()
  for (const patch of patches) {
    if (removedSet.has(patch.id)) continue
    const base = patchedById.get(patch.id) ?? initialStore.itemById[patch.id]
    if (!base) continue
    const entry = buildNormalizedItemPatch(base, patch.updates)
    const prev = mergedPatchEntries.get(patch.id) ?? { id: patch.id }
    mergedPatchEntries.set(patch.id, { ...prev, ...entry })
    patchedById.set(
      patch.id,
      normalizeFrameFields({
        ...base,
        ...normalizeItemUpdates(patch.updates, base.type === 'audio'),
      } as TimelineItem),
    )
  }
  const patchedItems = Array.from(patchedById.values())
  const patchEntries = Array.from(mergedPatchEntries.values()) as ItemPatchEntry[]
  if (patchEntries.length > 0) {
    commands.push({
      op: 'patchItems',
      composition_id: compId,
      patches_json: serializeItemPatchesForSession(patchEntries),
      repair_transitions: false,
    })
  }
  let placedItems: TimelineItem[] = []
  if (items.length > 0) {
    const existingAfter = initialStore.items
      .filter((it) => !removedSet.has(it.id))
      .map((it) => patchedItems.find((p) => p.id === it.id) ?? it)
    placedItems = placeItemsWithoutTimelineOverlap([...items], existingAfter).map((item) =>
      normalizeFrameFields(item),
    )
    commands.push({
      op: 'insertItems',
      composition_id: compId,
      items_json: serializeItemsForSession(placedItems),
      repair_transitions: false,
    })
    for (const animation of insertedKeyframes) {
      commands.push({
        op: 'setItemKeyframes',
        composition_id: compId,
        item_id: animation.itemId,
        keyframes_json: serializeItemKeyframesForSession(animation),
      })
    }
  }

  submitTyped('COMMIT_TIMELINE_ITEMS', commands, {
    afterCommitUi,
    payload: {
      count: items.length,
      removed: removedIds.length,
      ...(tracks ? { trackCount: tracks.length } : {}),
    },
    optimisticApply: () => {
      const store = useItemsStore.getState()
      if (tracks) {
        store.setTracks([...tracks])
      }
      if (removedIds.length > 0) {
        store._removeItems([...removedIds])
        useTransitionsStore.getState()._removeTransitionsForItems([...removedIds])
        useKeyframesStore.getState()._removeKeyframesForItems([...removedIds])
      }
      for (const patch of patches) {
        store._updateItem(patch.id, patch.updates)
      }
      if (placedItems.length > 0) {
        store._addItems(placedItems)
        if (insertedKeyframes.length > 0) {
          const keys = useKeyframesStore.getState()
          keys.setKeyframes([...keys.keyframes, ...insertedKeyframes])
        }
      }
      useTimelineSettingsStore.getState().markDirty()
    },
  })
}

export function updateItem(id: string, updates: Partial<TimelineItem>): void {
  updateItems([{ id, updates }])
}

/** Changes several clips as one command, so one undo brings all of them back. */
export function updateItems(
  entries: ReadonlyArray<{ id: string; updates: Partial<TimelineItem> }>,
): void {
  const { itemById } = useItemsStore.getState()
  const changes = entries.filter(({ id }) => itemById[id])
  if (changes.length === 0) return
  const patches = changes.map(({ id, updates }) => buildNormalizedItemPatch(itemById[id]!, updates))
  const moved = changes
    .filter(({ updates }) => 'from' in updates || 'durationInFrames' in updates || 'trackId' in updates)
    .map(({ id }) => id)

  submitTyped(
    'UPDATE_ITEM',
    {
      op: 'patchItems',
      composition_id: getActiveSessionCompositionId(),
      patches_json: serializeItemPatchesForSession(patches),
      repair_transitions: moved.length > 0,
    },
    {
      payload: changes.length === 1 ? changes[0]! : { entries: changes },
      optimisticApply: () => {
        for (const { id, updates } of changes) useItemsStore.getState()._updateItem(id, updates)

        if (moved.length > 0) {
          applyTransitionRepairs(moved)
        }

        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}
