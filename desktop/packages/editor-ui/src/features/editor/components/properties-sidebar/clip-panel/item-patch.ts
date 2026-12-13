import type { EditorCommand } from '@editor/host-bridge'
import type { TimelineItem } from '@/types/timeline'
import {
  serializeItemPatchesForSession,
  useCompositionNavigationStore,
  useItemsStore,
  useSessionStore,
} from '@/features/editor/deps/timeline-store'

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
}

export function findItemRecordInDoc(
  itemId: string,
  compositionId: string | null,
): Record<string, unknown> | null {
  const doc = useSessionStore.getState().lastCommittedDoc
  if (!doc) return null
  const scopeItems = compositionId
    ? doc.timeline.compositions?.find((comp) => comp.id === compositionId)?.items
    : doc.timeline.items
  if (!Array.isArray(scopeItems)) return null
  for (const entry of scopeItems) {
    if (isPlainRecord(entry) && entry.id === itemId) {
      return entry
    }
  }
  return null
}

export function resolveLatestItemRecord(
  itemId: string,
  fallbackItem?: TimelineItem | null,
  explicitCompositionId?: string | null,
): { compositionId: string | null; item: Record<string, unknown> | null } {
  const compositionId =
    explicitCompositionId !== undefined
      ? explicitCompositionId
      : useCompositionNavigationStore.getState().activeCompositionId
  const docItem = findItemRecordInDoc(itemId, compositionId)
  const storeItem = useItemsStore.getState().items.find((item) => item.id === itemId) ?? null
  const item =
    docItem ??
    (storeItem ? (storeItem as unknown as Record<string, unknown>) : null) ??
    (fallbackItem ? (fallbackItem as unknown as Record<string, unknown>) : null)
  return { compositionId, item }
}

export function readItemMetadataRecord(
  itemId: string,
  fallbackItem?: TimelineItem | null,
  explicitCompositionId?: string | null,
): Record<string, unknown> {
  const { item } = resolveLatestItemRecord(itemId, fallbackItem, explicitCompositionId)
  if (!item) return {}
  return isPlainRecord(item.metadata) ? item.metadata : {}
}

export function readItemFieldFromDoc(
  itemId: string,
  fieldKey: string,
  fallbackItem?: TimelineItem | null,
  explicitCompositionId?: string | null,
): unknown {
  const { item } = resolveLatestItemRecord(itemId, fallbackItem, explicitCompositionId)
  if (!item) return undefined
  return item[fieldKey]
}

/**
 * Builds a canonical `upsertItems` payload (`[nextItem]`) merging `fieldPatch` onto the full
 * existing item record from the last committed session document (or live store / fallback).
 */
export function buildItemFieldPatchJson(
  itemId: string,
  fieldPatch: Readonly<Record<string, unknown>>,
  fallbackItem?: TimelineItem | null,
  explicitCompositionId?: string | null,
): string | null {
  const { item: baseItem } = resolveLatestItemRecord(
    itemId,
    fallbackItem,
    explicitCompositionId,
  )

  if (!baseItem) return null

  return JSON.stringify([
    {
      ...baseItem,
      ...fieldPatch,
      id: itemId,
    },
  ])
}

/**
 * Builds an `upsertItems` payload that atomically merges `metadata[key] = value` into the
 * item's existing `metadata` map (deleting `key` when `value` is `null` or `undefined`) without
 * clobbering sibling keys such as `multicam`, `shapeModifiers`, or `particleSystem`.
 */
export function buildItemMetadataPatchJson(
  itemId: string,
  key: string,
  value: unknown,
  fallbackItem?: TimelineItem | null,
  explicitCompositionId?: string | null,
): string | null {
  const { item: baseItem } = resolveLatestItemRecord(
    itemId,
    fallbackItem,
    explicitCompositionId,
  )
  if (!baseItem) return null

  const existingMeta = isPlainRecord(baseItem.metadata) ? baseItem.metadata : {}
  const nextMeta: Record<string, unknown> = { ...existingMeta }
  if (value === null || value === undefined) {
    delete nextMeta[key]
  } else {
    nextMeta[key] = value
  }

  const nextValue: Record<string, unknown> = {
    ...baseItem,
    id: itemId,
  }
  if (Object.keys(nextMeta).length > 0) {
    nextValue.metadata = nextMeta
  } else {
    delete nextValue.metadata
  }

  return JSON.stringify([nextValue])
}

let itemPatchChain: Promise<unknown> = Promise.resolve()

function enqueueSerializedItemPatch<T>(task: () => Promise<T>): Promise<T> {
  const run = async (): Promise<T> => {
    const sessionStore = useSessionStore.getState()
    if (typeof sessionStore.flush === 'function') {
      await sessionStore.flush()
    }
    return task()
  }
  const next = itemPatchChain.then(run, run)
  itemPatchChain = next.then(
    () => undefined,
    () => undefined,
  )
  return next
}

export function dispatchItemFieldPatch(
  itemId: string,
  fieldPatch: Readonly<Record<string, unknown>>,
  meta: { type: string; payload?: Record<string, unknown> },
  fallbackItem?: TimelineItem | null,
): Promise<unknown> {
  const compositionId = useCompositionNavigationStore.getState().activeCompositionId
  return enqueueSerializedItemPatch(() => {
    const { item: baseItem } = resolveLatestItemRecord(itemId, fallbackItem, compositionId)
    if (!baseItem) return Promise.resolve(null)
    const cmd: EditorCommand = {
      op: 'patchItems',
      ...(compositionId ? { composition_id: compositionId } : {}),
      patches_json: serializeItemPatchesForSession([{ ...fieldPatch, id: itemId }]),
      repair_transitions: false,
    }
    return useSessionStore.getState().dispatchCommand(cmd, meta)
  })
}

export function dispatchItemMetadataPatch(
  itemId: string,
  key: string,
  value: unknown,
  meta: { type: string; payload?: Record<string, unknown> },
  fallbackItem?: TimelineItem | null,
): Promise<unknown> {
  const compositionId = useCompositionNavigationStore.getState().activeCompositionId
  return enqueueSerializedItemPatch(() => {
    const { item: baseItem } = resolveLatestItemRecord(itemId, fallbackItem, compositionId)
    if (!baseItem) return Promise.resolve(null)
    const cmd: EditorCommand = {
      op: 'patchItems',
      ...(compositionId ? { composition_id: compositionId } : {}),
      patches_json: serializeItemPatchesForSession([
        {
          id: itemId,
          metadataPatch: { [key]: value ?? null },
        },
      ]),
      repair_transitions: false,
    }
    return useSessionStore.getState().dispatchCommand(cmd, meta)
  })
}
