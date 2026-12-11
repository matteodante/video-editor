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

function findItemInDoc(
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
    if (entry && typeof entry === 'object' && (entry as { id?: unknown }).id === itemId) {
      return entry as Record<string, unknown>
    }
  }
  return null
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
  const compositionId =
    explicitCompositionId !== undefined
      ? explicitCompositionId
      : useCompositionNavigationStore.getState().activeCompositionId
  const docItem = findItemInDoc(itemId, compositionId)
  const storeItem = useItemsStore.getState().items.find((item) => item.id === itemId) ?? null
  const baseItem =
    docItem ??
    (storeItem ? (storeItem as unknown as Record<string, unknown>) : null) ??
    (fallbackItem ? (fallbackItem as unknown as Record<string, unknown>) : null)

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

export function dispatchItemFieldPatch(
  itemId: string,
  fieldPatch: Readonly<Record<string, unknown>>,
  meta: { type: string; payload?: Record<string, unknown> },
  fallbackItem?: TimelineItem | null,
): Promise<unknown> {
  const compositionId = useCompositionNavigationStore.getState().activeCompositionId
  const patchJson = buildItemFieldPatchJson(itemId, fieldPatch, fallbackItem, compositionId)
  if (!patchJson) return Promise.resolve(null)
  const cmd: EditorCommand = {
    op: 'applyJsonPatch',
    ...(compositionId ? { composition_id: compositionId } : {}),
    patch_json: patchJson,
  }
  return useSessionStore.getState().dispatchCommand(cmd, meta)
}
