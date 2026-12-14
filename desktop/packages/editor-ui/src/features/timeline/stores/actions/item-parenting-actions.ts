import type { TimelineItem } from '@/types/timeline'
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
  submitTyped,
  type ItemPatchEntry,
} from './shared'
import {
  resolveItemTransformAtFrame,
  resolveItemTransformAtRelativeFrame,
} from '@/features/timeline/deps/composition-runtime'
import {
  createTransformParentBinding,
  hasRedundantTransformParentLink,
  wouldCreateTransformParentCycle,
} from '@/shared/utils/transform-parenting'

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

