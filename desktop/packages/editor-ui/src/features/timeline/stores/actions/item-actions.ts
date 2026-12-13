import type { DuplicateItemSpecCommand, EditorCommand } from '@editor/host-bridge'
import type { ControllerItem, TimelineItem, TimelineTrack, VideoItem } from '@/types/timeline'
import type {
  CanvasSettings,
  ResolvedTransform,
  TransformParentBinding,
  TransformParentingBehavior,
} from '@/types/transform'
import type {
  DirectPropertyLink,
  EasingConfig,
  ItemKeyframes,
  Keyframe,
  PropertyKeyframes,
  StoredPropertyExpression,
  VectorKeyframe,
  VectorPropertyKeyframes,
} from '@/types/keyframe'
import type { Transition } from '@/types/transition'
import type { ReverseConformResult } from '../../services/reverse-conform-service'
import { useItemsStore } from '../items-store'
import { useTransitionsStore } from '../transitions-store'
import { useKeyframesStore } from '../keyframes-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { useEditorStore } from '@/shared/state/editor'
import { useSelectionStore } from '@/shared/state/selection'
import { toast } from 'sonner'
import { i18n } from '@/i18n'
import { hasCleanedShadowPieces } from '@/shared/utils/reverse-conform-item'
import { emitUiSound } from '@/shared/ui/ui-sound'
import { getActiveSessionCompositionId, useSessionStore } from '../session-store'
import { notifyRefusedChange } from '../session-refusal'
import {
  applyTransitionRepairs,
  reportSessionTransitionBreakages,
  serializeItemPatchesForSession,
  serializeItemsForSession,
  serializeTracksForSession,
  submitTyped,
  warnIfOverlapping,
  type ItemPatchEntry,
} from './shared'
import { isCompositionWrapperItem, wouldCreateCompositionCycle } from '../../utils/composition-graph'
import { getActiveCompositionId } from '../composition-navigation-active'
import { useCompositionsStore } from '../compositions-store'
import { normalizeFrameFields, normalizeItemUpdates, roundFrame } from '../items-store-normalize'
import { buildLinkedLeftShiftUpdates, expandIdsWithLinkedItems } from './linked-edit'
import {
  canLinkSelection,
  expandSelectionWithLinkedItems,
  getLinkedItemIds,
  getSynchronizedLinkedItems,
} from '../../utils/linked-items'
import { isTrackSyncLockEnabled } from '../../utils/track-sync-lock'
import { pruneEmptyLayerGroupHierarchy } from '../../utils/group-utils'
import { placeItemsWithoutTimelineOverlap } from './item-placement'
import { useReverseConformDialogStore } from '../reverse-conform-dialog-store'
import { buildLinkedAudioForVideo } from '../../utils/embedded-audio-split'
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

function isLinkedSelectionEnabled(): boolean {
  return useEditorStore.getState().linkedSelectionEnabled
}

function pruneLayerGroupsAfterItemRemoval(): void {
  const store = useItemsStore.getState()
  const nextTracks = pruneEmptyLayerGroupHierarchy(store.tracks, store.items)
  if (nextTracks.length !== store.tracks.length) {
    store.setTracks(nextTracks)
  }
}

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
      op: 'upsertItems',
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

function copyInternalTransitionsForDuplicatedItems(
  itemIds: string[],
  newItems: TimelineItem[],
): void {
  if (newItems.length === 0) return

  const duplicatedItemByOriginalId = new Map<string, TimelineItem>()
  for (let index = 0; index < itemIds.length; index += 1) {
    const newItem = newItems[index]
    if (newItem) {
      duplicatedItemByOriginalId.set(itemIds[index]!, newItem)
    }
  }

  const copiedTransitions: Transition[] = []
  for (const transition of useTransitionsStore.getState().transitions) {
    const leftClip = duplicatedItemByOriginalId.get(transition.leftClipId)
    const rightClip = duplicatedItemByOriginalId.get(transition.rightClipId)
    if (!leftClip || !rightClip || leftClip.trackId !== rightClip.trackId) {
      continue
    }

    copiedTransitions.push({
      ...transition,
      id: crypto.randomUUID(),
      leftClipId: leftClip.id,
      rightClipId: rightClip.id,
      trackId: leftClip.trackId,
    })
  }

  if (copiedTransitions.length > 0) {
    useTransitionsStore
      .getState()
      .setTransitions([...useTransitionsStore.getState().transitions, ...copiedTransitions])
  }
}

function cloneEasingConfig(config: EasingConfig | undefined): EasingConfig | undefined {
  if (!config) return undefined
  return {
    ...config,
    ...(config.bezier && { bezier: { ...config.bezier } }),
    ...(config.spring && { spring: { ...config.spring } }),
  }
}

function cloneScalarKeyframe(keyframe: Keyframe): Keyframe {
  return {
    ...keyframe,
    id: crypto.randomUUID(),
    easingConfig: cloneEasingConfig(keyframe.easingConfig),
  }
}

function cloneVectorKeyframeForDuplicate(keyframe: VectorKeyframe): VectorKeyframe {
  return {
    ...keyframe,
    id: crypto.randomUUID(),
    value: { ...keyframe.value },
    easingConfig: cloneEasingConfig(keyframe.easingConfig),
    temporalEase: keyframe.temporalEase
      ? {
          ...(keyframe.temporalEase.in && { in: { ...keyframe.temporalEase.in } }),
          ...(keyframe.temporalEase.out && { out: { ...keyframe.temporalEase.out } }),
        }
      : undefined,
    spatial: keyframe.spatial
      ? {
          ...keyframe.spatial,
          inTangent: { ...keyframe.spatial.inTangent },
          outTangent: { ...keyframe.spatial.outTangent },
        }
      : undefined,
  }
}

function clonePropertyKeyframes(property: PropertyKeyframes): PropertyKeyframes {
  return { property: property.property, keyframes: property.keyframes.map(cloneScalarKeyframe) }
}

function cloneVectorPropertyKeyframes(property: VectorPropertyKeyframes): VectorPropertyKeyframes {
  return {
    property: property.property,
    keyframes: property.keyframes.map(cloneVectorKeyframeForDuplicate),
  }
}

function remapDirectPropertyLink(
  link: DirectPropertyLink,
  duplicatedItemIdMap: Map<string, string>,
): DirectPropertyLink {
  return {
    ...link,
    sourceItemId: duplicatedItemIdMap.get(link.sourceItemId) ?? link.sourceItemId,
  }
}

function cloneStoredExpression(
  expression: StoredPropertyExpression,
  duplicatedItemIdMap: Map<string, string>,
): StoredPropertyExpression {
  return expression.type === 'link'
    ? remapDirectPropertyLink(expression, duplicatedItemIdMap)
    : { ...expression }
}

function cloneSeparatedVectorProperties(source: ItemKeyframes, clone: ItemKeyframes): void {
  if (!source.separatedVectorProperties?.length) return
  clone.separatedVectorProperties = [...source.separatedVectorProperties]
}

function cloneItemKeyframes(
  source: ItemKeyframes,
  itemId: string,
  duplicatedItemIdMap: Map<string, string>,
): ItemKeyframes {
  const clone: ItemKeyframes = {
    itemId,
    properties: source.properties.map(clonePropertyKeyframes),
  }
  if (source.animationVersion) clone.animationVersion = source.animationVersion
  if (source.expressions?.length) {
    clone.expressions = source.expressions.map((expression) =>
      cloneStoredExpression(expression, duplicatedItemIdMap),
    )
  }
  if (source.propertyLinks?.length) {
    clone.propertyLinks = source.propertyLinks.map((link) =>
      remapDirectPropertyLink(link, duplicatedItemIdMap),
    )
  }
  if (source.vectorProperties?.length) {
    clone.vectorProperties = source.vectorProperties.map(cloneVectorPropertyKeyframes)
  }
  if (source.controls?.length) {
    clone.controls = source.controls.map((control) =>
      control.kind === 'layer'
        ? { ...control, value: duplicatedItemIdMap.get(control.value) ?? control.value }
        : { ...control },
    )
  }
  cloneSeparatedVectorProperties(source, clone)
  return clone
}

function copyKeyframesForDuplicatedItems(itemIds: string[], newItems: TimelineItem[]): void {
  if (newItems.length === 0) return

  const keyframesState = useKeyframesStore.getState()
  const duplicatedItemIdMap = new Map(
    itemIds.flatMap((itemId, index) => {
      const newItem = newItems[index]
      return newItem ? [[itemId, newItem.id] as const] : []
    }),
  )
  const copiedKeyframes = itemIds.flatMap((itemId, index) => {
    const newItem = newItems[index]
    const source = keyframesState.keyframesByItemId[itemId]
    if (!newItem || !source) return []
    return [cloneItemKeyframes(source, newItem.id, duplicatedItemIdMap)]
  })

  if (copiedKeyframes.length > 0) {
    keyframesState.setKeyframes([...keyframesState.keyframes, ...copiedKeyframes])
  }
}

export function addItem(item: TimelineItem): void {
  const [placedItem] = placeItemsWithoutTimelineOverlap([item])
  if (!placedItem) return
  const normalized = normalizeFrameFields(placedItem)

  submitTyped(
    'ADD_ITEM',
    {
      op: 'upsertItems',
      composition_id: getActiveSessionCompositionId(),
      items_json: serializeItemsForSession([normalized]),
      repair_transitions: false,
    },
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

  submitTyped(
    'ADD_ITEMS',
    {
      op: 'upsertItems',
      composition_id: getActiveSessionCompositionId(),
      items_json: serializeItemsForSession(placedItems),
      repair_transitions: false,
    },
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
    op: 'upsertItems',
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
      {
        op: 'upsertItems',
        composition_id: compId,
        items_json: serializeItemsForSession([normalized]),
        repair_transitions: false,
      },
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
      {
        op: 'upsertItems',
        composition_id: compId,
        items_json: serializeItemsForSession(normalized),
        repair_transitions: false,
      },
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
  removeIds?: readonly string[]
  tracks?: readonly TimelineTrack[]
  patches?: ReadonlyArray<{ id: string; updates: Partial<TimelineItem> }>
}

export function commitTimelineItems({
  items = [],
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
    // Compute placement against the post-remove/post-patch timeline state.
    const existingAfter = initialStore.items
      .filter((it) => !removedSet.has(it.id))
      .map((it) => patchedItems.find((p) => p.id === it.id) ?? it)
    placedItems = placeItemsWithoutTimelineOverlap([...items], existingAfter).map((item) =>
      normalizeFrameFields(item),
    )
    commands.push({
      op: 'upsertItems',
      composition_id: compId,
      items_json: serializeItemsForSession(placedItems),
      repair_transitions: false,
    })
  }

  submitTyped('COMMIT_TIMELINE_ITEMS', commands, {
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
      }
      useTimelineSettingsStore.getState().markDirty()
    },
  })
}

export function updateItem(id: string, updates: Partial<TimelineItem>): void {
  const existing = useItemsStore.getState().itemById[id]
  if (!existing) return
  const patchEntry = buildNormalizedItemPatch(existing, updates)
  const positionChanged =
    'from' in updates || 'durationInFrames' in updates || 'trackId' in updates

  submitTyped(
    'UPDATE_ITEM',
    {
      op: 'patchItems',
      composition_id: getActiveSessionCompositionId(),
      patches_json: serializeItemPatchesForSession([patchEntry]),
      repair_transitions: positionChanged,
    },
    {
      payload: { id, updates },
      optimisticApply: () => {
        useItemsStore.getState()._updateItem(id, updates)

        if (positionChanged) {
          applyTransitionRepairs([id])
        }

        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

export function unlinkItems(ids: string[]): void {
  const items = useItemsStore.getState().items
  const unlinkIds = new Set<string>()

  for (const id of ids) {
    for (const linkedId of getLinkedItemIds(items, id)) {
      unlinkIds.add(linkedId)
    }
  }

  const linkedItems = items.filter((item) => unlinkIds.has(item.id) && item.linkedGroupId)
  if (linkedItems.length === 0) return

  const videoIdsWithAudioCompanion = new Set<string>()
  for (const item of linkedItems) {
    if (item.type === 'video') {
      const hasAudio = linkedItems.some(
        (other) => other.type === 'audio' && other.linkedGroupId === item.linkedGroupId,
      )
      if (hasAudio) videoIdsWithAudioCompanion.add(item.id)
    }
  }

  const unlinkPatches: ItemPatchEntry[] = linkedItems.map((item) => ({
    id: item.id,
    linkedGroupId: item.id,
    ...(videoIdsWithAudioCompanion.has(item.id) ? { embeddedAudioMuted: true } : {}),
  }))

  submitTyped(
    'UNLINK_ITEMS',
    {
      op: 'patchItems',
      composition_id: getActiveSessionCompositionId(),
      patches_json: serializeItemPatchesForSession(unlinkPatches),
      repair_transitions: false,
    },
    {
      payload: { ids: linkedItems.map((item) => item.id) },
      optimisticApply: () => {
        const store = useItemsStore.getState()
        for (const item of linkedItems) {
          store._updateItem(item.id, {
            linkedGroupId: item.id,
            ...(videoIdsWithAudioCompanion.has(item.id) && { embeddedAudioMuted: true }),
          })
        }
        useSelectionStore.getState().selectItems(linkedItems.map((item) => item.id))
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

export function linkItems(ids: string[]): boolean {
  const items = useItemsStore.getState().items
  const expandedIds = expandSelectionWithLinkedItems(items, ids)
  const selectedItems = expandedIds
    .map((id) => items.find((item) => item.id === id))
    .filter((item): item is TimelineItem => item !== undefined)

  if (!canLinkSelection(items, ids) || selectedItems.length < 2) {
    return false
  }

  const linkedGroupId = crypto.randomUUID()
  const linkPatches: ItemPatchEntry[] = selectedItems.map((item) => ({
    id: item.id,
    linkedGroupId,
    ...(item.type === 'video' ? { embeddedAudioMuted: null } : {}),
  }))

  submitTyped(
    'LINK_ITEMS',
    {
      op: 'patchItems',
      composition_id: getActiveSessionCompositionId(),
      patches_json: serializeItemPatchesForSession(linkPatches),
      repair_transitions: false,
    },
    {
      payload: { ids: selectedItems.map((item) => item.id) },
      optimisticApply: () => {
        const store = useItemsStore.getState()
        for (const item of selectedItems) {
          store._updateItem(item.id, {
            linkedGroupId,
            ...(item.type === 'video' && { embeddedAudioMuted: undefined }),
          })
        }
        useSelectionStore.getState().selectItems(selectedItems.map((item) => item.id))
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )

  return true
}

function refuseReversingCleanedClips(items: TimelineItem[]): boolean {
  if (!items.some(hasCleanedShadowPieces)) return false
  toast.warning(i18n.t('editor.shadowSection.reverseRefused'))
  return true
}

/** The video and audio items reversing `ids` touches, their linked partners included. */
function reverseTargets(ids: string[]): TimelineItem[] {
  const items = useItemsStore.getState().items
  const expandedIds = new Set<string>()
  for (const id of ids) {
    const synchronizedItems = getSynchronizedLinkedItems(items, id)
    if (synchronizedItems.length === 0) {
      expandedIds.add(id)
      continue
    }
    for (const item of synchronizedItems) {
      expandedIds.add(item.id)
    }
  }

  return Array.from(expandedIds)
    .map((id) => items.find((item) => item.id === id))
    .filter(
      (item): item is TimelineItem =>
        item !== undefined && (item.type === 'video' || item.type === 'audio'),
    )
}

/**
 * Reversed video clips are rendered directly by the native v2 engine without a web conform pass.
 */
export function isReversingVideoRefused(_ids: string[]): boolean {
  return false
}

export function reverseItems(ids: string[]): void {
  const timelineFps = useTimelineSettingsStore.getState().fps
  const reversibleItems = reverseTargets(ids)

  if (reversibleItems.length === 0) return
  const shouldReverse = !reversibleItems.every((item) => item.isReversed === true)
  if (shouldReverse && refuseReversingCleanedClips(reversibleItems)) return
  const hasNativeSession = typeof window !== 'undefined' && Boolean(window.editorHost?.session)
  if (shouldReverse && !hasNativeSession) {
    const videoItems = reversibleItems.filter((item) => item.type === 'video')
    if (videoItems.length > 0) {
      useReverseConformDialogStore.getState().open({
        items: reversibleItems,
        videoItems,
        timelineFps,
      })
      return
    }
  }

  const reversePatches: ItemPatchEntry[] = reversibleItems.map((item) => ({
    id: item.id,
    isReversed: shouldReverse ? true : null,
    sourceFrameOffset: null,
    ...(shouldReverse && item.type === 'video'
      ? {
          speedCurve: null,
          motionBlur: null,
        }
      : {}),
    ...(!shouldReverse
      ? {
          reverseConformSrc: null,
          reverseConformPath: null,
          reverseConformKey: null,
          reverseConformPreviewSrc: null,
          reverseConformPreviewPath: null,
          reverseConformPreviewKey: null,
          reverseConformPreviewUsesProxy: null,
          reverseConformPreviewIsSourceLevel: null,
          reverseConformPreviewSourceDuration: null,
          reverseConformPreviewFps: null,
          reverseConformStatus: null,
        }
      : {}),
  }))

  const nextReversedUpdates = reversibleItems.map((item) => ({
    id: item.id,
    updates: {
      isReversed: shouldReverse ? true : undefined,
      sourceFrameOffset: undefined,
      ...(!shouldReverse && {
        reverseConformSrc: undefined,
        reverseConformPath: undefined,
        reverseConformKey: undefined,
        reverseConformPreviewSrc: undefined,
        reverseConformPreviewPath: undefined,
        reverseConformPreviewKey: undefined,
        reverseConformPreviewUsesProxy: undefined,
        reverseConformPreviewIsSourceLevel: undefined,
        reverseConformPreviewSourceDuration: undefined,
        reverseConformPreviewFps: undefined,
        reverseConformStatus: undefined,
      }),
    } as Partial<TimelineItem>,
  }))

  submitTyped(
    'REVERSE_ITEMS',
    {
      op: 'patchItems',
      composition_id: getActiveSessionCompositionId(),
      patches_json: serializeItemPatchesForSession(reversePatches),
      repair_transitions: false,
    },
    {
      payload: { ids: reversibleItems.map((item) => item.id), reversed: shouldReverse },
      optimisticApply: () => {
        const store = useItemsStore.getState()
        for (const next of nextReversedUpdates) {
          store._updateItem(next.id, next.updates)
        }
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

export function commitPreparedReverseItems(
  items: TimelineItem[],
  results: ReverseConformResult[],
): void {
  if (items.length === 0) return
  if (refuseReversingCleanedClips(items)) return
  const resultByItemId = new Map(results.map((result) => [result.itemId, result]))
  const reversePatches: ItemPatchEntry[] = items.map((item) => {
    const result = resultByItemId.get(item.id)
    return {
      id: item.id,
      isReversed: true,
      sourceFrameOffset: null,
      ...(item.type === 'video' ? { speedCurve: null, motionBlur: null } : {}),
      ...(item.type === 'video' &&
        result && {
          ...(result.quality === 'full'
            ? {
                reverseConformSrc: result.src,
                reverseConformPath: result.path,
                reverseConformKey: result.key,
              }
            : {
                reverseConformPreviewSrc: result.src,
                reverseConformPreviewPath: result.path,
                reverseConformPreviewKey: result.key,
                reverseConformPreviewUsesProxy: result.usesProxy,
                reverseConformPreviewIsSourceLevel: result.isSourceLevel,
                reverseConformPreviewSourceDuration: result.sourceDuration,
                reverseConformPreviewFps: result.conformFps,
              }),
          reverseConformStatus: 'ready',
        }),
    }
  })

  submitTyped(
    'REVERSE_ITEMS',
    {
      op: 'patchItems',
      composition_id: getActiveSessionCompositionId(),
      patches_json: serializeItemPatchesForSession(reversePatches),
      repair_transitions: false,
    },
    {
      payload: { ids: items.map((item) => item.id), reversed: true, conformed: results.length },
      optimisticApply: () => {
        const store = useItemsStore.getState()
        for (const patch of reversePatches) {
          const { id, sourceFrameOffset: _clearOffset, ...rest } = patch
          store._updateItem(id, {
            ...rest,
            sourceFrameOffset: undefined,
          } as Partial<TimelineItem>)
        }
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

export function removeItems(ids: string[]): void {
  const initialStore = useItemsStore.getState()
  const expandedIds = expandIdsWithLinkedItems(
    initialStore.items,
    ids,
    isLinkedSelectionEnabled(),
  )
  if (expandedIds.length === 0) return

  const expandedSet = new Set(expandedIds)
  const remainingItems = initialStore.items.filter((item) => !expandedSet.has(item.id))
  const prunedTracks = pruneEmptyLayerGroupHierarchy(initialStore.tracks, remainingItems)
  const compId = getActiveSessionCompositionId()
  const commands: EditorCommand[] = [
    {
      op: 'removeItems',
      composition_id: compId,
      item_ids: expandedIds,
      repair_transitions: false,
    },
  ]
  if (prunedTracks.length !== initialStore.tracks.length) {
    commands.push({
      op: 'setTracks',
      composition_id: compId,
      tracks_json: serializeTracksForSession(prunedTracks),
      prune_orphans: false,
    })
  }

  submitTyped('REMOVE_ITEMS', commands, {
    payload: { ids: expandedIds },
    optimisticApply: () => {
      useItemsStore.getState()._removeItems(expandedIds)

      useTransitionsStore.getState()._removeTransitionsForItems(expandedIds)

      useKeyframesStore.getState()._removeKeyframesForItems(expandedIds)

      pruneLayerGroupsAfterItemRemoval()

      useTimelineSettingsStore.getState().markDirty()
    },
  })

  emitUiSound('delete')
}

export async function rippleDeleteItems(
  ids: string[],
  options?: { throwOnRefusal?: boolean },
): Promise<void> {
  const { items, tracks } = useItemsStore.getState()
  const linkedSelectionEnabled = isLinkedSelectionEnabled()
  const lockedTrackIds = tracks.filter((track) => track.locked).map((track) => track.id)
  const lockedTrackSet = new Set(lockedTrackIds)
  const requestedIds = new Set(ids)
  const itemById = new Map(items.map((item) => [item.id, item]))
  const expandedIds = expandIdsWithLinkedItems(items, ids, linkedSelectionEnabled).filter((id) => {
    if (requestedIds.has(id)) return true
    const item = itemById.get(id)
    return item !== undefined && !lockedTrackSet.has(item.trackId)
  })
  if (expandedIds.length === 0) return

  const syncLockedTrackIds = tracks
    .filter((track) => !track.locked && isTrackSyncLockEnabled(track))
    .map((track) => track.id)
  const transitionsBefore = useTransitionsStore.getState().transitions

  try {
    const delta = await useSessionStore.getState().dispatchCommand(
      {
        op: 'rippleDeleteItems',
        composition_id: getActiveSessionCompositionId(),
        item_ids: expandedIds,
        sync_locked_track_ids: syncLockedTrackIds,
        locked_track_ids: lockedTrackIds,
        linked_selection: linkedSelectionEnabled,
      },
      { type: 'RIPPLE_DELETE_ITEMS', payload: { ids: expandedIds } },
    )
    if (!delta) return
    pruneLayerGroupsAfterItemRemoval()
    useTimelineSettingsStore.getState().markDirty()
    reportSessionTransitionBreakages(delta, transitionsBefore)
    emitUiSound('delete')
  } catch (error) {
    if (options?.throwOnRefusal) throw error
    notifyRefusedChange(error)
  }
}

export async function closeGapAtPosition(
  trackId: string,
  frame: number,
  options?: { throwOnRefusal?: boolean },
): Promise<void> {
  const { items, tracks } = useItemsStore.getState()
  const targetFrame = Math.max(0, Math.round(frame))
  const trackItems = items
    .filter((item) => item.trackId === trackId)
    .sort((left, right) => left.from - right.from)

  if (trackItems.length === 0) return

  let gapStart = 0
  let gapEnd = 0

  for (const item of trackItems) {
    if (targetFrame >= gapStart && targetFrame < item.from) {
      gapEnd = item.from
      break
    }
    gapStart = Math.max(gapStart, item.from + item.durationInFrames)
  }

  if (gapEnd <= gapStart) return
  if (!trackItems.some((item) => item.from >= gapEnd)) return

  const lockedTrackIds = tracks.filter((track) => track.locked).map((track) => track.id)
  const syncLockedTrackIds = tracks
    .filter((track) => !track.locked && isTrackSyncLockEnabled(track))
    .map((track) => track.id)
  const transitionsBefore = useTransitionsStore.getState().transitions

  try {
    const delta = await useSessionStore.getState().dispatchCommand(
      {
        op: 'closeGap',
        composition_id: getActiveSessionCompositionId(),
        track_id: trackId,
        frame: targetFrame,
        sync_locked_track_ids: syncLockedTrackIds,
        locked_track_ids: lockedTrackIds,
      },
      { type: 'CLOSE_GAP', payload: { trackId, frame: targetFrame } },
    )
    if (!delta) return
    useTimelineSettingsStore.getState().markDirty()
    reportSessionTransitionBreakages(delta, transitionsBefore)
  } catch (error) {
    if (options?.throwOnRefusal) throw error
    notifyRefusedChange(error)
  }
}

export function closeAllGapsOnTrack(trackId: string): void {
  const items = useItemsStore.getState().items
  const trackItems = items
    .filter((item) => item.trackId === trackId)
    .sort((left, right) => left.from - right.from)

  if (trackItems.length === 0) return

  let cursor = 0
  const baseShiftByItemId = new Map<string, number>()
  for (const item of trackItems) {
    const newFrom = item.from > cursor ? cursor : item.from
    const shiftAmount = item.from - newFrom
    if (shiftAmount > 0) {
      baseShiftByItemId.set(item.id, shiftAmount)
    }
    cursor = newFrom + item.durationInFrames
  }

  const updates = buildLinkedLeftShiftUpdates(items, baseShiftByItemId, isLinkedSelectionEnabled())
  if (updates.length === 0) return

  submitTyped(
    'CLOSE_ALL_GAPS',
    {
      op: 'moveItems',
      composition_id: getActiveSessionCompositionId(),
      moves: updates.map((u) => ({ item_id: u.id, new_from: Math.max(0, roundFrame(u.from)) })),
      repair_transitions: true,
    },
    {
      payload: { trackId },
      optimisticApply: () => {
        useItemsStore.getState()._moveItems(updates)
        applyTransitionRepairs(updates.map((update) => update.id))
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

export function trackPushItems(anchorId: string, delta: number): void {
  if (delta === 0) return

  const items = useItemsStore.getState().items
  const anchor = items.find((i) => i.id === anchorId)
  if (!anchor) return

  const cutFrame = anchor.from

  const updates: Array<{ id: string; from: number }> = []
  for (const ti of items) {
    if (ti.from >= cutFrame) {
      updates.push({ id: ti.id, from: Math.max(0, roundFrame(ti.from + delta)) })
    }
  }

  if (updates.length === 0) return

  submitTyped(
    'TRACK_PUSH',
    {
      op: 'moveItems',
      composition_id: getActiveSessionCompositionId(),
      moves: updates.map((u) => ({ item_id: u.id, new_from: u.from })),
      repair_transitions: true,
    },
    {
      payload: { anchorId, delta },
      optimisticApply: () => {
        useItemsStore.getState()._moveItems(updates)
        applyTransitionRepairs(updates.map((u) => u.id))
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

export function moveItem(id: string, newFrom: number, newTrackId?: string): void {
  if (!useItemsStore.getState().itemById[id]) return
  const clampedFrom = Math.max(0, roundFrame(newFrom))

  submitTyped(
    'MOVE_ITEM',
    {
      op: 'moveItems',
      composition_id: getActiveSessionCompositionId(),
      moves: [
        {
          item_id: id,
          new_from: clampedFrom,
          ...(newTrackId !== undefined ? { new_track_id: newTrackId } : {}),
        },
      ],
      repair_transitions: true,
    },
    {
      payload: { id, newFrom: clampedFrom, newTrackId },
      optimisticApply: () => {
        useItemsStore.getState()._moveItem(id, clampedFrom, newTrackId)

        applyTransitionRepairs([id])

        useTimelineSettingsStore.getState().markDirty()
        warnIfOverlapping('MOVE_ITEM')
      },
    },
  )
}

export function moveItems(updates: Array<{ id: string; from: number; trackId?: string }>): void {
  const itemById = useItemsStore.getState().itemById
  const dedupedById = new Map<string, { id: string; from: number; trackId?: string }>()
  for (const u of updates) {
    if (itemById[u.id] === undefined) continue
    const prev = dedupedById.get(u.id)
    dedupedById.set(u.id, {
      id: u.id,
      from: Math.max(0, roundFrame(u.from)),
      trackId: u.trackId ?? prev?.trackId,
    })
  }
  const validUpdates = Array.from(dedupedById.values())
  if (validUpdates.length === 0) return

  submitTyped(
    'MOVE_ITEMS',
    {
      op: 'moveItems',
      composition_id: getActiveSessionCompositionId(),
      moves: validUpdates.map((u) => ({
        item_id: u.id,
        new_from: u.from,
        ...(u.trackId !== undefined ? { new_track_id: u.trackId } : {}),
      })),
      repair_transitions: true,
    },
    {
      payload: { count: validUpdates.length },
      optimisticApply: () => {
        useItemsStore.getState()._moveItems(validUpdates)

        const movedItemIds = new Set(validUpdates.map((u) => u.id))
        const items = useItemsStore.getState().items
        const transitions = useTransitionsStore.getState().transitions

        const updatedTransitions = transitions.map((t) => {
          const leftMoved = movedItemIds.has(t.leftClipId)
          const rightMoved = movedItemIds.has(t.rightClipId)

          if (leftMoved && rightMoved) {
            const leftClip = items.find((i) => i.id === t.leftClipId)
            const rightClip = items.find((i) => i.id === t.rightClipId)

            if (leftClip && rightClip && leftClip.trackId === rightClip.trackId) {
              return { ...t, trackId: leftClip.trackId }
            }
          }
          return t
        })

        useTransitionsStore.getState().setTransitions(updatedTransitions)
        applyTransitionRepairs(validUpdates.map((u) => u.id))

        useTimelineSettingsStore.getState().markDirty()
        warnIfOverlapping('MOVE_ITEMS')
      },
    },
  )
}

export function moveItemsWithTrackChanges(
  tracks: TimelineTrack[],
  updates: Array<{ id: string; from: number; trackId?: string }>,
): void {
  const itemById = useItemsStore.getState().itemById
  const dedupedById = new Map<string, { id: string; from: number; trackId?: string }>()
  for (const u of updates) {
    if (itemById[u.id] === undefined) continue
    const prev = dedupedById.get(u.id)
    dedupedById.set(u.id, {
      id: u.id,
      from: Math.max(0, roundFrame(u.from)),
      trackId: u.trackId ?? prev?.trackId,
    })
  }
  const validUpdates = Array.from(dedupedById.values())
  const compId = getActiveSessionCompositionId()
  const commands: EditorCommand[] = [
    {
      op: 'setTracks',
      composition_id: compId,
      tracks_json: serializeTracksForSession(tracks),
      prune_orphans: false,
    },
  ]
  if (validUpdates.length > 0) {
    commands.push({
      op: 'moveItems',
      composition_id: compId,
      moves: validUpdates.map((u) => ({
        item_id: u.id,
        new_from: u.from,
        ...(u.trackId !== undefined ? { new_track_id: u.trackId } : {}),
      })),
      repair_transitions: true,
    })
  }

  submitTyped('MOVE_ITEMS_WITH_TRACKS', commands, {
    payload: { count: validUpdates.length, trackCount: tracks.length },
    optimisticApply: () => {
      useItemsStore.getState().setTracks(tracks)
      useItemsStore.getState()._moveItems(validUpdates)

      const movedItemIds = new Set(validUpdates.map((u) => u.id))
      const items = useItemsStore.getState().items
      const transitions = useTransitionsStore.getState().transitions

      const updatedTransitions = transitions.map((t) => {
        const leftMoved = movedItemIds.has(t.leftClipId)
        const rightMoved = movedItemIds.has(t.rightClipId)

        if (leftMoved && rightMoved) {
          const leftClip = items.find((i) => i.id === t.leftClipId)
          const rightClip = items.find((i) => i.id === t.rightClipId)

          if (leftClip && rightClip && leftClip.trackId === rightClip.trackId) {
            return { ...t, trackId: leftClip.trackId }
          }
        }
        return t
      })

      useTransitionsStore.getState().setTransitions(updatedTransitions)
      applyTransitionRepairs(validUpdates.map((u) => u.id))
      useTimelineSettingsStore.getState().markDirty()
      warnIfOverlapping('MOVE_ITEMS_WITH_TRACKS')
    },
  })
}

function planDuplicateItems(
  itemIds: string[],
  positions: Array<{ from: number; trackId: string }>,
): {
  sourceIds: string[]
  newItems: TimelineItem[]
  copies: DuplicateItemSpecCommand[]
} {
  const itemsState = useItemsStore.getState()
  const activeCompositionId = getActiveCompositionId()
  const compositionById = useCompositionsStore.getState().compositionById
  const linkedGroupMap = new Map<string, string>()
  const duplicatedItemIdByOriginalId = new Map<string, string>()
  const sourceIds: string[] = []
  const rawNewItems: TimelineItem[] = []
  const copies: DuplicateItemSpecCommand[] = []

  for (let i = 0; i < itemIds.length; i += 1) {
    const original = itemsState.itemById[itemIds[i]!]
    const position = positions[i]
    if (!original || !position) continue
    if (
      activeCompositionId !== null &&
      isCompositionWrapperItem(original) &&
      wouldCreateCompositionCycle({
        parentCompositionId: activeCompositionId,
        insertedCompositionId: original.compositionId,
        compositionById,
      })
    ) {
      continue
    }

    const newId = crypto.randomUUID()
    const newOriginId = crypto.randomUUID()
    const newFrom = Math.max(0, roundFrame(position.from))
    const newLinkedGroupId = original.linkedGroupId
      ? (linkedGroupMap.get(original.linkedGroupId) ??
        linkedGroupMap
          .set(original.linkedGroupId, crypto.randomUUID())
          .get(original.linkedGroupId))
      : undefined

    const duplicate = normalizeFrameFields({
      ...original,
      id: newId,
      from: newFrom,
      trackId: position.trackId,
      originId: newOriginId,
      linkedGroupId: newLinkedGroupId,
    } as TimelineItem)

    sourceIds.push(original.id)
    rawNewItems.push(duplicate)
    duplicatedItemIdByOriginalId.set(original.id, newId)
    copies.push({
      source_id: original.id,
      new_id: newId,
      new_from: newFrom,
      new_track_id: position.trackId,
      ...(newLinkedGroupId !== undefined ? { new_linked_group_id: newLinkedGroupId } : {}),
      new_origin_id: newOriginId,
    })
  }

  const newItems = rawNewItems.map((item) => {
    const originalParentId = item.transformParent?.parentItemId
    const duplicatedParentId = originalParentId
      ? duplicatedItemIdByOriginalId.get(originalParentId)
      : undefined
    return duplicatedParentId
      ? ({
          ...item,
          transformParent: { ...item.transformParent, parentItemId: duplicatedParentId },
        } as TimelineItem)
      : item
  })

  return { sourceIds, newItems, copies }
}

export function duplicateItems(
  itemIds: string[],
  positions: Array<{ from: number; trackId: string }>,
): TimelineItem[] {
  const { sourceIds, newItems, copies } = planDuplicateItems(itemIds, positions)
  if (copies.length === 0) return []

  const result = submitTyped(
    'DUPLICATE_ITEMS',
    {
      op: 'duplicateItems',
      composition_id: getActiveSessionCompositionId(),
      copies,
      copy_transitions: true,
      copy_keyframes: true,
    },
    {
      payload: { itemIds: sourceIds, count: copies.length },
      optimisticApply: () => {
        useItemsStore.getState()._addItems(newItems)
        copyInternalTransitionsForDuplicatedItems(sourceIds, newItems)
        copyKeyframesForDuplicatedItems(sourceIds, newItems)
        useTimelineSettingsStore.getState().markDirty()
        return newItems
      },
    },
  )
  emitUiSound('confirm')
  return result
}

export function duplicateItemsWithTrackChanges(
  tracks: TimelineTrack[],
  itemIds: string[],
  positions: Array<{ from: number; trackId: string }>,
): TimelineItem[] {
  const { sourceIds, newItems, copies } = planDuplicateItems(itemIds, positions)
  const compId = getActiveSessionCompositionId()
  const commands: EditorCommand[] = [
    {
      op: 'setTracks',
      composition_id: compId,
      tracks_json: serializeTracksForSession(tracks),
      prune_orphans: false,
    },
  ]
  if (copies.length > 0) {
    commands.push({
      op: 'duplicateItems',
      composition_id: compId,
      copies,
      copy_transitions: true,
      copy_keyframes: true,
    })
  }

  return submitTyped('DUPLICATE_ITEMS_WITH_TRACKS', commands, {
    payload: { itemIds: sourceIds, count: copies.length, trackCount: tracks.length },
    optimisticApply: () => {
      useItemsStore.getState().setTracks(tracks)
      if (newItems.length > 0) {
        useItemsStore.getState()._addItems(newItems)
        copyInternalTransitionsForDuplicatedItems(sourceIds, newItems)
        copyKeyframesForDuplicatedItems(sourceIds, newItems)
      }
      useTimelineSettingsStore.getState().markDirty()
      return newItems
    },
  })
}

export * from './item-edit-actions'
