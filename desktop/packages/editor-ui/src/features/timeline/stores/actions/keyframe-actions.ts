import type { EditorCommand } from '@editor/host-bridge'
import type {
  AnimatableProperty,
  EasingType,
  ItemKeyframes,
  Keyframe,
  KeyframeRef,
  DirectLinkableProperty,
  DirectPropertyLink,
  PropertyExpression,
  PropertyKeyframes,
  VectorAnimatableProperty,
  VectorKeyframe,
  VectorPropertyKeyframes,
  TransformAnimatableProperty,
} from '@/types/keyframe'
import type {
  KeyframeAddPayload,
  KeyframeUpdatePayload,
  VectorKeyframeInput,
} from '../keyframes-store'
import type { AutoKeyframeOperation } from '@/features/timeline/deps/keyframes'
import { useKeyframesStore } from '../keyframes-store'
import { useItemsStore } from '../items-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { getActiveSessionCompositionId, useSessionStore } from '../session-store'
import {
  buildSetItemKeyframesCommands,
  canAddKeyframeAtFrame,
  getLogger,
  recordUi,
  serializeItemKeyframesForSession,
  submitTyped,
} from './shared'
import { buildEasingConfig, cleanupTrimmedKeyframes } from '@/features/timeline/deps/keyframes'
import {
  hasTransformParentDependency,
  isTransformParentInheritedProperty,
  wouldCreateItemDependencyCycle,
} from '@/shared/utils/transform-parenting'

function canonicalItemKeyframesJson(kf: ItemKeyframes | undefined): string | null {
  if (!kf) return null
  const hasContent =
    kf.properties.some((p) => p.keyframes.length > 0) ||
    (kf.vectorProperties?.some((p) => p.keyframes.length > 0) ?? false) ||
    (kf.propertyLinks?.length ?? 0) > 0 ||
    (kf.expressions?.length ?? 0) > 0 ||
    (kf.controls?.length ?? 0) > 0
  if (!hasContent) return null
  return serializeItemKeyframesForSession(kf)
}

function snapshotItemKeyframesJson(itemIds: Iterable<string>): Map<string, string | null> {
  const byId = useKeyframesStore.getState().keyframesByItemId
  const snapshot = new Map<string, string | null>()
  for (const id of itemIds) {
    if (snapshot.has(id)) continue
    snapshot.set(id, canonicalItemKeyframesJson(byId[id]))
  }
  return snapshot
}

function changedKeyframeItemIds(before: Map<string, string | null>): string[] {
  const byId = useKeyframesStore.getState().keyframesByItemId
  const changed: string[] = []
  for (const [id, prevJson] of before) {
    const nextJson = canonicalItemKeyframesJson(byId[id])
    if (nextJson !== prevJson) changed.push(id)
  }
  return changed
}

function submitKeyframesMutation<T>(
  type: string,
  touchedIds: Iterable<string>,
  mutate: () => T,
  payload?: Record<string, unknown>,
): T {
  const before = snapshotItemKeyframesJson(touchedIds)
  const result = mutate()
  const changedIds = changedKeyframeItemIds(before)
  if (changedIds.length === 0) return result
  const compId = getActiveSessionCompositionId()
  submitTyped(type, buildSetItemKeyframesCommands(changedIds, compId), {
    payload,
    optimisticApply: () => {
      useTimelineSettingsStore.getState().markDirty()
    },
  })
  return result
}

export function addKeyframe(
  itemId: string,
  property: AnimatableProperty,
  frame: number,
  value: number,
  easing?: EasingType,
): string {
  if (!canAddKeyframeAtFrame(itemId, frame)) {
    getLogger().warn('Cannot add keyframe in transition region', { itemId, property, frame })
    return ''
  }

  return submitKeyframesMutation(
    'ADD_KEYFRAME',
    [itemId],
    () => useKeyframesStore.getState()._addKeyframe(itemId, property, frame, value, easing),
    { itemId, property, frame },
  )
}

export function setDirectPropertyLink(itemId: string, link: DirectPropertyLink): void {
  const itemsState = useItemsStore.getState()
  const keyframesState = useKeyframesStore.getState()
  if (
    link.enabled &&
    (wouldCreateItemDependencyCycle(
        itemId,
        link.sourceItemId,
        (candidateId) => itemsState.itemById[candidateId],
        (candidateId) => keyframesState.keyframesByItemId[candidateId],
      ) ||
      (isTransformParentInheritedProperty(link.targetProperty) &&
        hasTransformParentDependency(
          itemId,
          link.sourceItemId,
          (candidateId) => itemsState.itemById[candidateId],
        )))
  ) {
    getLogger().warn('Cannot create a cyclic or redundant property link', {
      itemId,
      property: link.targetProperty,
      sourceItemId: link.sourceItemId,
      sourceProperty: link.sourceProperty,
    })
    return
  }

  submitKeyframesMutation(
    'SET_DIRECT_PROPERTY_LINK',
    [itemId],
    () => {
      useKeyframesStore.getState()._setDirectPropertyLink(itemId, link)
    },
    {
      itemId,
      property: link.targetProperty,
      sourceItemId: link.sourceItemId,
      sourceProperty: link.sourceProperty,
    },
  )
}

export function removeDirectPropertyLink(itemId: string, property: DirectLinkableProperty): void {
  submitKeyframesMutation(
    'REMOVE_DIRECT_PROPERTY_LINK',
    [itemId],
    () => {
      useKeyframesStore.getState()._removeDirectPropertyLink(itemId, property)
    },
    { itemId, property },
  )
}

/**
 * Stores an After Effects expression on a property (the session compiles and evaluates it; the
 * editor applies only sources `checkExpression` accepted).
 */
export function setPropertyExpression(
  itemId: string,
  targetProperty: DirectLinkableProperty,
  source: string,
  enabled: boolean,
): void {
  const expression: PropertyExpression = {
    type: 'expression',
    targetProperty,
    source,
    enabled,
    language: 'ae',
  }
  submitKeyframesMutation(
    'SET_PROPERTY_EXPRESSION',
    [itemId],
    () => {
      useKeyframesStore.getState()._setPropertyExpression(itemId, expression)
    },
    { itemId, property: expression.targetProperty, enabled: expression.enabled },
  )
}

export function removePropertyExpression(itemId: string, property: DirectLinkableProperty): void {
  submitKeyframesMutation(
    'REMOVE_PROPERTY_EXPRESSION',
    [itemId],
    () => {
      useKeyframesStore.getState()._removePropertyExpression(itemId, property)
    },
    { itemId, property },
  )
}

export function upsertVectorKeyframe(
  itemId: string,
  property: VectorAnimatableProperty,
  input: VectorKeyframeInput,
): string {
  if (!canAddKeyframeAtFrame(itemId, input.frame)) {
    getLogger().warn('Cannot add vector keyframe in transition region', {
      itemId,
      property,
      frame: input.frame,
    })
    return ''
  }

  return submitKeyframesMutation(
    'UPSERT_VECTOR_KEYFRAME',
    [itemId],
    () => useKeyframesStore.getState()._upsertVectorKeyframe(itemId, property, input),
    { itemId, property, frame: input.frame },
  )
}

export function updateVectorKeyframe(
  itemId: string,
  property: VectorAnimatableProperty,
  keyframeId: string,
  updates: Partial<Omit<VectorKeyframe, 'id'>>,
): void {
  if (typeof updates.frame === 'number' && !canAddKeyframeAtFrame(itemId, updates.frame)) {
    getLogger().warn('Cannot move vector keyframe into transition region', {
      itemId,
      property,
      keyframeId,
      frame: updates.frame,
    })
    return
  }

  submitKeyframesMutation(
    'UPDATE_VECTOR_KEYFRAME',
    [itemId],
    () => {
      useKeyframesStore.getState()._updateVectorKeyframe(itemId, property, keyframeId, updates)
    },
    { itemId, property, keyframeId },
  )
}

export function removeVectorKeyframe(
  itemId: string,
  property: VectorAnimatableProperty,
  keyframeId: string,
): void {
  submitKeyframesMutation(
    'REMOVE_VECTOR_KEYFRAME',
    [itemId],
    () => {
      useKeyframesStore.getState()._removeVectorKeyframe(itemId, property, keyframeId)
    },
    { itemId, property, keyframeId },
  )
}

export function promoteTransformToVector(
  itemId: string,
  vectorProperty: VectorPropertyKeyframes,
  removeScalarProperties: readonly TransformAnimatableProperty[],
): void {
  submitKeyframesMutation(
    'PROMOTE_TRANSFORM_TO_VECTOR',
    [itemId],
    () => {
      useKeyframesStore
        .getState()
        ._replaceScalarPropertiesWithVectorProperty(itemId, vectorProperty, removeScalarProperties)
    },
    { itemId, property: vectorProperty.property },
  )
}

export function setVectorDimensionsSeparated(
  itemId: string,
  property: VectorAnimatableProperty,
  separated: boolean,
  conversion: {
    scalarProperties?: readonly PropertyKeyframes[]
    vectorProperty?: VectorPropertyKeyframes
  } = {},
): void {
  const commandType = separated ? 'SEPARATE_VECTOR_DIMENSIONS' : 'COMBINE_VECTOR_DIMENSIONS'
  const before = snapshotItemKeyframesJson([itemId])
  const beforeSeparated = [
    ...(useKeyframesStore.getState().keyframesByItemId[itemId]?.separatedVectorProperties ?? []),
  ]
  useKeyframesStore.getState()._setVectorDimensionsSeparated(itemId, property, {
    separated,
    ...conversion,
  })
  const afterSeparated = [
    ...(useKeyframesStore.getState().keyframesByItemId[itemId]?.separatedVectorProperties ?? []),
  ]
  const changedIds = changedKeyframeItemIds(before)
  const sepChanged = JSON.stringify(beforeSeparated) !== JSON.stringify(afterSeparated)
  if (changedIds.length === 0 && !sepChanged) return

  const compId = getActiveSessionCompositionId()
  const commands: EditorCommand[] = buildSetItemKeyframesCommands(changedIds, compId)
  if (sepChanged) {
    commands.push({
      op: 'setUiMeta',
      composition_id: compId,
      separated_vector_properties_json: JSON.stringify({ [itemId]: afterSeparated }),
    })
  }
  if (changedIds.length > 0 || useSessionStore.getState().sessionOpen) {
    submitTyped(commandType, commands, {
      payload: { itemId, property, separated },
      optimisticApply: () => useTimelineSettingsStore.getState().markDirty(),
    })
    return
  }
  const restoreSeparated = (nextList: VectorAnimatableProperty[]) => {
    const store = useKeyframesStore.getState()
    const existing = store.keyframesByItemId[itemId]
    if (existing) {
      store.setKeyframes(
        store.keyframes.map((e) =>
          e.itemId === itemId ? { ...e, separatedVectorProperties: [...nextList] } : e,
        ),
      )
    } else if (nextList.length > 0) {
      store.setKeyframes([
        ...store.keyframes,
        { itemId, animationVersion: 2, properties: [], separatedVectorProperties: [...nextList] },
      ])
    }
    useTimelineSettingsStore.getState().markDirty()
  }
  recordUi(
    commandType,
    () => useTimelineSettingsStore.getState().markDirty(),
    { itemId, property, separated },
    { undo: () => restoreSeparated(beforeSeparated), redo: () => restoreSeparated(afterSeparated) },
  )
}

export function addKeyframes(payloads: KeyframeAddPayload[]): string[] {
  if (payloads.length === 0) return []

  const validPayloads = payloads.filter((p) => canAddKeyframeAtFrame(p.itemId, p.frame))

  if (validPayloads.length === 0) {
    getLogger().warn('All keyframes blocked by transition regions', {
      originalCount: payloads.length,
    })
    return []
  }

  if (validPayloads.length < payloads.length) {
    getLogger().warn('Some keyframes blocked by transition regions', {
      originalCount: payloads.length,
      validCount: validPayloads.length,
    })
  }

  return submitKeyframesMutation(
    'ADD_KEYFRAMES',
    validPayloads.map((p) => p.itemId),
    () => useKeyframesStore.getState()._addKeyframes(validPayloads),
    { count: validPayloads.length },
  )
}

export interface MotionPresetClear {
  itemId: string
  property: AnimatableProperty
  fromFrame?: number
  toFrame?: number
}

export interface MotionPresetVectorApply {
  itemId: string
  property: VectorAnimatableProperty
  keyframes: VectorKeyframeInput[]
  replaceRange?: { fromFrame: number; toFrame: number }
}

const VECTOR_SCALAR_PROPERTIES: Record<
  VectorAnimatableProperty,
  readonly [TransformAnimatableProperty, TransformAnimatableProperty]
> = {
  position: ['x', 'y'],
  scale: ['width', 'height'],
  anchor: ['anchorX', 'anchorY'],
}

export function applyMotionPresetKeyframes(
  payloads: KeyframeAddPayload[],
  clearProperties: MotionPresetClear[] = [],
  vectorApplies: MotionPresetVectorApply[] = [],
): string[] {
  if (payloads.length === 0 && vectorApplies.length === 0) return []

  const validPayloads = payloads.filter((p) => canAddKeyframeAtFrame(p.itemId, p.frame))
  const vectorFrames = vectorApplies.flatMap((apply) =>
    apply.keyframes.map((keyframe) => ({ itemId: apply.itemId, frame: keyframe.frame })),
  )
  const validVectorFrames = vectorFrames.filter((entry) =>
    canAddKeyframeAtFrame(entry.itemId, entry.frame),
  )
  if (validPayloads.length < payloads.length || validVectorFrames.length < vectorFrames.length) {
    getLogger().warn('Preset keyframes blocked by transition regions; skipping apply', {
      originalCount: payloads.length,
      validCount: validPayloads.length,
      vectorCount: vectorFrames.length,
      validVectorCount: validVectorFrames.length,
    })
    return []
  }

  const touchedIds = [
    ...clearProperties.map((clear) => clear.itemId),
    ...validPayloads.map((p) => p.itemId),
    ...vectorApplies.map((apply) => apply.itemId),
  ]

  return submitKeyframesMutation(
    'APPLY_MOTION_PRESET_KEYFRAMES',
    touchedIds,
    () => {
      const keyframesStore = useKeyframesStore.getState()
      for (const clear of clearProperties) {
        if (clear.fromFrame === undefined || clear.toFrame === undefined) {
          keyframesStore._removeKeyframesForProperty(clear.itemId, clear.property)
          continue
        }
        const group = keyframesStore.keyframesByItemId[clear.itemId]?.properties.find(
          (entry) => entry.property === clear.property,
        )
        if (!group) continue
        const refs = group.keyframes
          .filter((kf) => kf.frame >= clear.fromFrame! && kf.frame <= clear.toFrame!)
          .map((kf) => ({ itemId: clear.itemId, property: clear.property, keyframeId: kf.id }))
        if (refs.length > 0) keyframesStore._removeKeyframes(refs)
      }
      const ids = keyframesStore._addKeyframes(validPayloads)
      for (const apply of vectorApplies) {
        const existing =
          keyframesStore.keyframesByItemId[apply.itemId]?.vectorProperties?.find(
            (candidate) => candidate.property === apply.property,
          )?.keyframes ?? []
        const byFrame = new Map(
          existing
            .filter(
              (keyframe) =>
                !apply.replaceRange ||
                keyframe.frame < apply.replaceRange.fromFrame ||
                keyframe.frame > apply.replaceRange.toFrame,
            )
            .map((keyframe) => [keyframe.frame, keyframe]),
        )
        for (const input of apply.keyframes) {
          if (!apply.replaceRange && byFrame.has(input.frame)) continue
          const existingAtFrame = byFrame.get(input.frame)
          const id = existingAtFrame?.id ?? crypto.randomUUID()
          byFrame.set(input.frame, {
            id,
            frame: input.frame,
            value: input.value,
            easing: input.easing ?? 'linear',
            easingConfig: input.easingConfig,
            temporalEase: input.temporalEase,
            spatial: input.spatial,
            source: input.source,
          })
          ids.push(id)
        }
        keyframesStore._replaceScalarPropertiesWithVectorProperty(
          apply.itemId,
          {
            property: apply.property,
            keyframes: [...byFrame.values()].sort((left, right) => left.frame - right.frame),
          },
          VECTOR_SCALAR_PROPERTIES[apply.property],
        )
      }
      return ids
    },
    {
      count: validPayloads.length + vectorFrames.length,
      cleared: clearProperties.length,
      vectorApplies: vectorApplies.length,
    },
  )
}

export function updateKeyframe(
  itemId: string,
  property: AnimatableProperty,
  keyframeId: string,
  updates: Partial<Omit<Keyframe, 'id'>>,
): void {
  if (typeof updates.frame === 'number' && !canAddKeyframeAtFrame(itemId, updates.frame)) {
    getLogger().warn('Cannot move keyframe into transition region', {
      itemId,
      property,
      keyframeId,
      frame: updates.frame,
    })
    return
  }

  submitKeyframesMutation(
    'UPDATE_KEYFRAME',
    [itemId],
    () => {
      useKeyframesStore.getState()._updateKeyframe(itemId, property, keyframeId, updates)
    },
    { itemId, property, keyframeId },
  )
}

export function updateKeyframes(updates: KeyframeUpdatePayload[]): void {
  if (updates.length === 0) return

  const validUpdates = updates.filter((update) => {
    if (typeof update.updates.frame !== 'number') {
      return true
    }

    const allowed = canAddKeyframeAtFrame(update.itemId, update.updates.frame)
    if (!allowed) {
      getLogger().warn('Cannot move keyframe into transition region', {
        itemId: update.itemId,
        property: update.property,
        keyframeId: update.keyframeId,
        frame: update.updates.frame,
      })
    }
    return allowed
  })

  if (validUpdates.length === 0) return

  submitKeyframesMutation(
    'UPDATE_KEYFRAMES',
    validUpdates.map((u) => u.itemId),
    () => {
      useKeyframesStore.getState()._updateKeyframes(validUpdates)
    },
    { count: validUpdates.length },
  )
}

export function applyAutoKeyframeOperations(operations: AutoKeyframeOperation[]): void {
  if (operations.length === 0) return

  submitKeyframesMutation(
    'APPLY_AUTO_KEYFRAME_OPERATIONS',
    operations.map((op) => op.itemId),
    () => {
      const keyframesStore = useKeyframesStore.getState()

      for (const operation of operations) {
        if (operation.type === 'vector-update') {
          keyframesStore._updateVectorKeyframe(
            operation.itemId,
            operation.property,
            operation.keyframeId,
            operation.updates,
          )
          continue
        }

        if (operation.type === 'vector-add') {
          if (!canAddKeyframeAtFrame(operation.itemId, operation.frame)) {
            getLogger().warn('Cannot add vector auto keyframe in transition region', {
              itemId: operation.itemId,
              property: operation.property,
              frame: operation.frame,
            })
            continue
          }
          keyframesStore._upsertVectorKeyframe(operation.itemId, operation.property, {
            frame: operation.frame,
            value: operation.value,
            easing: operation.easing,
          })
          continue
        }

        if (operation.type === 'update') {
          keyframesStore._updateKeyframe(
            operation.itemId,
            operation.property,
            operation.keyframeId,
            operation.updates,
          )
          continue
        }

        if (!canAddKeyframeAtFrame(operation.itemId, operation.frame)) {
          getLogger().warn('Cannot add auto keyframe in transition region', {
            itemId: operation.itemId,
            property: operation.property,
            frame: operation.frame,
          })
          continue
        }

        keyframesStore._addKeyframe(
          operation.itemId,
          operation.property,
          operation.frame,
          operation.value,
          operation.easing,
        )
      }
    },
    { count: operations.length },
  )
}

export function removeKeyframe(
  itemId: string,
  property: AnimatableProperty,
  keyframeId: string,
): void {
  submitKeyframesMutation(
    'REMOVE_KEYFRAME',
    [itemId],
    () => {
      useKeyframesStore.getState()._removeKeyframe(itemId, property, keyframeId)
    },
    { itemId, property, keyframeId },
  )
}

export function removeKeyframesForItem(itemId: string): void {
  submitKeyframesMutation(
    'REMOVE_KEYFRAMES_FOR_ITEM',
    [itemId],
    () => {
      useKeyframesStore.getState()._removeKeyframesForItem(itemId)
    },
    { itemId },
  )
}

export function removeKeyframesForProperty(itemId: string, property: AnimatableProperty): void {
  submitKeyframesMutation(
    'REMOVE_KEYFRAMES_FOR_PROPERTY',
    [itemId],
    () => {
      useKeyframesStore.getState()._removeKeyframesForProperty(itemId, property)
    },
    { itemId, property },
  )
}

export function removePresetKeyframeApplication(itemId: string, applicationId: string): void {
  submitKeyframesMutation(
    'REMOVE_PRESET_KEYFRAME_APPLICATION',
    [itemId],
    () => {
      useKeyframesStore.getState()._removeKeyframesByApplication(itemId, applicationId)
    },
    { itemId, applicationId },
  )
}

export function removeManualKeyframes(itemId: string): void {
  submitKeyframesMutation(
    'REMOVE_MANUAL_KEYFRAMES',
    [itemId],
    () => {
      useKeyframesStore.getState()._removeManualKeyframes(itemId)
    },
    { itemId },
  )
}

export function trimAnimationToItemBounds(itemId: string): number {
  return submitKeyframesMutation(
    'TRIM_ANIMATION_TO_BOUNDS',
    [itemId],
    () => {
      const item = useItemsStore.getState().itemById[itemId]
      const store = useKeyframesStore.getState()
      const itemKeyframes = store.getKeyframesForItem(itemId)
      if (!item || !itemKeyframes) return 0

      const result = cleanupTrimmedKeyframes(
        itemKeyframes,
        item.durationInFrames,
        useTimelineSettingsStore.getState().fps,
      )
      if (result.removedCount === 0) return 0

      store.setKeyframes(
        store.keyframes.map((candidate) =>
          candidate.itemId === itemId ? result.itemKeyframes : candidate,
        ),
      )
      return result.removedCount
    },
    { itemId },
  )
}

export function removeKeyframes(refs: KeyframeRef[]): void {
  if (refs.length === 0) return

  submitKeyframesMutation(
    'REMOVE_KEYFRAMES',
    refs.map((r) => r.itemId),
    () => {
      useKeyframesStore.getState()._removeKeyframes(refs)
    },
    { count: refs.length },
  )
}

function resolveVectorPropertyForEasyEase(
  property: AnimatableProperty,
): { property: VectorAnimatableProperty; axis: 'x' | 'y' } | null {
  if (property === 'x') return { property: 'position', axis: 'x' }
  if (property === 'y') return { property: 'position', axis: 'y' }
  if (property === 'width') return { property: 'scale', axis: 'x' }
  if (property === 'height') return { property: 'scale', axis: 'y' }
  if (property === 'anchorX') return { property: 'anchor', axis: 'x' }
  if (property === 'anchorY') return { property: 'anchor', axis: 'y' }
  return null
}

export function applyEasyEaseToKeyframes(refs: readonly KeyframeRef[]): number {
  if (refs.length === 0) return 0

  return submitKeyframesMutation(
    'EASY_EASE_KEYFRAMES',
    refs.map((r) => r.itemId),
    () => {
      const keyframesStore = useKeyframesStore.getState()
      const scalarUpdates: KeyframeUpdatePayload[] = []
      const updatedVectorKeys = new Set<string>()
      let updatedCount = 0

      for (const ref of refs) {
        const itemKeyframes = keyframesStore.getKeyframesForItem(ref.itemId)
        if (!itemKeyframes) continue

        const scalarKeyframe = itemKeyframes.properties
          .find((candidate) => candidate.property === ref.property)
          ?.keyframes.find((candidate) => candidate.id === ref.keyframeId)

        if (scalarKeyframe) {
          scalarUpdates.push({
            itemId: ref.itemId,
            property: ref.property,
            keyframeId: ref.keyframeId,
            updates: {
              easing: 'ease-in-out',
              easingConfig: buildEasingConfig('ease-in-out', scalarKeyframe.easingConfig),
            },
          })
          updatedCount += 1
          continue
        }

        const vectorMapping = resolveVectorPropertyForEasyEase(ref.property)
        if (!vectorMapping) continue

        const storedId =
          vectorMapping.axis === 'y' && ref.keyframeId.endsWith(':y')
            ? ref.keyframeId.slice(0, -2)
            : ref.keyframeId
        const vectorKeyframe = itemKeyframes.vectorProperties
          ?.find((candidate) => candidate.property === vectorMapping.property)
          ?.keyframes.find((candidate) => candidate.id === storedId)

        if (!vectorKeyframe) continue
        const vectorKey = `${ref.itemId}:${vectorMapping.property}:${storedId}`
        if (updatedVectorKeys.has(vectorKey)) continue
        updatedVectorKeys.add(vectorKey)

        keyframesStore._updateVectorKeyframe(ref.itemId, vectorMapping.property, storedId, {
          easing: 'ease-in-out',
          easingConfig: buildEasingConfig('ease-in-out', vectorKeyframe.easingConfig),
        })
        updatedCount += 1
      }

      if (scalarUpdates.length > 0) {
        keyframesStore._updateKeyframes(scalarUpdates)
      }

      return updatedCount
    },
    { count: refs.length },
  )
}
