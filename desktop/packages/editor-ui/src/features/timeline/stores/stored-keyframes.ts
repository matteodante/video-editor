import type {
  EasingConfig,
  EasingType,
  Keyframe,
  KeyframeRef,
  VectorAnimatableProperty,
  VectorKeyframe,
} from '@/types/keyframe'
import {
  VECTOR_PROPERTY_PAIRS,
  buildEasingConfig,
  findStoredVectorKeyframe,
  getLegacyVectorKeyframeFrame,
  getStoredVectorKeyframeId,
  getVectorPropertyProxy,
} from '@/features/timeline/deps/keyframes-contract'
import { useKeyframesStore, type KeyframeUpdatePayload } from './keyframes-store'

export type StoredKeyframe =
  | { kind: 'scalar'; ref: KeyframeRef; keyframe: Keyframe }
  | {
      kind: 'vector'
      ref: KeyframeRef
      property: VectorAnimatableProperty
      axis: 'x' | 'y'
      keyframe: VectorKeyframe
    }

/**
 * The stored keys behind the keys the editor shows, each one once. Both axes of a vector row are
 * one stored key; a row drawn for plain `x` and `y` lanes stands for the key each lane has there.
 */
export function resolveStoredKeyframes(refs: readonly KeyframeRef[]): StoredKeyframe[] {
  const { keyframesByItemId } = useKeyframesStore.getState()
  const found = new Map<string, StoredKeyframe>()
  for (const ref of refs) {
    const { itemId } = ref
    const itemKeyframes = keyframesByItemId[itemId]
    if (!itemKeyframes) continue
    const lane = (property: KeyframeRef['property']) =>
      itemKeyframes.properties.find((entry) => entry.property === property)?.keyframes ?? []
    const addScalar = (property: KeyframeRef['property'], keyframe: Keyframe) =>
      found.set(`${itemId}:${property}:${keyframe.id}`, {
        kind: 'scalar',
        ref: { itemId, property, keyframeId: keyframe.id },
        keyframe,
      })

    const scalar = lane(ref.property).find((keyframe) => keyframe.id === ref.keyframeId)
    if (scalar) {
      addScalar(ref.property, scalar)
      continue
    }
    const proxy = getVectorPropertyProxy(ref.property)
    if (!proxy) continue
    const storedId = getStoredVectorKeyframeId(ref.keyframeId, proxy.axis)
    const vector = findStoredVectorKeyframe(itemKeyframes, proxy.property, storedId)
    if (vector) {
      const key = `${itemId}:${proxy.property}:${storedId}`
      if (!found.has(key)) found.set(key, { kind: 'vector', ref, ...proxy, keyframe: vector })
      continue
    }
    const frame = getLegacyVectorKeyframeFrame(proxy.property, storedId)
    const pair = VECTOR_PROPERTY_PAIRS.find((entry) => entry.property === proxy.property)
    if (frame === null || !pair) continue
    for (const property of [pair.primary, pair.secondary]) {
      const keyframe = lane(property).find((entry) => entry.frame === frame)
      if (keyframe) addScalar(property, keyframe)
    }
  }
  return [...found.values()]
}

/**
 * Applies segment easing to a stored vector keyframe and clears the segment's temporal-ease
 * handles (this key's `out` and the next key's `in`), while preserving neighboring segment
 * handles (`this.in` and `next.out`). Reads fresh state so easing multiple consecutive keys works.
 */
export function easeVectorSegment(
  itemId: string,
  property: VectorAnimatableProperty,
  keyframeId: string,
  updates: Pick<VectorKeyframe, 'easing'> & Partial<Pick<VectorKeyframe, 'easingConfig'>>,
): void {
  const store = useKeyframesStore.getState()
  const sorted = store
    .getVectorKeyframesForProperty(itemId, property)
    .toSorted((left, right) => left.frame - right.frame)
  const index = sorted.findIndex((candidate) => candidate.id === keyframeId)
  if (index < 0) return

  const keyframe = sorted[index]!
  const preservedIn = keyframe.temporalEase?.in
  store._updateVectorKeyframe(itemId, property, keyframe.id, {
    ...updates,
    temporalEase: preservedIn ? { in: preservedIn } : undefined,
  })

  const freshSorted = useKeyframesStore
    .getState()
    .getVectorKeyframesForProperty(itemId, property)
    .toSorted((left, right) => left.frame - right.frame)
  const freshIndex = freshSorted.findIndex((candidate) => candidate.id === keyframe.id)
  const nextKeyframe = freshIndex >= 0 ? freshSorted[freshIndex + 1] : undefined
  if (nextKeyframe?.temporalEase?.in) {
    const preservedOut = nextKeyframe.temporalEase.out
    useKeyframesStore
      .getState()
      ._updateVectorKeyframe(itemId, property, nextKeyframe.id, {
        temporalEase: preservedOut ? { out: preservedOut } : undefined,
      })
  }
}

/** For use inside a keyframes mutation, which makes one undo step of keys on any number of clips. */
export function easeStoredKeyframes(
  refs: readonly KeyframeRef[],
  easing: EasingType,
  easingConfig?: EasingConfig,
): number {
  const store = useKeyframesStore.getState()
  const keys = resolveStoredKeyframes(refs)
  const scalarUpdates: KeyframeUpdatePayload[] = []
  for (const key of keys) {
    const updates = {
      easing,
      easingConfig: easingConfig ?? buildEasingConfig(easing, key.keyframe.easingConfig),
    }
    if (key.kind === 'vector') {
      easeVectorSegment(key.ref.itemId, key.property, key.keyframe.id, updates)
    } else {
      scalarUpdates.push({ ...key.ref, updates })
    }
  }
  store._updateKeyframes(scalarUpdates)
  return keys.length
}

/** For use inside a keyframes mutation, as `easeStoredKeyframes`. */
export function removeStoredKeyframes(refs: readonly KeyframeRef[]): void {
  const store = useKeyframesStore.getState()
  const scalarRefs: KeyframeRef[] = []
  for (const key of resolveStoredKeyframes(refs)) {
    if (key.kind === 'scalar') scalarRefs.push(key.ref)
    else store._removeVectorKeyframe(key.ref.itemId, key.property, key.keyframe.id)
  }
  if (scalarRefs.length > 0) store._removeKeyframes(scalarRefs)
}
