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
import { useItemsStore } from '../items-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { useSessionStore } from '../session-store'
import { execute } from './shared'
import { createLogger, createOperationId } from '@/shared/logging/logger'

function getLog() {
  return createLogger('TextMotionActions')
}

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
    const updated = execute(
      'APPLY_TEXT_MOTION',
      () => {
        const store = useItemsStore.getState()
        let count = 0
        for (const itemId of itemIds) {
          const item = store.itemById[itemId]
          if (!item || item.type !== 'text') continue
          store._updateItem(itemId, {
            textMotion: withSlotEffect(item.textMotion, slot, effect),
          })
          count += 1
        }
        if (count > 0) {
          useTimelineSettingsStore.getState().markDirty()
        }
        return count
      },
      { count: itemIds.length, slot },
    )
    event.success({ updated })
    return updated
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
    store._updateItem(itemId, {
      textMotion: withSlotEffect(item.textMotion, slot, { ...current, ...partial }),
    })
  }
}

export function beginTextMotionEdit(): { active: true } {
  useSessionStore.getState().beginTransaction()
  return { active: true }
}

export function cancelTextMotionEdit(): void {
  useSessionStore.getState().rollbackTransaction()
}

export function commitTextMotionEdit(
  _before: { active: true },
  meta?: { slot?: TextMotionSlot; itemIds?: string[] },
): void {
  const payload: Record<string, unknown> = {}
  if (meta?.slot) payload.slot = meta.slot
  if (meta?.itemIds && meta.itemIds.length > 0) payload.ids = meta.itemIds
  useSessionStore.getState().commitTransaction({ type: 'UPDATE_TEXT_MOTION', payload })
  useTimelineSettingsStore.getState().markDirty()
}

export function removeTextMotionEffect(itemIds: string[], slot: TextMotionSlot): number {
  if (itemIds.length === 0) return 0

  return execute(
    'REMOVE_TEXT_MOTION',
    () => {
      const store = useItemsStore.getState()
      let updated = 0
      for (const itemId of itemIds) {
        const item = store.itemById[itemId]
        if (!item || item.type !== 'text' || !item.textMotion?.[slot]) continue
        store._updateItem(itemId, {
          textMotion: withoutSlotEffect(item.textMotion, slot),
        })
        updated += 1
      }
      if (updated > 0) {
        useTimelineSettingsStore.getState().markDirty()
      }
      return updated
    },
    { count: itemIds.length, slot },
  )
}
