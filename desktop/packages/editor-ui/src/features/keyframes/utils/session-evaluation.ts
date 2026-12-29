import { useEffect, useMemo, useRef, useState } from 'react'
import { create } from 'zustand'
import { useShallow } from 'zustand/react/shallow'
import type {
  EditorCommand,
  EvaluatedItemAtFrame,
  EvaluatedTransformSnapshot,
} from '@editor/host-bridge'
import type { AnimatableProperty, ItemKeyframes, Keyframe } from '@/types/keyframe'
import type { ResolvedTransform } from '@/types/transform'
import { applyEasing, applyEasingConfig } from '@/shared/utils/easing'
import { getHostBridge } from '@/studio/desktop/bridge'
import { getActiveCompositionId } from '@/features/keyframes/deps/active-composition'

export interface SessionScalarEvalContext {
  readonly itemId?: string
  readonly property?: string
  readonly globalFrame?: number
  readonly compositionId?: string | null
}

const MAX_CACHE_ENTRIES = 1024
const EMPTY_ENTRIES: readonly (EvaluatedItemAtFrame | null)[] = []

interface SessionEvaluationCacheState {
  revision: number
  generation: number
  byKey: Record<string, EvaluatedItemAtFrame>
  setEvaluated: (key: string, value: EvaluatedItemAtFrame, requestedProps?: readonly string[]) => void
  setEvaluatedBatch: (
    entries: readonly { readonly key: string; readonly value: EvaluatedItemAtFrame }[],
    requestedProps?: readonly string[],
  ) => void
  bumpRevision: (revision: number) => void
  invalidate: () => void
  clear: () => void
}

function cacheKey(
  compositionId: string | null | undefined,
  itemId: string,
  frame: number,
): string {
  return `${compositionId ?? ''}\u0000${itemId}\u0000${Math.round(frame * 1000) / 1000}`
}

const evaluatedPropsByKey = new Map<string, Set<string>>()
const inFlightRequests = new Set<string>()

function resetRequestTracking(): void {
  evaluatedPropsByKey.clear()
  inFlightRequests.clear()
}

function hasEvaluatedProps(key: string, props: readonly string[] | undefined): boolean {
  const state = useSessionEvaluationStore.getState()
  if (!state.byKey[key]) return false
  if (!props || props.length === 0) return true
  const evaluated = evaluatedPropsByKey.get(key)
  if (!evaluated) return false
  return props.every((prop) => evaluated.has(prop))
}

const useSessionEvaluationStore = create<SessionEvaluationCacheState>((set) => ({
  revision: 0,
  generation: 0,
  byKey: {},
  setEvaluated: (key, value, requestedProps) =>
    set((state) => {
      const prev = state.byKey[key]
      const merged: EvaluatedItemAtFrame = prev
        ? {
            world: value.world ?? prev.world,
            local: value.local ?? prev.local,
            properties: { ...prev.properties, ...value.properties },
          }
        : value
      const next = { ...state.byKey, [key]: merged }
      const keys = Object.keys(next)
      if (keys.length > MAX_CACHE_ENTRIES) {
        const evicted = keys[0]!
        delete next[evicted]
        evaluatedPropsByKey.delete(evicted)
      }
      if (requestedProps && requestedProps.length > 0) {
        let seen = evaluatedPropsByKey.get(key)
        if (!seen) {
          seen = new Set<string>()
          evaluatedPropsByKey.set(key, seen)
        }
        for (const prop of requestedProps) {
          seen.add(prop)
        }
      }
      return { byKey: next }
    }),
  setEvaluatedBatch: (entries, requestedProps) => {
    if (entries.length === 0) return
    set((state) => {
      const next = { ...state.byKey }
      for (const { key, value } of entries) {
        const prev = next[key]
        next[key] = prev
          ? {
              world: value.world ?? prev.world,
              local: value.local ?? prev.local,
              properties: { ...prev.properties, ...value.properties },
            }
          : value
        if (requestedProps && requestedProps.length > 0) {
          let seen = evaluatedPropsByKey.get(key)
          if (!seen) {
            seen = new Set<string>()
            evaluatedPropsByKey.set(key, seen)
          }
          for (const prop of requestedProps) {
            seen.add(prop)
          }
        }
      }
      const keys = Object.keys(next)
      let excess = keys.length - MAX_CACHE_ENTRIES
      for (let i = 0; i < keys.length && excess > 0; i += 1, excess -= 1) {
        const evicted = keys[i]!
        delete next[evicted]
        evaluatedPropsByKey.delete(evicted)
      }
      return { byKey: next }
    })
  },
  bumpRevision: (revision) => {
    resetRequestTracking()
    set((state) => ({
      revision,
      generation: state.generation + 1,
      byKey: {},
    }))
  },
  invalidate: () => {
    resetRequestTracking()
    set((state) => ({
      generation: state.generation + 1,
      byKey: {},
    }))
  },
  clear: () => {
    resetRequestTracking()
    set((state) => ({
      revision: 0,
      generation: state.generation + 1,
      byKey: {},
    }))
  },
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

function requestItemEvaluation(
  session: NonNullable<ReturnType<typeof getHostBridge>>['session'],
  compositionId: string | null | undefined,
  itemId: string,
  frame: number,
  props: readonly string[] | undefined,
  propListKey: string,
  reqGeneration: number,
): void {
  if (!session?.evaluateItemAtFrame) return
  const key = cacheKey(compositionId, itemId, frame)
  if (hasEvaluatedProps(key, props)) return
  const flightKey = `${reqGeneration}\u0000${key}\u0000${propListKey}`
  if (inFlightRequests.has(flightKey)) return
  inFlightRequests.add(flightKey)
  void session
    .evaluateItemAtFrame(itemId, frame, props ? [...props] : undefined, compositionId)
    .then(
      (evaluated) => {
        inFlightRequests.delete(flightKey)
        if (!evaluated) return
        const current = useSessionEvaluationStore.getState()
        if (current.generation !== reqGeneration) return
        current.setEvaluated(key, evaluated, props)
      },
      () => {
        inFlightRequests.delete(flightKey)
      },
    )
}

export function requestItemsEvaluationBatch(
  session: NonNullable<ReturnType<typeof getHostBridge>>['session'],
  compositionId: string | null | undefined,
  itemIds: readonly string[],
  frame: number,
  props: readonly string[] | undefined,
  propListKey: string,
  reqGeneration: number,
): void {
  const missing: Array<{ itemId: string; key: string; flightKey: string }> = []
  const seenIds = new Set<string>()
  for (const itemId of itemIds) {
    if (!itemId || seenIds.has(itemId)) continue
    seenIds.add(itemId)
    const key = cacheKey(compositionId, itemId, frame)
    if (hasEvaluatedProps(key, props)) continue
    const flightKey = `${reqGeneration}\u0000${key}\u0000${propListKey}`
    if (inFlightRequests.has(flightKey)) continue
    missing.push({ itemId, key, flightKey })
  }
  if (missing.length === 0) return
  if (missing.length === 1 || !session?.evaluateItemsAtFrame) {
    for (const item of missing) {
      requestItemEvaluation(session, compositionId, item.itemId, frame, props, propListKey, reqGeneration)
    }
    return
  }
  for (const item of missing) inFlightRequests.add(item.flightKey)
  void session
    .evaluateItemsAtFrame(
      missing.map((m) => m.itemId),
      frame,
      props ? [...props] : undefined,
      compositionId,
    )
    .then(
      (evaluatedMap) => {
        for (const item of missing) inFlightRequests.delete(item.flightKey)
        if (!evaluatedMap) return
        const current = useSessionEvaluationStore.getState()
        if (current.generation !== reqGeneration) return
        const batch: Array<{ key: string; value: EvaluatedItemAtFrame }> = []
        for (const item of missing) {
          const val = evaluatedMap[item.itemId]
          if (val) batch.push({ key: item.key, value: val })
        }
        current.setEvaluatedBatch(batch, props)
      },
      () => {
        for (const item of missing) inFlightRequests.delete(item.flightKey)
      },
    )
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
  return snap ? { ...snap } : null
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
 * (which also applies links, expressions, and parenting), falling back to the eased value of the
 * stored keyframes at frames the engine has not answered for: a key added there must not leave
 * the curve.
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
      const eased = prev.easingConfig
        ? applyEasingConfig(ratio, prev.easingConfig)
        : applyEasing(ratio, prev.easing)
      return prev.value + (next.value - prev.value) * eased
    }
  }
  return baseValue
}

function createLatestEvalRunner(): {
  run: (job: () => Promise<void>) => void
  clearWaiting: () => void
} {
  let busy = false
  let waiting: (() => Promise<void>) | null = null
  const run = (job: () => Promise<void>): void => {
    if (busy) {
      waiting = job
      return
    }
    busy = true
    void job().finally(() => {
      busy = false
      const next = waiting
      waiting = null
      if (next) run(next)
    })
  }
  return {
    run,
    clearWaiting: () => {
      waiting = null
    },
  }
}

/**
 * Serializes live preview evaluation IPCs (one in flight, keeping only the newest waiting) and
 * delivers every reply that completes while the same preview drag session is active for the same
 * scope — never discarding intermediate replies just because a newer drag move arrived during IPC,
 * and never flashing a stale reply from an earlier drag after `active` flips off and back on.
 */
export function createLivePreviewEvaluator(
  onValue: (key: string, value: EvaluatedItemAtFrame) => void,
) {
  const { run, clearWaiting } = createLatestEvalRunner()
  let active = false
  let activeScope: string | null = null
  let epoch = 0

  return {
    sync(isActive: boolean, scope: string | null): void {
      if ((active && !isActive) || (activeScope !== null && activeScope !== scope)) {
        epoch += 1
        clearWaiting()
      }
      active = isActive
      activeScope = scope
    },
    enqueue(
      key: string,
      scope: string,
      evaluate: () => Promise<EvaluatedItemAtFrame | null>,
    ): void {
      const callEpoch = epoch
      run(async () => {
        if (!active || activeScope !== scope || callEpoch !== epoch) return
        const evaluated = await evaluate().catch(() => null)
        if (!evaluated) return
        if (!active || activeScope !== scope || callEpoch !== epoch) return
        onValue(key, evaluated)
      })
    },
  }
}

/**
 * Queries the Rust Session for the authoritative evaluated transforms and properties of `itemId`
 * at composition `frame`. Updates automatically when the playhead, active composition, session
 * revision, or live `preview` command changes; returns `null` when no Rust Session bridge is attached.
 */
export function useSessionEvaluatedItem(
  itemId: string | null | undefined,
  frame: number,
  properties?: readonly string[],
  preview?: EditorCommand | null,
): EvaluatedItemAtFrame | null {
  const session = getHostBridge()?.session
  const canEvaluate = Boolean(session?.evaluateItemAtFrame)
  const compositionId = getActiveCompositionId()
  const generation = useSessionEvaluationStore((s) => s.generation)
  const key = itemId ? cacheKey(compositionId, itemId, frame) : null
  const cached = useSessionEvaluationStore((s) => (key ? s.byKey[key] ?? null : null))
  const propListKey = properties ? properties.join('\u0000') : ''
  const scope = key ? `${key}\u0001${propListKey}` : null

  const [previewState, setPreviewState] = useState<{
    readonly key: string
    readonly value: EvaluatedItemAtFrame
  } | null>(null)
  const evaluatorRef = useRef<ReturnType<typeof createLivePreviewEvaluator> | null>(null)
  evaluatorRef.current ??= createLivePreviewEvaluator((replyKey, value) => {
    setPreviewState({ key: replyKey, value })
  })
  evaluatorRef.current.sync(Boolean(preview), scope)

  useEffect(() => {
    ensureSessionRevisionSubscription()
  }, [session])

  useEffect(
    () => () => {
      evaluatorRef.current?.sync(false, null)
    },
    [],
  )

  useEffect(() => {
    if (!canEvaluate || !itemId || !session?.evaluateItemAtFrame) return
    const props = propListKey ? propListKey.split('\u0000') : undefined
    requestItemEvaluation(session, compositionId, itemId, frame, props, propListKey, generation)
  }, [canEvaluate, compositionId, frame, generation, itemId, propListKey, session])

  useEffect(() => {
    if (!canEvaluate || !itemId || !key || !scope || !preview || !session?.evaluateItemAtFrame) return
    const evaluate = session.evaluateItemAtFrame
    const props = propListKey ? propListKey.split('\u0000') : undefined
    evaluatorRef.current!.enqueue(key, scope, () =>
      evaluate(itemId, frame, props, compositionId, preview),
    )
  }, [canEvaluate, compositionId, frame, itemId, key, preview, propListKey, scope, session])

  useEffect(() => {
    if (!preview && previewState && (cached !== null || previewState.key !== key)) {
      setPreviewState(null)
    }
  }, [cached, key, preview, previewState])

  if (!canEvaluate || !itemId) return null
  if (preview) {
    return previewState?.key === key ? previewState.value : cached
  }
  if (cached !== null) return cached
  return previewState?.key === key ? previewState.value : null
}

/**
 * Queries the Rust Session for the authoritative evaluated transforms and properties of multiple
 * items at composition `frame`. Subscribes only to the requested items' cache slots.
 */
export function useSessionEvaluatedItems(
  itemIds: readonly string[],
  frame: number,
  properties?: readonly string[],
): ReadonlyMap<string, EvaluatedItemAtFrame> {
  const session = getHostBridge()?.session
  const canEvaluate = Boolean(session?.evaluateItemsAtFrame || session?.evaluateItemAtFrame)
  const compositionId = getActiveCompositionId()
  const generation = useSessionEvaluationStore((s) => s.generation)
  const idsKey = itemIds.join('\u0000')
  const propListKey = properties ? properties.join('\u0000') : ''
  const entries = useSessionEvaluationStore(
    useShallow((s) => {
      if (!canEvaluate || itemIds.length === 0) return EMPTY_ENTRIES
      return itemIds.map((itemId) => s.byKey[cacheKey(compositionId, itemId, frame)] ?? null)
    }),
  )

  useEffect(() => {
    ensureSessionRevisionSubscription()
  }, [session])

  useEffect(() => {
    if (!canEvaluate || !idsKey || !session) return
    const ids = idsKey.split('\u0000')
    const props = propListKey ? propListKey.split('\u0000') : undefined
    requestItemsEvaluationBatch(session, compositionId, ids, frame, props, propListKey, generation)
  }, [canEvaluate, compositionId, frame, generation, idsKey, propListKey, session])

  return useMemo(() => {
    const out = new Map<string, EvaluatedItemAtFrame>()
    if (!canEvaluate) return out
    for (let i = 0; i < itemIds.length; i++) {
      const entry = entries[i]
      if (entry) out.set(itemIds[i]!, entry)
    }
    return out
  }, [canEvaluate, entries, itemIds])
}

/** Invalidates cached Rust Session evaluations (on session reopen, recovery, close, or context switch). */
export function invalidateSessionEvaluations(): void {
  useSessionEvaluationStore.getState().invalidate()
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

/** Test-only helper to observe cache store updates and read current generation. */
export function observeSessionEvaluationCacheForTest(listener: () => void): {
  readonly generation: number
  readonly unsubscribe: () => void
} {
  return {
    generation: useSessionEvaluationStore.getState().generation,
    unsubscribe: useSessionEvaluationStore.subscribe(listener),
  }
}

/** Clears cached session evaluations (used in unit tests). */
export function clearSessionEvaluationCache(): void {
  unsubscribeSession?.()
  unsubscribeSession = null
  subscribedSession = null
  useSessionEvaluationStore.getState().clear()
}
