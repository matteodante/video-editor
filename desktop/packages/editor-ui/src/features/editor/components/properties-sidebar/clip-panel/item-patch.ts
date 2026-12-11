import type { EditorCommand } from '@editor/host-bridge'
import type { TimelineItem } from '@/types/timeline'
import {
  useCompositionNavigationStore,
  useItemsStore,
  useSessionStore,
} from '@/features/editor/deps/timeline-store'

interface UpsertItemPatchOp {
  readonly op: 'upsert'
  readonly in: 'items'
  readonly composition?: string
  readonly value: Record<string, unknown>
}

interface ItemPatchEnvelope {
  readonly ops: readonly UpsertItemPatchOp[]
}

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
 * Builds a canonical `applyJsonPatch` payload (`{ ops: [{ op: 'upsert', in: 'items', value }] }`)
 * accepted by Rust `apply_compat_json_patch`, merging `fieldPatch` onto the full existing item
 * record from the last committed session document (or the live items store / fallback item).
 */
export function buildItemFieldPatchJson(
  itemId: string,
  fieldPatch: Readonly<Record<string, unknown>>,
  fallbackItem?: TimelineItem | null,
  explicitCompositionId?: string | null,
): string | null {
  const { compositionId, item: baseItem } = resolveLatestItemRecord(
    itemId,
    fallbackItem,
    explicitCompositionId,
  )

  if (!baseItem) return null

  const op: UpsertItemPatchOp = {
    op: 'upsert',
    in: 'items',
    ...(compositionId ? { composition: compositionId } : {}),
    value: {
      ...baseItem,
      ...fieldPatch,
      id: itemId,
    },
  }
  const envelope: ItemPatchEnvelope = { ops: [op] }
  return JSON.stringify(envelope)
}

/**
 * Builds an `applyJsonPatch` payload that atomically merges `metadata[key] = value` into the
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
  const { compositionId, item: baseItem } = resolveLatestItemRecord(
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

  const op: UpsertItemPatchOp = {
    op: 'upsert',
    in: 'items',
    ...(compositionId ? { composition: compositionId } : {}),
    value: nextValue,
  }
  const envelope: ItemPatchEnvelope = { ops: [op] }
  return JSON.stringify(envelope)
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
    const patchJson = buildItemFieldPatchJson(itemId, fieldPatch, fallbackItem, compositionId)
    if (!patchJson) return Promise.resolve(null)
    const cmd: EditorCommand = {
      op: 'applyJsonPatch',
      ...(compositionId ? { composition_id: compositionId } : {}),
      patch_json: patchJson,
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
    const patchJson = buildItemMetadataPatchJson(itemId, key, value, fallbackItem, compositionId)
    if (!patchJson) return Promise.resolve(null)
    const cmd: EditorCommand = {
      op: 'applyJsonPatch',
      ...(compositionId ? { composition_id: compositionId } : {}),
      patch_json: patchJson,
    }
    return useSessionStore.getState().dispatchCommand(cmd, meta)
  })
}
