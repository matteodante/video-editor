import type { EditorCommand } from '@editor/host-bridge'
import type { ControllerItem, TimelineItem, TimelineTrack } from '@/types/timeline'
import type {
  CanvasSettings,
  ResolvedTransform,
  TransformParentBinding,
  TransformParentingBehavior,
} from '@/types/transform'
import type { ItemKeyframes } from '@/types/keyframe'
import { useItemsStore } from '../items-store'
import { useKeyframesStore } from '../keyframes-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { getActiveSessionCompositionId } from '../session-store'
import {
  serializeItemPatchesForSession,
  serializeItemsForSession,
  serializeTracksForSession,
  submitTyped,
  type ItemPatchEntry,
} from './shared'
import { normalizeFrameFields } from '../items-store-normalize'
import {
  resolveItemTransformAtFrame,
  resolveItemTransformAtRelativeFrame,
} from '@/features/timeline/deps/composition-runtime'
import {
  createTransformParentBinding,
  hasRedundantTransformParentLink,
  wouldCreateTransformParentCycle,
} from '@/shared/utils/transform-parenting'
import { createDefaultControllerItem } from '../../utils/generated-layer-items'

function canParticipateInTransformHierarchy(item: TimelineItem): boolean {
  return item.type !== 'audio' && item.type !== 'adjustment'
}

type TransformParentUpdateContext = {
  parentItemId?: string
  parentWorld?: ResolvedTransform
  behavior: TransformParentingBehavior
  frame: number
  canvas: CanvasSettings
  getItem: (itemId: string) => TimelineItem | undefined
  getKeyframes: (itemId: string) => ItemKeyframes | undefined
}

type TransformParentUpdateResult =
  | { status: 'invalid' | 'unchanged' }
  | { status: 'update'; binding: TransformParentBinding | undefined }

function isInvalidTransformParentUpdate(
  childItemId: string,
  child: TimelineItem | undefined,
  context: TransformParentUpdateContext,
): boolean {
  if (!child || !canParticipateInTransformHierarchy(child)) return true
  return Boolean(
    context.parentItemId &&
      (wouldCreateTransformParentCycle(
          childItemId,
          context.parentItemId,
          context.getItem,
          context.getKeyframes,
        ) ||
        hasRedundantTransformParentLink(
          childItemId,
          context.parentItemId,
          context.getItem,
          context.getKeyframes,
        )),
  )
}

function isUnchangedPreserveWorldParent(
  child: TimelineItem | undefined,
  context: TransformParentUpdateContext,
): boolean {
  return (
    context.behavior === 'preserve-world' &&
    child?.transformParent?.parentItemId === context.parentItemId
  )
}

function getTransformParentEarlyResult(
  childItemId: string,
  child: TimelineItem | undefined,
  context: TransformParentUpdateContext,
): TransformParentUpdateResult | null {
  if (isInvalidTransformParentUpdate(childItemId, child, context)) return { status: 'invalid' }
  if (isUnchangedPreserveWorldParent(child, context)) return { status: 'unchanged' }
  if (!context.parentItemId && context.behavior === 'restore-local') {
    return child?.transformParent
      ? { status: 'update', binding: undefined }
      : { status: 'unchanged' }
  }
  return null
}

function chooseChildWorldReference(
  behavior: TransformParentingBehavior,
  childWorld: ResolvedTransform,
  childLocal: ResolvedTransform,
  parentWorld: ResolvedTransform | undefined,
): ResolvedTransform {
  if (behavior === 'snap-to-parent' && parentWorld) {
    return { ...childWorld, x: parentWorld.x, y: parentWorld.y }
  }
  return behavior === 'restore-local' ? childLocal : childWorld
}

function buildTransformParentUpdate(
  childItemId: string,
  context: TransformParentUpdateContext,
): TransformParentUpdateResult {
  const { parentItemId, parentWorld, behavior, frame, canvas, getItem, getKeyframes } = context
  const child = getItem(childItemId)
  const earlyResult = getTransformParentEarlyResult(childItemId, child, context)
  if (earlyResult) return earlyResult
  if (!child) return { status: 'invalid' }

  const childKeyframes = getKeyframes(child.id)
  const childWorld = resolveItemTransformAtFrame(child, {
    canvas,
    frame,
    keyframes: childKeyframes,
    getItem,
    getKeyframes,
  })
  const childLocal = resolveItemTransformAtRelativeFrame(child, {
    canvas,
    relativeFrame: frame - child.from,
    keyframes: childKeyframes,
    expressionContext: { globalFrame: frame, canvas, getItem, getKeyframes },
  })
  const childWorldReference = chooseChildWorldReference(
    behavior,
    childWorld,
    childLocal,
    parentWorld,
  )
  return {
    status: 'update',
    binding: createTransformParentBinding({
      childLocal,
      childWorld: childWorldReference,
      parentItemId,
      parentWorld,
    }),
  }
}

function isValidTransformParentRequest(
  childItemIds: string[],
  parentItemId: string | undefined,
  parent: TimelineItem | undefined,
): boolean {
  if (childItemIds.length === 0) return false
  if (parentItemId && childItemIds.includes(parentItemId)) return false
  if (!parentItemId) return true
  return Boolean(parent && canParticipateInTransformHierarchy(parent))
}

function commitTransformParentUpdates(
  updates: Map<string, TransformParentBinding | undefined>,
  parentItemId: string | undefined,
): boolean {
  if (updates.size === 0) return false
  const store = useItemsStore.getState()
  const patches: ItemPatchEntry[] = []
  for (const [childItemId, transformParent] of updates) {
    if (store.itemById[childItemId]) {
      patches.push({ id: childItemId, transformParent: transformParent ?? null })
    }
  }
  if (patches.length === 0) return false
  return submitTyped(
    updates.size === 1 ? 'SET_TRANSFORM_PARENT' : 'SET_TRANSFORM_PARENTS',
    {
      op: 'patchItems',
      composition_id: getActiveSessionCompositionId(),
      patches_json: serializeItemPatchesForSession(patches),
      repair_transitions: false,
    },
    {
      payload: { childItemIds: [...updates.keys()], parentItemId: parentItemId ?? null },
      optimisticApply: () => {
        for (const [childItemId, transformParent] of updates) {
          useItemsStore.getState()._updateItem(childItemId, { transformParent })
        }
        useTimelineSettingsStore.getState().markDirty()
        return true
      },
    },
  )
}

function collectTransformParentUpdates(
  childItemIds: string[],
  context: TransformParentUpdateContext,
): Map<string, TransformParentBinding | undefined> | null {
  const updates = new Map<string, TransformParentBinding | undefined>()
  for (const childItemId of childItemIds) {
    const result = buildTransformParentUpdate(childItemId, context)
    if (result.status === 'invalid') return null
    if (result.status === 'update') updates.set(childItemId, result.binding)
  }
  return updates
}

function createTransformParentUpdateContext(params: {
  parentItemId?: string
  parent?: TimelineItem
  behavior?: TransformParentingBehavior
  frame: number
  canvas: CanvasSettings
  getItem: (itemId: string) => TimelineItem | undefined
  getKeyframes: (itemId: string) => ItemKeyframes | undefined
}): TransformParentUpdateContext {
  const {
    parentItemId,
    parent,
    behavior = 'preserve-world',
    frame,
    canvas,
    getItem,
    getKeyframes,
  } = params
  const parentWorld = parent
    ? resolveItemTransformAtFrame(parent, {
        canvas,
        frame,
        keyframes: getKeyframes(parent.id),
        getItem,
        getKeyframes,
      })
    : undefined
  return { parentItemId, parentWorld, behavior, frame, canvas, getItem, getKeyframes }
}

function getUniqueNullObjectLabel(items: TimelineItem[]): string {
  const baseLabel = 'Null Object'
  const labels = new Set(items.map((item) => item.label))
  if (!labels.has(baseLabel)) return baseLabel
  let suffix = 2
  while (labels.has(`${baseLabel} ${suffix}`)) suffix += 1
  return `${baseLabel} ${suffix}`
}

function getNullParentTrackPlacement(
  children: TimelineItem[],
  tracks: TimelineTrack[],
): { order: number; parentTrackId?: string } {
  const trackById = new Map(tracks.map((track) => [track.id, track]))
  const childTracks = children
    .map((item) => trackById.get(item.trackId))
    .filter((track): track is TimelineTrack => Boolean(track))
  if (childTracks.length === 0) {
    return { order: tracks.reduce((max, track) => Math.max(max, track.order), -1) + 1 }
  }

  const parentTrackIds = new Set(childTracks.map((track) => track.parentTrackId ?? null))
  const parentTrackId =
    parentTrackIds.size === 1 ? (childTracks[0]?.parentTrackId ?? undefined) : undefined
  const anchors =
    parentTrackIds.size === 1
      ? childTracks
      : childTracks.map(
          (track) => (track.parentTrackId && trackById.get(track.parentTrackId)) || track,
        )
  const siblingTracks = tracks.filter(
    (track) => (track.parentTrackId ?? null) === (parentTrackId ?? null),
  )
  const anchorOrders = anchors
    .filter((track) => (track.parentTrackId ?? null) === (parentTrackId ?? null))
    .map((track) => track.order)
  const order =
    anchorOrders.length > 0
      ? Math.min(...anchorOrders)
      : siblingTracks.reduce((max, track) => Math.max(max, track.order), -1) + 1
  return { order, ...(parentTrackId && { parentTrackId }) }
}

function createNullParentLayer(params: {
  children: TimelineItem[]
  items: TimelineItem[]
  tracks: TimelineTrack[]
  canvas: CanvasSettings
}): { parent: ControllerItem; track: TimelineTrack } {
  const { children, items, tracks, canvas } = params
  const trackId = crypto.randomUUID()
  const from = Math.min(...children.map((item) => item.from))
  const to = Math.max(...children.map((item) => item.from + item.durationInFrames))
  const label = getUniqueNullObjectLabel(items)
  const placement = getNullParentTrackPlacement(children, tracks)
  const parent = createDefaultControllerItem({
    trackId,
    from,
    durationInFrames: Math.max(1, to - from),
    canvasWidth: canvas.width,
    canvasHeight: canvas.height,
    fps: canvas.fps,
  })
  parent.label = label
  const track: TimelineTrack = {
    id: trackId,
    name: label,
    kind: 'video',
    height: 34,
    locked: false,
    syncLock: true,
    visible: true,
    muted: false,
    solo: false,
    order: placement.order,
    ...(placement.parentTrackId && { parentTrackId: placement.parentTrackId }),
    items: [],
  }
  return { parent, track }
}

export function setTransformParents(params: {
  childItemIds: string[]
  parentItemId?: string
  behavior?: TransformParentingBehavior
  frame: number
  canvas: CanvasSettings
}): boolean {
  const { parentItemId, frame, canvas } = params
  const childItemIds = [...new Set(params.childItemIds)]
  const itemsStore = useItemsStore.getState()
  const parent = parentItemId ? itemsStore.itemById[parentItemId] : undefined
  if (!isValidTransformParentRequest(childItemIds, parentItemId, parent)) return false
  const getItem = (itemId: string) => itemsStore.itemById[itemId]
  const keyframesStore = useKeyframesStore.getState()
  const getKeyframes = (itemId: string) => keyframesStore.keyframesByItemId[itemId]
  const context = createTransformParentUpdateContext({
    parentItemId,
    parent,
    behavior: params.behavior,
    frame,
    canvas,
    getItem,
    getKeyframes,
  })
  const updates = collectTransformParentUpdates(childItemIds, context)
  if (!updates) return false

  return commitTransformParentUpdates(updates, parentItemId)
}

export function createNullParentForItems(params: {
  childItemIds: string[]
  frame: number
  canvas: CanvasSettings
}): ControllerItem | null {
  const childItemIds = [...new Set(params.childItemIds)]
  const itemsStore = useItemsStore.getState()
  const children = childItemIds.map((itemId) => itemsStore.itemById[itemId])
  if (
    children.length === 0 ||
    children.some((item) => !item || !canParticipateInTransformHierarchy(item))
  ) {
    return null
  }

  const { parent, track } = createNullParentLayer({
    children: children as TimelineItem[],
    items: itemsStore.items,
    tracks: itemsStore.tracks,
    canvas: params.canvas,
  })
  const getItem = (itemId: string) =>
    itemId === parent.id ? parent : useItemsStore.getState().itemById[itemId]
  const keyframesStore = useKeyframesStore.getState()
  const getKeyframes = (itemId: string) => keyframesStore.keyframesByItemId[itemId]
  const context = createTransformParentUpdateContext({
    parentItemId: parent.id,
    parent,
    frame: params.frame,
    canvas: params.canvas,
    getItem,
    getKeyframes,
  })
  const updates = collectTransformParentUpdates(childItemIds, context)
  if (!updates || updates.size !== childItemIds.length) return null

  const nextTracks = [
    ...itemsStore.tracks.map((candidate) =>
      (candidate.parentTrackId ?? null) === (track.parentTrackId ?? null) &&
      candidate.order >= track.order
        ? { ...candidate, order: candidate.order + 1 }
        : candidate,
    ),
    track,
  ]
  const childPatches: ItemPatchEntry[] = []
  for (const [childItemId, transformParent] of updates) {
    if (itemsStore.itemById[childItemId]) {
      childPatches.push({ id: childItemId, transformParent: transformParent ?? null })
    }
  }
  const compId = getActiveSessionCompositionId()
  const commands: EditorCommand[] = [
    {
      op: 'setTracks',
      composition_id: compId,
      tracks_json: serializeTracksForSession(nextTracks),
      prune_orphans: false,
    },
    {
      op: 'insertItems',
      composition_id: compId,
      items_json: serializeItemsForSession([normalizeFrameFields(parent)]),
      repair_transitions: false,
    },
  ]
  if (childPatches.length > 0) {
    commands.push({
      op: 'patchItems',
      composition_id: compId,
      patches_json: serializeItemPatchesForSession(childPatches),
      repair_transitions: false,
    })
  }
  return submitTyped(
    'CREATE_NULL_PARENT',
    commands,
    {
      payload: { parentItemId: parent.id, childItemIds, trackId: track.id },
      optimisticApply: () => {
        const store = useItemsStore.getState()
        store.setTracks(nextTracks)
        store._addItem(parent)
        for (const [childItemId, transformParent] of updates) {
          store._updateItem(childItemId, { transformParent })
        }
        useTimelineSettingsStore.getState().markDirty()
        return parent
      },
    },
  )
}

export function setTransformParent(params: {
  childItemId: string
  parentItemId?: string
  behavior?: TransformParentingBehavior
  frame: number
  canvas: CanvasSettings
}): boolean {
  return setTransformParents({
    childItemIds: [params.childItemId],
    parentItemId: params.parentItemId,
    behavior: params.behavior,
    frame: params.frame,
    canvas: params.canvas,
  })
}
