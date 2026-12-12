import type { EditorCommand } from '@editor/host-bridge'
import type { ItemEffect, VisualEffect } from '@/types/effects'
import type { TimelineItem } from '@/types/timeline'
import { useItemsStore } from '../items-store'
import { getActiveSessionCompositionId } from '../session-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { submitTyped } from './shared'
import { emitUiSound } from '@/shared/ui/ui-sound'

function submitSetItemEffectsMutation(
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

  const compositionId = getActiveSessionCompositionId()
  const commands: EditorCommand[] = changedItems.map((item) => ({
    op: 'setItemEffects',
    composition_id: compositionId,
    item_id: item.id,
    effects_json: JSON.stringify(item.effects ?? []),
  }))

  submitTyped(type, commands, {
    payload,
    optimisticApply: () => {
      useTimelineSettingsStore.getState().markDirty()
    },
  })
}

export function addEffect(itemId: string, effect: VisualEffect): void {
  submitSetItemEffectsMutation(
    'ADD_EFFECT',
    [itemId],
    () => useItemsStore.getState()._addEffect(itemId, effect),
    { itemId, effectType: effect.type },
  )
}

export function addEffects(updates: Array<{ itemId: string; effects: VisualEffect[] }>): void {
  submitSetItemEffectsMutation(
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
  submitSetItemEffectsMutation(
    'UPDATE_EFFECT',
    [itemId],
    () => useItemsStore.getState()._updateEffect(itemId, effectId, updates),
    { itemId, effectId },
  )
}

export function removeEffect(itemId: string, effectId: string): void {
  const item = useItemsStore.getState().itemById[itemId]
  if (!item || item.type === 'audio') return
  if (!item.effects?.some((effect) => effect.id === effectId)) return

  useItemsStore.getState()._removeEffect(itemId, effectId)
  submitTyped(
    'REMOVE_EFFECT',
    {
      op: 'removeEffect',
      composition_id: getActiveSessionCompositionId(),
      item_id: itemId,
      effect_id: effectId,
    },
    {
      payload: { itemId, effectId },
      optimisticApply: () => {
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
}

export function setItemEffects(updates: Array<{ itemId: string; effects: ItemEffect[] }>): void {
  submitSetItemEffectsMutation(
    'SET_ITEM_EFFECTS',
    updates.map((u) => u.itemId),
    () => useItemsStore.getState()._setItemEffects(updates),
    { count: updates.length },
  )
}

export function toggleEffect(itemId: string, effectId: string): void {
  const item = useItemsStore.getState().itemById[itemId]
  const existing = item?.effects?.find((effect) => effect.id === effectId)
  if (!item || item.type === 'audio' || !existing) {
    emitUiSound('toggleOn')
    return
  }
  const wasEnabled = existing.enabled
  const nextEnabled = !wasEnabled
  useItemsStore.getState()._toggleEffect(itemId, effectId)
  submitTyped(
    'TOGGLE_EFFECT',
    {
      op: 'setEffectEnabled',
      composition_id: getActiveSessionCompositionId(),
      item_id: itemId,
      effect_id: effectId,
      enabled: nextEnabled,
    },
    {
      payload: { itemId, effectId },
      optimisticApply: () => {
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
  emitUiSound(wasEnabled ? 'toggleOff' : 'toggleOn')
}
