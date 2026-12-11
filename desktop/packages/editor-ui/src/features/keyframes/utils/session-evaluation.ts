import { useEffect, useMemo, useState } from 'react'
import { create } from 'zustand'
import type { EvaluatedItemAtFrame, EvaluatedTransformSnapshot } from '@editor/host-bridge'
import type { AnimatableProperty, ItemKeyframes, Keyframe } from '@/types/keyframe'
import type { ResolvedTransform } from '@/types/transform'
import { getHostBridge } from '@/studio/desktop/bridge'
import { getActiveCompositionId } from '@/features/keyframes/deps/active-composition'

export interface SessionScalarEvalContext {
  readonly itemId?: string
  readonly property?: string
  readonly globalFrame?: number
  readonly compositionId?: string | null
}

interface SessionEvaluationCacheState {
  revision: number
  byKey: Record<string, EvaluatedItemAtFrame>
  setEvaluated: (key: string, value: EvaluatedItemAtFrame) => void
  bumpRevision: (revision: number) => void
  clear: () => void
}

function cacheKey(
  compositionId: string | null | undefined,
  itemId: string,
  frame: number,
): string {
  return `${compositionId ?? ''}\u0000${itemId}\u0000${Math.round(frame * 1000) / 1000}`
}

const useSessionEvaluationStore = create<SessionEvaluationCacheState>((set) => ({
  revision: 0,
  byKey: {},
  setEvaluated: (key, value) =>
    set((state) => ({
      byKey: { ...state.byKey, [key]: value },
    })),
  bumpRevision: (revision) =>
    set((state) => (state.revision === revision ? state : { revision, byKey: {} })),
  clear: () => set({ revision: 0, byKey: {} }),
}))

let subscribedSession: object | null = null
let unsubscribeSession: (() => void) | null = null

function ensureSessionRevisionSubscription(): void {
  const session = getHostBridge()?.session
  if (!session) {
    if (unsubscribeSession) {
      unsubscribeSession()
      unsubscribeSession = null
      subscribedSession = null
    }
    return
  }
  if (subscribedSession === session) return
  unsubscribeSession?.()
  subscribedSession = session
  unsubscribeSession = session.onDelta((delta) => {
    useSessionEvaluationStore.getState().bumpRevision(delta.revision)
  })
}

function toResolvedTransform(snapshot: EvaluatedTransformSnapshot): ResolvedTransform {
  return {
    x: snapshot.x,
    y: snapshot.y,
    width: snapshot.width,
    height: snapshot.height,
    anchorX: snapshot.anchorX,
    anchorY: snapshot.anchorY,
    rotation: snapshot.rotation,
    opacity: snapshot.opacity,
    cornerRadius: snapshot.cornerRadius,
  }
}

export function getPropertyKeyframes(
  itemKeyframes: ItemKeyframes | undefined,
  property: AnimatableProperty,
): Keyframe[] {
  if (!itemKeyframes) return []
  const propKeyframes = itemKeyframes.properties.find((p) => p.property === property)
  return propKeyframes?.keyframes ?? []
}

/** Reads the cached authoritative Rust Session transform for `itemId` at `frame`, if available. */
export function getCachedSessionEvaluatedTransform(
  itemId: string,
  frame: number,
  mode: 'world' | 'local' = 'world',
  compositionId: string | null | undefined = getActiveCompositionId(),
): ResolvedTransform | null {
  const entry = useSessionEvaluationStore.getState().byKey[cacheKey(compositionId, itemId, frame)]
  const snap = mode === 'world' ? entry?.world : entry?.local
  return snap ? toResolvedTransform(snap) : null
}

/** Reads a cached authoritative Rust Session scalar property value, if available. */
export function getCachedSessionEvaluatedScalar(
  itemId: string,
  property: string,
  frame: number,
  compositionId: string | null | undefined = getActiveCompositionId(),
): number | null {
  const entry = useSessionEvaluationStore.getState().byKey[cacheKey(compositionId, itemId, frame)]
  if (!entry) return null
  const propValue = entry.properties[property]
  if (typeof propValue === 'number' && Number.isFinite(propValue)) {
    return propValue
  }
  const local = entry.local
  if (local && property in local) {
    const value = local[property as keyof EvaluatedTransformSnapshot]
    if (typeof value === 'number' && Number.isFinite(value)) {
      return value
    }
  }
  return null
}

/**
 * Resolves a scalar property at `frame`: prefers the authoritative Rust Session evaluated cache
 * (which applies easing curves, links, expressions, and parenting), falling back to stored
 * keyframe endpoints (or linear endpoint blend when offline / before the first bridge response)
 * without duplicating Rust easing math in TypeScript.
 */
export function resolveKeyframedScalarValue(
  keyframes: readonly Keyframe[],
  frame: number,
  baseValue: number,
  context?: SessionScalarEvalContext,
): number {
  if (context?.itemId && context.property) {
    const cached = getCachedSessionEvaluatedScalar(
      context.itemId,
      context.property,
      context.globalFrame ?? frame,
      context.compositionId,
    )
    if (cached !== null) {
      return cached
    }
  }

  if (keyframes.length === 0) return baseValue
  const first = keyframes[0]!
  if (keyframes.length === 1 || frame <= first.frame) return first.value
  const last = keyframes[keyframes.length - 1]!
  if (frame >= last.frame) return last.value

  for (let i = 0; i < keyframes.length - 1; i++) {
    const prev = keyframes[i]!
    const next = keyframes[i + 1]!
    if (prev.frame === frame) return prev.value
    if (prev.frame <= frame && next.frame > frame) {
      const span = next.frame - prev.frame
      if (span <= 0 || prev.easing === 'hold') return prev.value
      const ratio = (frame - prev.frame) / span
      return prev.value + (next.value - prev.value) * ratio
    }
  }
  return baseValue
}

/**
 * Queries the Rust Session for the authoritative evaluated transforms and properties of `itemId`
 * at composition `frame`. Updates automatically when the playhead, active composition, or session
 * revision changes; returns `null` when no Rust Session bridge is attached.
 */
export function useSessionEvaluatedItem(
  itemId: string | null | undefined,
  frame: number,
  properties?: readonly string[],
): EvaluatedItemAtFrame | null {
  const session = getHostBridge()?.session
  const canEvaluate = Boolean(session?.evaluateItemAtFrame)
  const compositionId = getActiveCompositionId()
  const revision = useSessionEvaluationStore((s) => s.revision)
  const key = itemId ? cacheKey(compositionId, itemId, frame) : null
  const cached = useSessionEvaluationStore((s) => (key ? s.byKey[key] ?? null : null))
  const [lastForItem, setLastForItem] = useState<{
    target: string
    value: EvaluatedItemAtFrame
  } | null>(null)
  const propListKey = properties ? properties.join('\u0000') : ''
  const target = itemId ? `${compositionId ?? ''}\u0000${itemId}` : ''

  useEffect(() => {
    ensureSessionRevisionSubscription()
  }, [session])

  useEffect(() => {
    if (!canEvaluate || !itemId || !key || !session?.evaluateItemAtFrame) return
    let active = true
    const props = propListKey ? propListKey.split('\u0000') : undefined
    void session.evaluateItemAtFrame(itemId, frame, props, compositionId).then(
      (evaluated) => {
        if (!active || !evaluated) return
        useSessionEvaluationStore.getState().setEvaluated(key, evaluated)
        setLastForItem({ target, value: evaluated })
      },
      () => {},
    )
    return () => {
      active = false
    }
  }, [canEvaluate, compositionId, frame, itemId, key, propListKey, revision, session, target])

  if (!canEvaluate || !itemId) return null
  if (cached) return cached
  return lastForItem?.target === target ? lastForItem.value : null
}

/**
 * Queries the Rust Session for the authoritative evaluated transforms and properties of multiple
 * items at composition `frame`.
 */
export function useSessionEvaluatedItems(
  itemIds: readonly string[],
  frame: number,
  properties?: readonly string[],
): ReadonlyMap<string, EvaluatedItemAtFrame> {
  const session = getHostBridge()?.session
  const canEvaluate = Boolean(session?.evaluateItemAtFrame)
  const compositionId = getActiveCompositionId()
  const revision = useSessionEvaluationStore((s) => s.revision)
  const byKey = useSessionEvaluationStore((s) => s.byKey)
  const idsKey = itemIds.join('\u0000')
  const propListKey = properties ? properties.join('\u0000') : ''

  useEffect(() => {
    ensureSessionRevisionSubscription()
  }, [session])

  useEffect(() => {
    if (!canEvaluate || !idsKey || !session?.evaluateItemAtFrame) return
    let active = true
    const ids = idsKey.split('\u0000')
    const props = propListKey ? propListKey.split('\u0000') : undefined
    for (const itemId of ids) {
      const key = cacheKey(compositionId, itemId, frame)
      void session.evaluateItemAtFrame(itemId, frame, props, compositionId).then(
        (evaluated) => {
          if (!active || !evaluated) return
          useSessionEvaluationStore.getState().setEvaluated(key, evaluated)
        },
        () => {},
      )
    }
    return () => {
      active = false
    }
  }, [canEvaluate, compositionId, frame, idsKey, propListKey, revision, session])

  return useMemo(() => {
    const out = new Map<string, EvaluatedItemAtFrame>()
    if (!canEvaluate) return out
    for (const itemId of itemIds) {
      const entry = byKey[cacheKey(compositionId, itemId, frame)]
      if (entry) out.set(itemId, entry)
    }
    return out
  }, [byKey, canEvaluate, compositionId, frame, itemIds])
}

/** Test-only helper to pre-populate the authoritative Rust Session evaluation cache. */
export function seedSessionEvaluationCacheForTest(
  itemId: string,
  frame: number,
  value: EvaluatedItemAtFrame,
  compositionId: string | null = null,
): void {
  useSessionEvaluationStore.getState().setEvaluated(cacheKey(compositionId, itemId, frame), value)
}

/** Clears cached session evaluations (used in unit tests). */
export function clearSessionEvaluationCache(): void {
  unsubscribeSession?.()
  unsubscribeSession = null
  subscribedSession = null
  useSessionEvaluationStore.getState().clear()
}
