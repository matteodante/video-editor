import type {
  AnimatableProperty,
  ItemKeyframes,
  Keyframe,
  KeyframeRef,
  VectorAnimatableProperty,
  VectorKeyframe,
} from '@/types/keyframe'
import type { ResolvedTransform } from '@/types/transform'
import {
  buildVectorPromotionPlan,
  useKeyframesStore,
  useKeyframeSelectionStore,
} from '@/features/editor/deps/timeline-motion'
import {
  findStoredVectorKeyframe,
  getStoredVectorKeyframeId,
  getVectorPropertyProxy,
} from '@/features/editor/deps/keyframes-contract'

export function resolveMultiSelectedScalarValues(
  itemId: string,
  selectedKeyframes: readonly KeyframeRef[],
  originalKeyframesByProperty: Partial<Record<AnimatableProperty, Keyframe[]>>,
): Partial<Record<AnimatableProperty, number>> {
  const counts = new Map<AnimatableProperty, number>()
  const values: Partial<Record<AnimatableProperty, number>> = {}
  for (let i = selectedKeyframes.length - 1; i >= 0; i -= 1) {
    const ref = selectedKeyframes[i]!
    if (ref.itemId !== itemId) continue
    const kf = (originalKeyframesByProperty[ref.property] ?? []).find((c) => c.id === ref.keyframeId)
    if (!kf) continue
    counts.set(ref.property, (counts.get(ref.property) ?? 0) + 1)
    if (values[ref.property] === undefined) values[ref.property] = kf.value
  }
  for (const [prop, count] of counts) {
    if (count <= 1) delete values[prop]
  }
  return values
}

export function resolveMultiSelectedVectorValues(
  itemId: string,
  itemKeyframes: ItemKeyframes | undefined,
  selectedKeyframes: readonly KeyframeRef[],
): Map<VectorAnimatableProperty, VectorKeyframe['value']> {
  const seenIds = new Map<VectorAnimatableProperty, Set<string>>()
  const values = new Map<VectorAnimatableProperty, VectorKeyframe['value']>()
  for (let i = selectedKeyframes.length - 1; i >= 0; i -= 1) {
    const ref = selectedKeyframes[i]!
    if (ref.itemId !== itemId) continue
    const proxy = getVectorPropertyProxy(ref.property)
    if (!proxy) continue
    const storedId = getStoredVectorKeyframeId(ref.keyframeId, proxy.axis)
    const kf = findStoredVectorKeyframe(itemKeyframes, proxy.property, storedId)
    if (!kf) continue
    const ids = seenIds.get(proxy.property) ?? new Set<string>()
    ids.add(storedId)
    seenIds.set(proxy.property, ids)
    if (!values.has(proxy.property)) values.set(proxy.property, kf.value)
  }
  for (const [prop, ids] of seenIds) {
    if (ids.size <= 1) values.delete(prop)
  }
  return values
}

export interface MotionPropertyPreviewParams {
  readonly itemId: string
  readonly property: AnimatableProperty
  readonly value: number
  readonly relativeFrame: number
  readonly originalKeyframesByProperty: Partial<Record<AnimatableProperty, Keyframe[]>>
  readonly selectedKeyframes: readonly KeyframeRef[]
  readonly selectedKeyframeIds: ReadonlySet<string>
  readonly scrubCreatedKeyframes: Map<AnimatableProperty, string>
  readonly activeVectorProperties: ReadonlySet<VectorAnimatableProperty>
  readonly vectorBaseTransform: ResolvedTransform | null
  readonly applyVectorAxisValue: (
    property: VectorAnimatableProperty,
    currentValue: { x: number; y: number },
    axis: 'x' | 'y',
    value: number,
  ) => { x: number; y: number }
  readonly resolveVectorValueAtFrame: (
    property: VectorAnimatableProperty,
    frame: number,
  ) => { x: number; y: number } | null
}

export function previewMotionDopesheetPropertyValue({
  itemId,
  property,
  value,
  relativeFrame,
  originalKeyframesByProperty,
  selectedKeyframes,
  selectedKeyframeIds,
  scrubCreatedKeyframes,
  activeVectorProperties,
  vectorBaseTransform,
  applyVectorAxisValue,
  resolveVectorValueAtFrame,
}: MotionPropertyPreviewParams): void {
  const keyframesStore = useKeyframesStore.getState()
  const vectorProxy = getVectorPropertyProxy(property)
  if (vectorProxy && activeVectorProperties.has(vectorProxy.property)) {
    const vectorProp = vectorProxy.property
    const axis = vectorProxy.axis
    const liveItemKeyframes = keyframesStore.keyframesByItemId[itemId]
    const lane = liveItemKeyframes?.vectorProperties?.find((c) => c.property === vectorProp)
    const selectedIds = new Set<string>()
    for (const ref of selectedKeyframes) {
      if (ref.itemId !== itemId) continue
      const proxy = getVectorPropertyProxy(ref.property)
      if (proxy?.property === vectorProp) {
        selectedIds.add(getStoredVectorKeyframeId(ref.keyframeId, proxy.axis))
      }
    }
    const selectedStored = lane?.keyframes.filter((kf) => selectedIds.has(kf.id)) ?? []
    if (selectedStored.length > 1) {
      for (const kf of selectedStored) {
        keyframesStore._updateVectorKeyframe(itemId, vectorProp, kf.id, {
          value: applyVectorAxisValue(vectorProp, kf.value, axis, value),
        })
      }
      return
    }
    const atFrame = lane?.keyframes.find((kf) => kf.frame === relativeFrame)
    if (atFrame) {
      keyframesStore._updateVectorKeyframe(itemId, vectorProp, atFrame.id, {
        value: applyVectorAxisValue(vectorProp, atFrame.value, axis, value),
      })
      return
    }
    if ((!lane || lane.keyframes.length === 0) && vectorBaseTransform) {
      const plan = buildVectorPromotionPlan({
        property: vectorProp,
        itemKeyframes: liveItemKeyframes,
        baseTransform: vectorBaseTransform,
        includeFrame: relativeFrame,
      })
      plan.vectorProperty = {
        ...plan.vectorProperty,
        keyframes: plan.vectorProperty.keyframes.map((kf) =>
          kf.frame === relativeFrame
            ? { ...kf, value: applyVectorAxisValue(vectorProp, kf.value, axis, value) }
            : kf,
        ),
      }
      keyframesStore._replaceScalarPropertiesWithVectorProperty(
        itemId,
        plan.vectorProperty,
        plan.removeScalarProperties,
      )
      return
    }
    const resolved = resolveVectorValueAtFrame(vectorProp, relativeFrame)
    if (!resolved) return
    keyframesStore._upsertVectorKeyframe(itemId, vectorProp, {
      frame: relativeFrame,
      value: applyVectorAxisValue(vectorProp, resolved, axis, value),
      easing: 'linear',
    })
    return
  }

  const propertyKeyframes = originalKeyframesByProperty[property] ?? []
  const selectedPropertyKeyframes = propertyKeyframes.filter((keyframe) =>
    selectedKeyframeIds.has(keyframe.id),
  )
  if (selectedPropertyKeyframes.length > 1) {
    for (const keyframe of selectedPropertyKeyframes) {
      keyframesStore._updateKeyframe(itemId, property, keyframe.id, { value })
    }
    return
  }

  const existing = propertyKeyframes.find((keyframe) => keyframe.frame === relativeFrame)
  const existingId = existing?.id ?? scrubCreatedKeyframes.get(property)
  if (existingId) {
    keyframesStore._updateKeyframe(itemId, property, existingId, { value })
    return
  }
  const createdId = keyframesStore._addKeyframe(itemId, property, relativeFrame, value)
  scrubCreatedKeyframes.set(property, createdId)
  useKeyframeSelectionStore.getState().selectKeyframe({ itemId, property, keyframeId: createdId })
}
