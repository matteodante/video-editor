import type { GpuEffect, ItemEffect } from '@/types/effects'
import type { TimelineItem } from '@/types/timeline'
import { getAutoKeyframeOperation } from '../deps/keyframes-contract'
import {
  addEffects,
  applyAutoKeyframeOperations,
  hasLane,
  updateEffect,
  useItemsStore,
  useKeyframesStore,
  useSessionStore,
} from '../deps/timeline-contract'
import { getGpuEffectKeyframeProperty, getGpuEffectKeyframeValue } from './effect-keyframes'

export function editEffectSelection(type: string, run: () => void) {
  useSessionStore.getState().runInTransaction('effect-selection', { type }, run)
}

/** A single control gesture can animate a parameter, edit a base value and create a grade on
 * different clips. Send all three as a single transaction using each clip's own effect ID.
 * A keyed value that can take no key here is left alone: its keys would hide the new one. */
export function commitEffectParams(
  items: TimelineItem[],
  resolve: (item: TimelineItem) => ItemEffect | null | undefined,
  updates: GpuEffect['params'],
  currentFrame: number,
  createMissing?: () => GpuEffect,
) {
  const { itemById } = useItemsStore.getState()
  const { keyframesByItemId } = useKeyframesStore.getState()
  const animations: NonNullable<ReturnType<typeof getAutoKeyframeOperation>>[] = []
  const edits: Array<{ itemId: string; id: string; effect: GpuEffect }> = []
  const additions: Array<{ itemId: string; effects: GpuEffect[] }> = []
  for (const { id } of items) {
    const item = itemById[id]
    if (!item || item.type === 'audio') continue
    const entry = resolve(item)
    if (!entry) {
      if (createMissing) additions.push({ itemId: id, effects: [createMissing()] })
      continue
    }
    const base = { ...updates }
    for (const [key, value] of Object.entries(updates)) {
      const property = getGpuEffectKeyframeProperty(entry, key)
      const numeric = getGpuEffectKeyframeValue(entry, key, value)
      if (!property || numeric === null) continue
      const op = getAutoKeyframeOperation(item, keyframesByItemId[id], property, numeric, currentFrame)
      if (op) animations.push(op)
      if (op || hasLane(keyframesByItemId[id], property)) delete base[key]
    }
    if (Object.keys(base).length) {
      const effect = { ...entry.effect, params: { ...entry.effect.params, ...base } }
      edits.push({ itemId: id, id: entry.id, effect })
    }
  }
  if (!animations.length && !edits.length && !additions.length) return
  editEffectSelection('UPDATE_EFFECT', () => {
    if (animations.length) applyAutoKeyframeOperations(animations)
    for (const edit of edits) updateEffect(edit.itemId, edit.id, { effect: edit.effect })
    if (additions.length) addEffects(additions)
  })
}
