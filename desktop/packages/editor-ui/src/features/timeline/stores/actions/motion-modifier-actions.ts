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
import {
  getActiveSessionCompositionId,
  useSessionStore,
  type SessionTransactionHandle,
} from '../session-store'
import {
  buildSetItemKeyframesCommands,
  canAddKeyframeAtFrame,
  serializeItemPatchesForSession,
  submitTyped,
  type ItemPatchEntry,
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

function submitItemFieldPatches(
  type: string,
  itemIds: Iterable<string>,
  pickField: (item: TimelineItem) => ItemPatchEntry,
  payload?: Record<string, unknown>,
): number {
  const itemById = useItemsStore.getState().itemById
  const patches: ItemPatchEntry[] = []
  for (const id of new Set(itemIds)) {
    const item = itemById[id]
    if (item) patches.push(pickField(item))
  }
  if (patches.length === 0) return 0
  submitTyped(
    type,
    {
      op: 'patchItems',
      composition_id: getActiveSessionCompositionId(),
      patches_json: serializeItemPatchesForSession(patches),
      repair_transitions: false,
    },
    {
      payload,
      optimisticApply: () => {
        useTimelineSettingsStore.getState().markDirty()
      },
    },
  )
  return patches.length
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
  submitItemFieldPatches(
    'APPLY_MOTION_LAYERS',
    changedIds,
    (item) => ({ id: item.id, motionLayers: item.motionLayers ?? [] }),
    { count: assignments.length },
  )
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
  submitItemFieldPatches(
    'REMOVE_MOTION_LAYER',
    changedIds,
    (item) => ({ id: item.id, motionLayers: item.motionLayers ?? [] }),
    { ids: itemIds, layerId },
  )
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
      submitItemFieldPatches(
        'APPLY_MOTION_MODIFIERS',
        changedIds,
        (item) => ({ id: item.id, motionModifiers: item.motionModifiers ?? [] }),
        { count: assignments.length },
      )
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
      liveEditedMotionModifierBefore.set(itemId, JSON.stringify(item.motionModifiers ?? null))
    }
    store._updateItem(itemId, {
      motionModifiers: withModifier(item.motionModifiers, modifier),
    })
  }
}

export interface MotionModifierEditHandle {
  readonly active: true
  readonly tx: SessionTransactionHandle
}

let activeMotionModifierTx: SessionTransactionHandle | null = null

export function beginMotionModifierEdit(): MotionModifierEditHandle {
  liveEditedMotionModifierBefore.clear()
  const tx = useSessionStore.getState().openTransaction('motion-modifier-edit')
  activeMotionModifierTx = tx
  return { active: true, tx }
}

export function cancelMotionModifierEdit(handle?: MotionModifierEditHandle | null): void {
  liveEditedMotionModifierBefore.clear()
  const tx = handle?.tx ?? activeMotionModifierTx
  if (tx === activeMotionModifierTx) activeMotionModifierTx = null
  tx?.rollback()
}

export function commitMotionModifierEdit(
  before: MotionModifierEditHandle,
  meta?: { type?: MotionModifierType; itemIds?: string[] },
): void {
  const payload: Record<string, unknown> = {}
  if (meta?.type) payload.modifierType = meta.type
  if (meta?.itemIds && meta.itemIds.length > 0) payload.ids = meta.itemIds

  const beforeSnapshots = new Map(liveEditedMotionModifierBefore)
  liveEditedMotionModifierBefore.clear()
  if (before.tx === activeMotionModifierTx) activeMotionModifierTx = null
  const itemById = useItemsStore.getState().itemById
  const changedIds: string[] = []
  for (const [id, prevJson] of beforeSnapshots) {
    const item = itemById[id]
    if (!item) continue
    if (JSON.stringify(item.motionModifiers ?? null) !== prevJson) {
      changedIds.push(id)
    }
  }
  if (changedIds.length > 0 && before.tx.isActive()) {
    submitItemFieldPatches(
      'UPDATE_MOTION_MODIFIERS',
      changedIds,
      (item) => ({ id: item.id, motionModifiers: item.motionModifiers ?? [] }),
      payload,
    )
  }
  const { committed } = before.tx.commit({ type: 'UPDATE_MOTION_MODIFIERS', payload })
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
    const touchedPatchesByItemId = new Map<string, Record<string, unknown>>()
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
        const prevPatch = touchedPatchesByItemId.get(entry.itemId) ?? {}
        touchedPatchesByItemId.set(entry.itemId, { ...prevPatch, ...updates })
      }

      count += 1
    }

    if (count > 0) {
      const compId = getActiveSessionCompositionId()
      const patches: ItemPatchEntry[] = []
      for (const [id, patchFields] of touchedPatchesByItemId) {
        patches.push({ id, ...patchFields })
      }
      const commands: EditorCommand[] = []
      if (patches.length > 0) {
        commands.push({
          op: 'patchItems',
          composition_id: compId,
          patches_json: serializeItemPatchesForSession(patches),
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
  submitItemFieldPatches(
    'REMOVE_MOTION_MODIFIERS',
    changedIds,
    (item) => ({ id: item.id, motionModifiers: item.motionModifiers ?? [] }),
    { count: itemIds.length, type },
  )
  return changedIds.length
}

export function removeAudioPulseFromItems(itemIds: string[]): number {
  if (itemIds.length === 0) return 0

  const store = useItemsStore.getState()
  const compId = getActiveSessionCompositionId()
  const commands: EditorCommand[] = []
  for (const itemId of itemIds) {
    const item = store.itemById[itemId]
    if (!item?.effects?.some((effect) => effect.audioPulse?.enabled)) continue
    const nextEffects = item.effects.map((effect) =>
      effect.audioPulse ? { ...effect, audioPulse: undefined } : effect,
    )
    store._updateItem(itemId, { effects: nextEffects })
    commands.push({
      op: 'setItemEffects',
      composition_id: compId,
      item_id: itemId,
      effects_json: JSON.stringify(nextEffects),
    })
  }
  if (commands.length === 0) return 0
  submitTyped('REMOVE_AUDIO_PULSE', commands, {
    payload: { count: itemIds.length },
    optimisticApply: () => {
      useTimelineSettingsStore.getState().markDirty()
    },
  })
  return commands.length
}
