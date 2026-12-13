import type { EditorCommand } from '@editor/host-bridge'
import type { TransformProperties } from '@/types/transform'
import type { AnimatableProperty } from '@/types/keyframe'
import type { MaskVertex } from '@/types/masks'
import type { LayoutConfig } from '../../utils/bento-layout'
import type {
  BatchTransformCommandOptions,
  TransformCommandOptions,
  TransformHistoryOperation,
} from '../../types'
import type { AutoKeyframeOperation } from '@/features/timeline/deps/keyframes'
import { computeLayout, buildTransitionChains } from '../../utils/bento-layout'
import { useItemsStore } from '../items-store'
import { useKeyframesStore } from '../keyframes-store'
import { getActiveSessionCompositionId } from '../session-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { useTransitionsStore } from '../transitions-store'
import { buildTransitionIndexes } from '../../utils/transition-indexes'
import {
  buildSetItemKeyframesCommands,
  canAddKeyframeAtFrame,
  getLogger,
  serializeItemPatchesForSession,
  submitTyped,
  type ItemPatchEntry,
} from './shared'

function getTransformKeys(transform: Partial<TransformProperties>): Set<string> {
  const keys = new Set<string>()
  for (const key of Object.keys(transform)) {
    keys.add(key)
  }
  return keys
}

function inferTransformOperation(keys: Set<string>): TransformHistoryOperation {
  const hasPosition = keys.has('x') || keys.has('y')
  const hasSize = keys.has('width') || keys.has('height')
  const hasRotation = keys.has('rotation')
  const hasOpacity = keys.has('opacity')
  const hasCornerRadius = keys.has('cornerRadius')
  const hasOther = [...keys].some(
    (key) =>
      key !== 'x' &&
      key !== 'y' &&
      key !== 'width' &&
      key !== 'height' &&
      key !== 'rotation' &&
      key !== 'opacity' &&
      key !== 'cornerRadius',
  )

  if (hasPosition && !hasSize && !hasRotation && !hasOpacity && !hasCornerRadius && !hasOther) {
    return 'move'
  }
  if (hasSize && !hasPosition && !hasRotation && !hasOpacity && !hasCornerRadius && !hasOther) {
    return 'resize'
  }
  if (hasRotation && !hasPosition && !hasSize && !hasOpacity && !hasCornerRadius && !hasOther) {
    return 'rotate'
  }
  if (hasOpacity && !hasPosition && !hasSize && !hasRotation && !hasCornerRadius && !hasOther) {
    return 'opacity'
  }
  if (hasCornerRadius && !hasPosition && !hasSize && !hasRotation && !hasOpacity && !hasOther) {
    return 'corner_radius'
  }
  return 'transform'
}

function inferTransformOperationFromMap(
  transformsMap: Map<string, Partial<TransformProperties>>,
): TransformHistoryOperation {
  const unionKeys = new Set<string>()
  for (const transform of transformsMap.values()) {
    for (const key of Object.keys(transform)) {
      unionKeys.add(key)
    }
  }
  return inferTransformOperation(unionKeys)
}

function applyAutoKeyframeOperationsInCommand(
  operations: readonly AutoKeyframeOperation[],
): Set<string> {
  const touchedItemIds = new Set<string>()
  if (operations.length === 0) return touchedItemIds
  const keyframesStore = useKeyframesStore.getState()

  for (const autoOperation of operations) {
    if (autoOperation.type === 'vector-update') {
      keyframesStore._updateVectorKeyframe(
        autoOperation.itemId,
        autoOperation.property,
        autoOperation.keyframeId,
        autoOperation.updates,
      )
      touchedItemIds.add(autoOperation.itemId)
      continue
    }
    if (autoOperation.type === 'update') {
      keyframesStore._updateKeyframe(
        autoOperation.itemId,
        autoOperation.property,
        autoOperation.keyframeId,
        autoOperation.updates,
      )
      touchedItemIds.add(autoOperation.itemId)
      continue
    }

    if (!canAddKeyframeAtFrame(autoOperation.itemId, autoOperation.frame)) {
      getLogger().warn('Cannot add auto keyframe in transition region', {
        itemId: autoOperation.itemId,
        property: autoOperation.property,
        frame: autoOperation.frame,
      })
      continue
    }

    if (autoOperation.type === 'vector-add') {
      keyframesStore._upsertVectorKeyframe(autoOperation.itemId, autoOperation.property, {
        frame: autoOperation.frame,
        value: autoOperation.value,
        easing: autoOperation.easing,
      })
    } else {
      keyframesStore._addKeyframe(
        autoOperation.itemId,
        autoOperation.property,
        autoOperation.frame,
        autoOperation.value,
        autoOperation.easing,
      )
    }
    touchedItemIds.add(autoOperation.itemId)
  }

  return touchedItemIds
}

function submitTransformAndKeyframes(
  type: string,
  itemPatches: readonly ItemPatchEntry[],
  changedKeyframeItemIds: Iterable<string>,
  payload?: Record<string, unknown>,
): void {
  const compId = getActiveSessionCompositionId()
  const commands: EditorCommand[] = []
  if (itemPatches.length > 0) {
    commands.push({
      op: 'patchItems',
      composition_id: compId,
      patches_json: serializeItemPatchesForSession(itemPatches),
      repair_transitions: false,
    })
  }
  commands.push(...buildSetItemKeyframesCommands(changedKeyframeItemIds, compId))
  if (commands.length === 0) return

  submitTyped(type, commands, {
    payload,
    optimisticApply: () => {
      useTimelineSettingsStore.getState().markDirty()
    },
  })
}

interface MaskEditCommit {
  pathVertices?: MaskVertex[]
  transform?: Partial<TransformProperties>
  autoKeyframeOperations?: AutoKeyframeOperation[]
}

export function updateItemTransform(
  id: string,
  transform: Partial<TransformProperties>,
  options?: TransformCommandOptions,
): void {
  const transformKeys = getTransformKeys(transform)
  const operation = options?.operation ?? inferTransformOperation(transformKeys)
  const autoKeyframeOperations = options?.autoKeyframeOperations ?? []
  if (transformKeys.size === 0 && autoKeyframeOperations.length === 0) return

  const beforeItem = useItemsStore.getState().itemById[id]
  if (transformKeys.size > 0) {
    useItemsStore.getState()._updateItemTransform(id, transform)
  }
  const touchedKfIds = applyAutoKeyframeOperationsInCommand(autoKeyframeOperations)
  const afterItem = useItemsStore.getState().itemById[id]
  const itemPatches: ItemPatchEntry[] =
    transformKeys.size > 0 && afterItem && afterItem !== beforeItem
      ? [{ id, transform: afterItem.transform ?? null }]
      : []

  submitTransformAndKeyframes('UPDATE_TRANSFORM', itemPatches, touchedKfIds, {
    id,
    operation,
    properties: [...transformKeys],
    autoKeyframeOperationCount: autoKeyframeOperations.length,
  })
}

export function commitMaskEdit(
  id: string,
  commit: MaskEditCommit,
  options?: TransformCommandOptions,
): void {
  const transform = commit.transform ?? {}
  const transformKeys = getTransformKeys(transform)
  const autoKeyframeOperations = commit.autoKeyframeOperations ?? []

  if (!commit.pathVertices && transformKeys.size === 0 && autoKeyframeOperations.length === 0) {
    return
  }

  const operation =
    options?.operation ??
    (commit.pathVertices ? 'transform' : inferTransformOperation(transformKeys))

  const beforeItem = useItemsStore.getState().itemById[id]
  if (commit.pathVertices) {
    useItemsStore.getState()._updateItem(id, { pathVertices: commit.pathVertices })
  }
  if (transformKeys.size > 0) {
    useItemsStore.getState()._updateItemTransform(id, transform)
  }
  const touchedKfIds = applyAutoKeyframeOperationsInCommand(autoKeyframeOperations)
  const afterItem = useItemsStore.getState().itemById[id]
  const itemPatches: ItemPatchEntry[] = []
  if (afterItem && afterItem !== beforeItem) {
    const patch: Record<string, unknown> = { id }
    if (commit.pathVertices) {
      patch.pathVertices = (afterItem as { pathVertices?: unknown }).pathVertices ?? null
    }
    if (transformKeys.size > 0) {
      patch.transform = afterItem.transform ?? null
    }
    itemPatches.push(patch as ItemPatchEntry)
  }

  submitTransformAndKeyframes('COMMIT_MASK_EDIT', itemPatches, touchedKfIds, {
    id,
    operation,
    hasPathVertices: !!commit.pathVertices,
    properties: [...transformKeys],
    autoKeyframeOperationCount: autoKeyframeOperations.length,
  })
}

export function resetItemTransform(id: string): void {
  const beforeItem = useItemsStore.getState().itemById[id]
  if (!beforeItem) return
  useItemsStore.getState()._resetItemTransform(id)
  const afterItem = useItemsStore.getState().itemById[id]
  if (!afterItem || afterItem === beforeItem) return
  submitTransformAndKeyframes('RESET_TRANSFORM', [{ id, transform: afterItem.transform ?? null }], [], { id })
}

export function updateItemsTransform(
  ids: string[],
  transform: Partial<TransformProperties>,
  options?: TransformCommandOptions,
): void {
  const keys = getTransformKeys(transform)
  const operation = options?.operation ?? inferTransformOperation(keys)
  const beforeById = useItemsStore.getState().itemById
  useItemsStore.getState()._updateItemsTransform(ids, transform)
  const afterById = useItemsStore.getState().itemById
  const itemPatches: ItemPatchEntry[] = []
  for (const id of new Set(ids)) {
    const after = afterById[id]
    if (after && after !== beforeById[id]) {
      itemPatches.push({ id, transform: after.transform ?? null })
    }
  }
  submitTransformAndKeyframes('UPDATE_TRANSFORMS', itemPatches, [], {
    ids,
    count: ids.length,
    operation,
    properties: [...keys],
  })
}

export function updateItemsTransformMap(
  transformsMap: Map<string, Partial<TransformProperties>>,
  options?: BatchTransformCommandOptions,
): void {
  const itemUpdates = options?.itemUpdates
  if (
    transformsMap.size === 0 &&
    (options?.autoKeyframeOperations?.length ?? 0) === 0 &&
    (itemUpdates?.size ?? 0) === 0
  ) {
    return
  }
  const operation = options?.operation ?? inferTransformOperationFromMap(transformsMap)
  const autoKeyframeOperations = options?.autoKeyframeOperations ?? []

  const candidateIds = new Set<string>([...transformsMap.keys(), ...(itemUpdates?.keys() ?? [])])
  const beforeById = useItemsStore.getState().itemById
  useItemsStore.getState()._updateItemsTransformMap(transformsMap, itemUpdates)
  const afterById = useItemsStore.getState().itemById
  const itemPatches: ItemPatchEntry[] = []
  for (const id of candidateIds) {
    const after = afterById[id]
    if (!after || after === beforeById[id]) continue
    const patch: Record<string, unknown> = { id }
    if (transformsMap.has(id)) {
      patch.transform = after.transform ?? null
    }
    const extra = itemUpdates?.get(id)
    if (extra) {
      const afterRec = after as unknown as Record<string, unknown>
      for (const key of Object.keys(extra)) {
        if (key === 'id') continue
        patch[key] = afterRec[key]
      }
    }
    itemPatches.push(patch as ItemPatchEntry)
  }
  const touchedKfIds = applyAutoKeyframeOperationsInCommand(autoKeyframeOperations)

  submitTransformAndKeyframes('UPDATE_TRANSFORMS', itemPatches, touchedKfIds, {
    count: transformsMap.size,
    operation,
    itemUpdateCount: itemUpdates?.size ?? 0,
    autoKeyframeOperationCount: autoKeyframeOperations.length,
  })
}

const BENTO_PROPERTIES: AnimatableProperty[] = ['x', 'y', 'width', 'height', 'rotation']

export function applyBentoLayout(
  itemIds: string[],
  canvasWidth: number,
  canvasHeight: number,
  config?: LayoutConfig,
  orderedChains?: string[][],
): void {
  const items = useItemsStore.getState().items

  const visualItemIds = itemIds.filter((id) => {
    const item = items.find((i) => i.id === id)
    return item != null && item.type !== 'audio'
  })

  if (visualItemIds.length < 2) return

  let chains: string[][]
  if (orderedChains && orderedChains.length > 0) {
    const visualSet = new Set(visualItemIds)
    chains = orderedChains
      .map((chain) => chain.filter((id) => visualSet.has(id)))
      .filter((chain) => chain.length > 0)
  } else {
    const transitions = useTransitionsStore.getState().transitions
    const { transitionsByClipId } = buildTransitionIndexes(transitions)
    chains = buildTransitionChains(visualItemIds, transitionsByClipId)
  }

  const layoutItems = chains.map((chain) => {
    const firstItem = items.find((i) => i.id === chain[0])
    const sw = (firstItem && 'sourceWidth' in firstItem && firstItem.sourceWidth) || canvasWidth
    const sh = (firstItem && 'sourceHeight' in firstItem && firstItem.sourceHeight) || canvasHeight
    return { id: chain[0]!, sourceWidth: sw, sourceHeight: sh }
  })

  const resolvedConfig: LayoutConfig = config ?? { preset: 'auto' }
  const chainTransformsMap = computeLayout(layoutItems, canvasWidth, canvasHeight, resolvedConfig)

  const transformsMap = new Map<string, TransformProperties>()
  for (const chain of chains) {
    const transform = chainTransformsMap.get(chain[0]!)
    if (!transform) continue
    for (const id of chain) {
      transformsMap.set(id, transform)
    }
  }

  const kfBefore = useKeyframesStore.getState().keyframesByItemId
  const kfStore = useKeyframesStore.getState()
  for (const id of visualItemIds) {
    for (const prop of BENTO_PROPERTIES) {
      kfStore._removeKeyframesForProperty(id, prop)
    }
  }
  const kfAfter = useKeyframesStore.getState().keyframesByItemId
  const touchedKfIds = visualItemIds.filter((id) => kfAfter[id] !== kfBefore[id])

  const beforeItems = useItemsStore.getState().itemById
  useItemsStore.getState()._updateItemsTransformMap(transformsMap)
  const afterItems = useItemsStore.getState().itemById
  const itemPatches: ItemPatchEntry[] = []
  for (const id of transformsMap.keys()) {
    const after = afterItems[id]
    if (after && after !== beforeItems[id]) {
      itemPatches.push({ id, transform: after.transform ?? null })
    }
  }

  submitTransformAndKeyframes('APPLY_BENTO_LAYOUT', itemPatches, touchedKfIds, {
    count: visualItemIds.length,
  })
}
