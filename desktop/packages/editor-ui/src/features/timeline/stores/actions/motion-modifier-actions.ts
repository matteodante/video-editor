import type { EditorCommand } from '@editor/host-bridge'
import type {
  MotionAnimationLayer,
  MotionModifier,
  MotionModifierType,
} from '@/types/motion'
import type { AnimatableProperty } from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import { useItemsStore } from '../items-store'
import { useKeyframesStore, type KeyframeAddPayload } from '../keyframes-store'
import { useTimelineSettingsStore } from '../timeline-settings-store'
import { getActiveSessionCompositionId, useSessionStore } from '../session-store'
import {
  buildSetItemKeyframesCommands,
  canAddKeyframeAtFrame,
  serializeItemsForSession,
  submitTyped,
} from './shared'
import { createLogger, createOperationId } from '@/shared/logging/logger'

function getLog() {
  return createLogger('MotionModifierActions')
}

const liveEditedMotionModifierBefore = new Map<string, string>()

export interface MotionModifierAssignment {
  itemId: string
  modifier: MotionModifier
}

export interface MotionLayerAssignment {
  itemId: string
  layer: MotionAnimationLayer
}

function submitUpsertedItems(
  type: string,
  itemIds: Iterable<string>,
  payload?: Record<string, unknown>,
): number {
  const itemById = useItemsStore.getState().itemById
  const changed: TimelineItem[] = []
  for (const id of new Set(itemIds)) {
    const item = itemById[id]
    if (item) changed.push(item)
  }
  if (changed.length === 0) return 0
  submitTyped(
    type,
    {
      op: 'upsertItems',
      composition_id: getActiveSessionCompositionId(),
      items_json: serializeItemsForSession(changed),
      repair_transitions: false,
    },
    {
      payload,
      optimisticApply: () => {
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
  return changed.length
}

export function applyMotionLayersToItems(assignments: MotionLayerAssignment[]): number {
  if (assignments.length === 0) return 0
  const store = useItemsStore.getState()
  const changedIds: string[] = []
  for (const { itemId, layer } of assignments) {
    const item = store.itemById[itemId]
    if (!item) continue
    store._updateItem(itemId, { motionLayers: [...(item.motionLayers ?? []), layer] })
    changedIds.push(itemId)
  }
  if (changedIds.length === 0) return 0
  submitUpsertedItems('APPLY_MOTION_LAYERS', changedIds, { count: assignments.length })
  return changedIds.length
}

export function removeMotionLayerFromItems(itemIds: string[], layerId: string): number {
  if (itemIds.length === 0) return 0
  const store = useItemsStore.getState()
  const changedIds: string[] = []
  for (const itemId of itemIds) {
    const item = store.itemById[itemId]
    if (!item?.motionLayers?.some((layer) => layer.id === layerId)) continue
    store._updateItem(itemId, {
      motionLayers: item.motionLayers.filter((layer) => layer.id !== layerId),
    })
    changedIds.push(itemId)
  }
  if (changedIds.length === 0) return 0
  submitUpsertedItems('REMOVE_MOTION_LAYER', changedIds, { ids: itemIds, layerId })
  return changedIds.length
}

function withModifier(
  existing: MotionModifier[] | undefined,
  modifier: MotionModifier,
): MotionModifier[] {
  const kept = (existing ?? []).filter((entry) => entry.type !== modifier.type)
  return [...kept, modifier]
}

export function applyMotionModifierToItems(assignments: MotionModifierAssignment[]): number {
  if (assignments.length === 0) return 0

  const event = getLog().startEvent('applyMotionModifiers', createOperationId())
  event.merge({
    requested: assignments.length,
    modifierTypes: [...new Set(assignments.map((a) => a.modifier.type))],
  })

  try {
    const store = useItemsStore.getState()
    const changedIds: string[] = []
    for (const { itemId, modifier } of assignments) {
      const item = store.itemById[itemId]
      if (!item) continue
      store._updateItem(itemId, {
        motionModifiers: withModifier(item.motionModifiers, modifier),
      })
      changedIds.push(itemId)
    }
    if (changedIds.length > 0) {
      submitUpsertedItems('APPLY_MOTION_MODIFIERS', changedIds, { count: assignments.length })
    }
    event.success({ updated: changedIds.length })
    return changedIds.length
  } catch (error) {
    event.failure(error)
    throw error
  }
}

export function updateMotionModifiersLive(assignments: MotionModifierAssignment[]): void {
  if (assignments.length === 0) return
  const store = useItemsStore.getState()
  for (const { itemId, modifier } of assignments) {
    const item = store.itemById[itemId]
    if (!item) continue
    if (!liveEditedMotionModifierBefore.has(itemId)) {
      liveEditedMotionModifierBefore.set(itemId, serializeItemsForSession([item]))
    }
    store._updateItem(itemId, {
      motionModifiers: withModifier(item.motionModifiers, modifier),
    })
  }
}

export function beginMotionModifierEdit(): { active: true } {
  liveEditedMotionModifierBefore.clear()
  useSessionStore.getState().beginTransaction()
  return { active: true }
}

export function commitMotionModifierEdit(
  _before: { active: true },
  meta?: { type?: MotionModifierType; itemIds?: string[] },
): void {
  const payload: Record<string, unknown> = {}
  if (meta?.type) payload.modifierType = meta.type
  if (meta?.itemIds && meta.itemIds.length > 0) payload.ids = meta.itemIds

  const beforeSnapshots = new Map(liveEditedMotionModifierBefore)
  liveEditedMotionModifierBefore.clear()
  const itemById = useItemsStore.getState().itemById
  const changedIds: string[] = []
  for (const [id, prevJson] of beforeSnapshots) {
    const item = itemById[id]
    if (!item) continue
    if (serializeItemsForSession([item]) !== prevJson) {
      changedIds.push(id)
    }
  }
  if (changedIds.length > 0) {
    submitUpsertedItems('UPDATE_MOTION_MODIFIERS', changedIds, payload)
  }
  const { committed } = useSessionStore
    .getState()
    .commitTransaction({ type: 'UPDATE_MOTION_MODIFIERS', payload })
  if (committed) {
    useTimelineSettingsStore.getState().markDirty()
  }
}

export interface BakeMotionPlanEntry {
  itemId: string
  keyframes: KeyframeAddPayload[]
  clearProperties: AnimatableProperty[]
  clearMotionModifiers: boolean
  clearMotionLayers: boolean
  clearAudioPulseEffectIds: string[]
}

export function bakeMotionToKeyframes(plan: BakeMotionPlanEntry[]): number {
  if (plan.length === 0) return 0

  const event = getLog().startEvent('bakeMotionToKeyframes', createOperationId())
  event.merge({
    plannedItems: plan.length,
    plannedKeyframes: plan.reduce((sum, entry) => sum + entry.keyframes.length, 0),
    clearedProperties: plan.reduce((sum, entry) => sum + entry.clearProperties.length, 0),
  })

  try {
    let addedKeyframes = 0
    let blockedKeyframes = 0
    const itemsStore = useItemsStore.getState()
    const keyframesStore = useKeyframesStore.getState()
    const touchedItemIds = new Set<string>()
    const touchedKeyframeItemIds = new Set<string>()
    let count = 0

    for (const entry of plan) {
      const item = itemsStore.itemById[entry.itemId]
      if (!item) continue

      for (const property of entry.clearProperties) {
        keyframesStore._removeKeyframesForProperty(entry.itemId, property)
        touchedKeyframeItemIds.add(entry.itemId)
      }

      const valid = entry.keyframes.filter((payload) =>
        canAddKeyframeAtFrame(payload.itemId, payload.frame),
      )
      blockedKeyframes += entry.keyframes.length - valid.length
      if (valid.length > 0) {
        keyframesStore._addKeyframes(valid)
        addedKeyframes += valid.length
        for (const payload of valid) touchedKeyframeItemIds.add(payload.itemId)
      }

      const updates: Partial<TimelineItem> = {}
      if (entry.clearMotionModifiers) {
        updates.motionModifiers = []
      }
      if (entry.clearMotionLayers) {
        updates.motionLayers = []
      }
      if (entry.clearAudioPulseEffectIds.length > 0 && item.effects) {
        const ids = new Set(entry.clearAudioPulseEffectIds)
        updates.effects = item.effects.map((effect) =>
          ids.has(effect.id) ? { ...effect, audioPulse: undefined } : effect,
        )
      }
      if (Object.keys(updates).length > 0) {
        itemsStore._updateItem(entry.itemId, updates)
        touchedItemIds.add(entry.itemId)
      }

      count += 1
    }

    if (count > 0) {
      const compId = getActiveSessionCompositionId()
      const latestItems = useItemsStore.getState().itemById
      const changedItems = [...touchedItemIds]
        .map((id) => latestItems[id])
        .filter((it): it is TimelineItem => it !== undefined)
      const commands: EditorCommand[] = []
      if (changedItems.length > 0) {
        commands.push({
          op: 'upsertItems',
          composition_id: compId,
          items_json: serializeItemsForSession(changedItems),
          repair_transitions: false,
        })
      }
      commands.push(...buildSetItemKeyframesCommands(touchedKeyframeItemIds, compId))
      if (commands.length > 0) {
        submitTyped('BAKE_MOTION_TO_KEYFRAMES', commands, {
          payload: { count: plan.length },
          optimisticApply: () => {
            useTimelineSettingsStore.getState().markDirty()
          },
        })
      }
    }

    event.success({ baked: count, addedKeyframes, blockedKeyframes })
    return count
  } catch (error) {
    event.failure(error)
    throw error
  }
}

export function removeMotionModifierFromItems(itemIds: string[], type: MotionModifierType): number {
  if (itemIds.length === 0) return 0

  const store = useItemsStore.getState()
  const changedIds: string[] = []
  for (const itemId of itemIds) {
    const item = store.itemById[itemId]
    if (!item?.motionModifiers?.some((entry) => entry.type === type)) continue
    store._updateItem(itemId, {
      motionModifiers: item.motionModifiers.filter((entry) => entry.type !== type),
    })
    changedIds.push(itemId)
  }
  if (changedIds.length === 0) return 0
  submitUpsertedItems('REMOVE_MOTION_MODIFIERS', changedIds, { count: itemIds.length, type })
  return changedIds.length
}

export function removeAudioPulseFromItems(itemIds: string[]): number {
  if (itemIds.length === 0) return 0

  const store = useItemsStore.getState()
  const changedIds: string[] = []
  for (const itemId of itemIds) {
    const item = store.itemById[itemId]
    if (!item?.effects?.some((effect) => effect.audioPulse?.enabled)) continue
    store._updateItem(itemId, {
      effects: item.effects.map((effect) =>
        effect.audioPulse ? { ...effect, audioPulse: undefined } : effect,
      ),
    })
    changedIds.push(itemId)
  }
  if (changedIds.length === 0) return 0
  submitUpsertedItems('REMOVE_AUDIO_PULSE', changedIds, { count: itemIds.length })
  return changedIds.length
}
