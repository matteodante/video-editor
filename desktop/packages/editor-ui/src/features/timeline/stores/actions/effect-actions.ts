import type { ItemEffect, VisualEffect } from '@/types/effects'
import type { TimelineItem } from '@/types/timeline'
import { useItemsStore } from '../items-store'
import { getActiveSessionCompositionId } from '../session-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { serializeItemsForSession, submitTyped } from './shared'
import { emitUiSound } from '@/shared/ui/ui-sound'

function submitEffectItemsMutation(
  type: string,
  itemIds: readonly string[],
  mutate: () => void,
  payload?: Record<string, unknown>,
): void {
  const uniqueIds = Array.from(new Set(itemIds))
  const beforeById = useItemsStore.getState().itemById
  const targetsExist = uniqueIds.some((id) => {
    const item = beforeById[id]
    return item !== undefined && item.type !== 'audio'
  })
  if (!targetsExist) return

  mutate()
  const afterById = useItemsStore.getState().itemById
  const changedItems: TimelineItem[] = []
  for (const id of uniqueIds) {
    const after = afterById[id]
    if (after && after !== beforeById[id]) {
      changedItems.push(after)
    }
  }
  if (changedItems.length === 0) return

  submitTyped(
    type,
    {
      op: 'upsertItems',
      composition_id: getActiveSessionCompositionId(),
      items_json: serializeItemsForSession(changedItems),
      repair_transitions: false,
    },
    {
      payload,
      optimisticApply: () => {
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

export function addEffect(itemId: string, effect: VisualEffect): void {
  submitEffectItemsMutation(
    'ADD_EFFECT',
    [itemId],
    () => useItemsStore.getState()._addEffect(itemId, effect),
    { itemId, effectType: effect.type },
  )
}

export function addEffects(updates: Array<{ itemId: string; effects: VisualEffect[] }>): void {
  submitEffectItemsMutation(
    'ADD_EFFECTS',
    updates.map((u) => u.itemId),
    () => useItemsStore.getState()._addEffects(updates),
    { count: updates.length },
  )
}

export function updateEffect(
  itemId: string,
  effectId: string,
  updates: Partial<{ effect: VisualEffect; enabled: boolean }>,
): void {
  submitEffectItemsMutation(
    'UPDATE_EFFECT',
    [itemId],
    () => useItemsStore.getState()._updateEffect(itemId, effectId, updates),
    { itemId, effectId },
  )
}

export function removeEffect(itemId: string, effectId: string): void {
  submitEffectItemsMutation(
    'REMOVE_EFFECT',
    [itemId],
    () => useItemsStore.getState()._removeEffect(itemId, effectId),
    { itemId, effectId },
  )
}

export function setItemEffects(updates: Array<{ itemId: string; effects: ItemEffect[] }>): void {
  submitEffectItemsMutation(
    'SET_ITEM_EFFECTS',
    updates.map((u) => u.itemId),
    () => useItemsStore.getState()._setItemEffects(updates),
    { count: updates.length },
  )
}

export function toggleEffect(itemId: string, effectId: string): void {
  const wasEnabled = useItemsStore
    .getState()
    .items.find((item) => item.id === itemId)
    ?.effects?.find((effect) => effect.id === effectId)?.enabled
  submitEffectItemsMutation(
    'TOGGLE_EFFECT',
    [itemId],
    () => useItemsStore.getState()._toggleEffect(itemId, effectId),
    { itemId, effectId },
  )
  emitUiSound(wasEnabled ? 'toggleOff' : 'toggleOn')
}
