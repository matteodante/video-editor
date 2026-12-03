import {
  createContext,
  useCallback,
  useContext,
  useMemo,
  useSyncExternalStore,
} from 'react'
import {
  getDirectPropertyLinks,
  getPropertyExpressions,
  type ItemKeyframes,
} from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import type { TransformProperties } from '@/types/transform'

interface LiveItemTransformState {
  itemById: Record<string, TimelineItem>
}

export interface LiveItemTransformSource {
  getState: () => LiveItemTransformState
  subscribe: (listener: () => void) => () => void
}

export const LiveItemTransformContext = createContext<LiveItemTransformSource | null>(null)
const subscribeToNothing = () => () => undefined

const transformObjectIds = new WeakMap<object, number>()
let nextTransformObjectId = 1

function getTransformObjectId(transform: TransformProperties | undefined): number {
  if (!transform || typeof transform !== 'object') return 0
  const existing = transformObjectIds.get(transform)
  if (existing !== undefined) return existing
  const next = nextTransformObjectId
  nextTransformObjectId += 1
  transformObjectIds.set(transform, next)
  return next
}

function getItemTransform(item: TimelineItem | undefined): TransformProperties | undefined {
  return item && 'transform' in item ? item.transform : undefined
}

type GetItem = (itemId: string) => TimelineItem | undefined
export type GetItemKeyframes = (itemId: string) => ItemKeyframes | undefined
const getNoItemKeyframes: GetItemKeyframes = () => undefined

export interface ItemTransformDependencyPlan {
  sourceItemIds: ReadonlySet<string>
  linearTranslateSourceItemIds: ReadonlySet<string>
  hasExpressionDependencies: boolean
}

function getEnabledPositionLink(itemId: string, getKeyframes: GetItemKeyframes) {
  return getDirectPropertyLinks(getKeyframes(itemId)).find(
    (link) =>
      link.enabled &&
      link.timeOffsetFrames === 0 &&
      link.targetProperty === 'position' &&
      link.sourceProperty === 'position',
  )
}

export function buildItemTransformDependencyPlan(
  item: TimelineItem,
  getItem: GetItem,
  getKeyframes: GetItemKeyframes,
): ItemTransformDependencyPlan {
  const sourceItemIds = new Set<string>()
  const pending: TimelineItem[] = [item]
  const inspected = new Set<string>()
  let hasExpressionDependencies = false

  while (pending.length > 0) {
    const candidate = pending.pop()!
    if (inspected.has(candidate.id)) continue
    inspected.add(candidate.id)

    const keyframes = getKeyframes(candidate.id)
    if (getPropertyExpressions(keyframes).some((expression) => expression.enabled)) {
      hasExpressionDependencies = true
    }

    const dependencyIds = [
      candidate.transformParent?.parentItemId,
      ...getDirectPropertyLinks(keyframes)
        .filter((link) => link.enabled)
        .map((link) => link.sourceItemId),
    ]
    for (const dependencyId of dependencyIds) {
      if (!dependencyId || dependencyId === item.id) continue
      sourceItemIds.add(dependencyId)
      const dependency = getItem(dependencyId)
      if (dependency) pending.push(dependency)
    }
  }

  const linearTranslateSourceItemIds = new Set<string>()

  let parentId = item.transformParent?.parentItemId
  const visitedParents = new Set<string>()
  while (parentId && !visitedParents.has(parentId)) {
    visitedParents.add(parentId)
    linearTranslateSourceItemIds.add(parentId)
    parentId = getItem(parentId)?.transformParent?.parentItemId
  }

  const targetParentBasis = item.transformParent?.parentItemId
  let linkedTarget = item
  const visitedPositionLinks = new Set<string>()
  while (!visitedPositionLinks.has(linkedTarget.id)) {
    visitedPositionLinks.add(linkedTarget.id)
    const link = getEnabledPositionLink(linkedTarget.id, getKeyframes)
    if (!link) break
    const source = getItem(link.sourceItemId)
    if (!source || source.transformParent?.parentItemId !== targetParentBasis) break
    linearTranslateSourceItemIds.add(source.id)
    linkedTarget = source
  }

  if (hasExpressionDependencies) {
    linearTranslateSourceItemIds.clear()
  }

  return {
    sourceItemIds,
    linearTranslateSourceItemIds,
    hasExpressionDependencies,
  }
}

export function useLiveItemTransform<TItem extends TimelineItem>(fallback: TItem): TItem {
  const source = useContext(LiveItemTransformContext)
  const fallbackTransform = getItemTransform(fallback)
  const subscribe = source?.subscribe ?? subscribeToNothing
  const getSnapshot = useCallback(
    () => getItemTransform(source?.getState().itemById[fallback.id]) ?? fallbackTransform,
    [fallback.id, fallbackTransform, source],
  )
  const liveTransform = useSyncExternalStore(subscribe, getSnapshot, getSnapshot)

  return useMemo(() => {
    if (
      !liveTransform ||
      !('transform' in fallback) ||
      Object.is(liveTransform, fallback.transform)
    ) {
      return fallback
    }
    return { ...fallback, transform: liveTransform } as TItem
  }, [fallback, liveTransform])
}

function canRetainContentTransform(
  previous: TransformProperties | undefined,
  next: TransformProperties | undefined,
): boolean {
  if (Object.is(previous, next)) return true
  if (!previous || !next) return false

  const previousRecord = previous as Record<string, unknown>
  const nextRecord = next as Record<string, unknown>
  const previousKeys = Object.keys(previousRecord)
  const nextKeys = Object.keys(nextRecord)
  if (previousKeys.length !== nextKeys.length) return false

  for (const key of previousKeys) {
    if (!(key in nextRecord)) return false
    if (key !== 'x' && key !== 'y' && !Object.is(previousRecord[key], nextRecord[key])) {
      return false
    }
  }

  return true
}

function createContentTransformBridge({
  source,
  itemId,
  fallbackTransform,
}: {
  source: LiveItemTransformSource | null
  itemId: string
  fallbackTransform: TransformProperties | undefined
}): {
  subscribe: (listener: () => void) => () => void
  getSnapshot: () => TransformProperties | undefined
} {
  const readTransform = () =>
    getItemTransform(source?.getState().itemById[itemId]) ?? fallbackTransform
  let observedTransform = readTransform()
  let renderedTransform = observedTransform
  const listeners = new Set<() => void>()
  let unsubscribeSource: (() => void) | null = null

  const handleSourceChange = () => {
    const nextTransform = readTransform()
    if (Object.is(observedTransform, nextTransform)) return

    const previousTransform = observedTransform
    observedTransform = nextTransform
    if (canRetainContentTransform(previousTransform, nextTransform)) return

    renderedTransform = nextTransform
    for (const listener of listeners) listener()
  }

  return {
    getSnapshot: () => renderedTransform,
    subscribe: (listener) => {
      listeners.add(listener)
      if (listeners.size === 1 && source) {
        unsubscribeSource = source.subscribe(handleSourceChange)
        handleSourceChange()
      }
      return () => {
        listeners.delete(listener)
        if (listeners.size > 0) return
        unsubscribeSource?.()
        unsubscribeSource = null
      }
    },
  }
}

export function useLiveItemContentTransform<TItem extends TimelineItem>(fallback: TItem): TItem {
  const source = useContext(LiveItemTransformContext)
  const fallbackTransform = getItemTransform(fallback)
  const bridge = useMemo(
    () =>
      createContentTransformBridge({
        source,
        itemId: fallback.id,
        fallbackTransform,
      }),
    [fallback.id, fallbackTransform, source],
  )
  const contentTransform = useSyncExternalStore(
    bridge.subscribe,
    bridge.getSnapshot,
    bridge.getSnapshot,
  )

  return useMemo(() => {
    if (
      !contentTransform ||
      !('transform' in fallback) ||
      Object.is(contentTransform, fallback.transform)
    ) {
      return fallback
    }
    return { ...fallback, transform: contentTransform } as TItem
  }, [contentTransform, fallback])
}

export function useLiveTimelineItemResolver(): (itemId: string) => TimelineItem | undefined {
  const source = useContext(LiveItemTransformContext)
  return useCallback((itemId: string) => source?.getState().itemById[itemId], [source])
}

function collectTransformDependencySignature(
  source: LiveItemTransformSource | null,
  fallbackItems: readonly TimelineItem[],
  getKeyframes: GetItemKeyframes,
): string {
  if (!source) return ''
  const itemById = source.getState().itemById
  const getItem = (itemId: string) => itemById[itemId]
  const dependencyIds = new Set<string>()
  let hasExpressionDependencies = false

  for (const fallbackItem of fallbackItems) {
    const plan = buildItemTransformDependencyPlan(fallbackItem, getItem, getKeyframes)
    for (const dependencyId of plan.sourceItemIds) {
      dependencyIds.add(dependencyId)
    }
    hasExpressionDependencies ||= plan.hasExpressionDependencies
  }

  if (hasExpressionDependencies) {
    for (const itemId of Object.keys(itemById)) dependencyIds.add(itemId)
  }

  return [...dependencyIds]
    .sort()
    .map(
      (itemId) =>
        `${itemId}:${getTransformObjectId(getItemTransform(itemById[itemId]))}`,
    )
    .join('|')
}

export function useLiveTransformDependencySignature(
  item: TimelineItem,
  getKeyframes?: GetItemKeyframes,
): string {
  const source = useContext(LiveItemTransformContext)
  const subscribe = source?.subscribe ?? subscribeToNothing
  const resolvedGetKeyframes = getKeyframes ?? getNoItemKeyframes
  const getSnapshot = useCallback(
    () =>
      collectTransformDependencySignature(source, [item], resolvedGetKeyframes),
    [item, resolvedGetKeyframes, source],
  )
  return useSyncExternalStore(subscribe, getSnapshot, getSnapshot)
}

export function useLiveTransformDependencySignatureForItems(
  items: readonly TimelineItem[],
  getKeyframes?: GetItemKeyframes,
): string {
  const source = useContext(LiveItemTransformContext)
  const subscribe = source?.subscribe ?? subscribeToNothing
  const resolvedGetKeyframes = getKeyframes ?? getNoItemKeyframes
  const getSnapshot = useCallback(
    () =>
      collectTransformDependencySignature(source, items, resolvedGetKeyframes),
    [items, resolvedGetKeyframes, source],
  )
  return useSyncExternalStore(subscribe, getSnapshot, getSnapshot)
}
