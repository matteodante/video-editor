import type {
  TextMotionEffect,
  TextMotionEffectBase,
  TextMotionSlot,
  TextMotionSpec,
} from '@/types/text-motion'
import {
  TEXT_MOTION_IN_PRESET_IDS,
  TEXT_MOTION_LOOP_PRESET_IDS,
  TEXT_MOTION_OUT_PRESET_IDS,
} from '@/shared/typography/text-motion/text-motion-preset-ids'
import type { TimelineItem } from '@/types/timeline'
import { useItemsStore } from '../items-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import {
  getActiveSessionCompositionId,
  useSessionStore,
  type SessionTransactionHandle,
} from '../session-store'
import { serializeItemPatchesForSession, submitTyped } from './shared'
import { createLogger, createOperationId } from '@/shared/logging/logger'

function getLog() {
  return createLogger('TextMotionActions')
}

const liveEditedTextMotionBefore = new Map<string, string>()

const SLOT_PRESET_IDS: Record<TextMotionSlot, readonly string[]> = {
  in: TEXT_MOTION_IN_PRESET_IDS,
  out: TEXT_MOTION_OUT_PRESET_IDS,
  loop: TEXT_MOTION_LOOP_PRESET_IDS,
}

function effectMatchesSlot(slot: TextMotionSlot, effect: TextMotionEffect): boolean {
  return SLOT_PRESET_IDS[slot].includes(effect.presetId)
}

function withSlotEffect(
  existing: TextMotionSpec | undefined,
  slot: TextMotionSlot,
  effect: TextMotionEffect,
): TextMotionSpec {
  return { ...existing, [slot]: effect } as TextMotionSpec
}

function withoutSlotEffect(
  existing: TextMotionSpec | undefined,
  slot: TextMotionSlot,
): TextMotionSpec | undefined {
  if (!existing) return undefined
  const next: TextMotionSpec = { ...existing }
  delete next[slot]
  if (!next.in && !next.out && !next.loop) return undefined
  return next
}

export function applyTextMotionEffect(
  itemIds: string[],
  slot: TextMotionSlot,
  effect: TextMotionEffect,
): number {
  if (itemIds.length === 0) return 0
  if (!effectMatchesSlot(slot, effect)) {
    getLog().warn(`applyTextMotionEffect: preset '${effect.presetId}' is not a '${slot}' preset`)
    return 0
  }

  const event = getLog().startEvent('applyTextMotionEffect', createOperationId())
  event.merge({ requested: itemIds.length, slot, presetId: effect.presetId })

  try {
    const store = useItemsStore.getState()
    const changedItems: TimelineItem[] = []
    for (const itemId of itemIds) {
      const item = store.itemById[itemId]
      if (!item || item.type !== 'text') continue
      const nextTextMotion = withSlotEffect(item.textMotion, slot, effect)
      store._updateItem(itemId, { textMotion: nextTextMotion })
      const after = useItemsStore.getState().itemById[itemId]
      if (after) changedItems.push(after)
    }
    if (changedItems.length > 0) {
      submitTyped(
        'APPLY_TEXT_MOTION',
        {
          op: 'patchItems',
          composition_id: getActiveSessionCompositionId(),
          patches_json: serializeItemPatchesForSession(
            changedItems.map((item) => ({
              id: item.id,
              textMotion: item.type === 'text' ? (item.textMotion ?? null) : null,
            })),
          ),
          repair_transitions: false,
        },
        {
          payload: { count: itemIds.length, slot },
          optimisticApply: () => {
            useTimelineSettingsStore.getState().markDirty()
          },
        },
      )
    }
    event.success({ updated: changedItems.length })
    return changedItems.length
  } catch (error) {
    event.failure(error)
    throw error
  }
}

export function updateTextMotionLive(
  itemIds: string[],
  slot: TextMotionSlot,
  partial: Partial<TextMotionEffectBase>,
): void {
  if (itemIds.length === 0) return
  const store = useItemsStore.getState()
  for (const itemId of itemIds) {
    const item = store.itemById[itemId]
    if (!item || item.type !== 'text') continue
    const current = item.textMotion?.[slot]
    if (!current) continue
    if (!liveEditedTextMotionBefore.has(itemId)) {
      liveEditedTextMotionBefore.set(itemId, JSON.stringify(item.textMotion ?? null))
    }
    store._updateItem(itemId, {
      textMotion: withSlotEffect(item.textMotion, slot, { ...current, ...partial }),
    })
  }
}

export interface TextMotionEditHandle {
  readonly active: true
  readonly tx: SessionTransactionHandle
}

let activeTextMotionTx: SessionTransactionHandle | null = null

export function beginTextMotionEdit(): TextMotionEditHandle {
  liveEditedTextMotionBefore.clear()
  const tx = useSessionStore.getState().openTransaction('text-motion-edit')
  activeTextMotionTx = tx
  return { active: true, tx }
}

export function cancelTextMotionEdit(handle?: TextMotionEditHandle | null): void {
  liveEditedTextMotionBefore.clear()
  const tx = handle?.tx ?? activeTextMotionTx
  if (tx === activeTextMotionTx) activeTextMotionTx = null
  tx?.rollback()
}

export function commitTextMotionEdit(
  before: TextMotionEditHandle,
  meta?: { slot?: TextMotionSlot; itemIds?: string[] },
): void {
  const payload: Record<string, unknown> = {}
  if (meta?.slot) payload.slot = meta.slot
  if (meta?.itemIds && meta.itemIds.length > 0) payload.ids = meta.itemIds

  const beforeSnapshots = new Map(liveEditedTextMotionBefore)
  liveEditedTextMotionBefore.clear()
  if (before.tx === activeTextMotionTx) activeTextMotionTx = null
  const itemById = useItemsStore.getState().itemById
  const changedItems: TimelineItem[] = []
  for (const [id, prevJson] of beforeSnapshots) {
    const item = itemById[id]
    if (!item || item.type !== 'text') continue
    if (JSON.stringify(item.textMotion ?? null) !== prevJson) {
      changedItems.push(item)
    }
  }
  if (changedItems.length > 0 && before.tx.isActive()) {
    submitTyped(
      'UPDATE_TEXT_MOTION',
      {
        op: 'patchItems',
        composition_id: getActiveSessionCompositionId(),
        patches_json: serializeItemPatchesForSession(
          changedItems.map((item) => ({
            id: item.id,
            textMotion: item.type === 'text' ? (item.textMotion ?? null) : null,
          })),
        ),
        repair_transitions: false,
      },
      { payload },
    )
  }
  const { committed } = before.tx.commit({ type: 'UPDATE_TEXT_MOTION', payload })
  if (committed) {
    useTimelineSettingsStore.getState().markDirty()
  }
}

export function removeTextMotionEffect(itemIds: string[], slot: TextMotionSlot): number {
  if (itemIds.length === 0) return 0

  const store = useItemsStore.getState()
  const changedItems: TimelineItem[] = []
  for (const itemId of itemIds) {
    const item = store.itemById[itemId]
    if (!item || item.type !== 'text' || !item.textMotion?.[slot]) continue
    store._updateItem(itemId, {
      textMotion: withoutSlotEffect(item.textMotion, slot),
    })
    const after = useItemsStore.getState().itemById[itemId]
    if (after) changedItems.push(after)
  }
  if (changedItems.length > 0) {
    submitTyped(
      'REMOVE_TEXT_MOTION',
      {
        op: 'patchItems',
        composition_id: getActiveSessionCompositionId(),
        patches_json: serializeItemPatchesForSession(
          changedItems.map((item) => ({
            id: item.id,
            textMotion: item.type === 'text' ? (item.textMotion ?? null) : null,
          })),
        ),
        repair_transitions: false,
      },
      {
        payload: { count: itemIds.length, slot },
        optimisticApply: () => {
          useTimelineSettingsStore.getState().markDirty()
        },
      },
    )
  }
  return changedItems.length
}
