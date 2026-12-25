import { toast } from 'sonner'
import { i18n } from '@/i18n'
import type { ItemEffect } from '@/types/effects'
import {
  ANIMATION_CORE_VERSION, buildEffectAnimatableProperty, parseEffectAnimatableProperty,
  type ItemKeyframes, type PropertyKeyframes,
} from '@/types/keyframe'
import type { TimelineItem } from '@/types/timeline'
import {
  isColorGradeEntry, replaceGradeInStack, useGradeClipboardStore, type GradeClipboardEntry,
} from '@/shared/state/grade-clipboard'
import { useItemsStore } from '../stores/items-store'
import { useKeyframesStore } from '../stores/keyframes-store'
import { useSessionStore } from '../stores/session-store'
import { setItemEffects } from '../stores/actions/effect-actions'
import { submitKeyframesMutation } from '../stores/actions/keyframe-actions'

export function itemHasColorGrade(item: TimelineItem | undefined): boolean {
  if (!item || item.type === 'audio') return false
  return (item.effects ?? []).some(isColorGradeEntry)
}

function cloneGradeEntry(entry: ItemEffect, animation?: ItemKeyframes): GradeClipboardEntry {
  return {
    effect: structuredClone(entry.effect),
    enabled: entry.enabled,
    lanes: animation?.properties.flatMap(({ property, keyframes }) => {
      const parsed = parseEffectAnimatableProperty(property)
      if (!parsed || parsed.effectId !== entry.id ||
          parsed.gpuEffectType !== entry.effect.gpuEffectType || !keyframes.length) return []
      return [{ paramKey: parsed.paramKey, keyframes: structuredClone(keyframes) }]
    }),
  }
}

export function copyGradeFromItem(itemId: string): boolean {
  const item = useItemsStore.getState().itemById[itemId]
  if (!item || item.type === 'audio') return false

  const animation = useKeyframesStore.getState().keyframesByItemId[itemId]
  const grade = (item.effects ?? [])
    .filter(isColorGradeEntry)
    .map((entry) => cloneGradeEntry(entry, animation))
  if (grade.length === 0) return false

  useGradeClipboardStore.getState().setGrade(grade)
  return true
}

export function pasteGradeToItems(itemIds: string[]): boolean {
  const grade = useGradeClipboardStore.getState().grade
  if (!grade || grade.length === 0) return false

  const { itemById } = useItemsStore.getState()
  const updates: Array<{ itemId: string; effects: ItemEffect[] }> = []
  const animations = new Map<string, PropertyKeyframes[]>()

  for (const itemId of new Set(itemIds)) {
    const item = itemById[itemId]
    if (!item || item.type === 'audio') continue

    // Keep an existing instance of the same kind and ordinal, including its unrelated lanes
    // and links. Only incoming animated properties replace their entire destination lane.
    const available = (item.effects ?? []).filter(isColorGradeEntry)
    const lanes: PropertyKeyframes[] = []
    const ids = grade.map(({ effect, lanes: copied }) => {
      const index = available.findIndex((entry) => entry.effect.gpuEffectType === effect.gpuEffectType)
      const id = index < 0 ? crypto.randomUUID() : available.splice(index, 1)[0]!.id
      for (const { paramKey, keyframes } of copied ?? []) {
        lanes.push({
          property: buildEffectAnimatableProperty(effect.gpuEffectType, id, paramKey),
          keyframes: structuredClone(keyframes).map((key) => ({ ...key, id: crypto.randomUUID() })),
        })
      }
      return id
    })
    if (lanes.length) animations.set(itemId, lanes)
    updates.push({ itemId, effects: replaceGradeInStack(item.effects, grade, (index) => ids[index]!) })
  }

  if (updates.length === 0) return false
  useSessionStore.getState().runInTransaction('paste-grade', { type: 'SET_ITEM_EFFECTS' }, () => {
    // Submit animation first so Rust can clean up references to removed effects in the same edit.
    if (animations.size) submitKeyframesMutation('PASTE_GRADE', animations.keys(), () => {
      const store = useKeyframesStore.getState()
      const next = new Map(store.keyframes.map((entry) => [entry.itemId, entry]))
      for (const [itemId, lanes] of animations) {
        const existing = next.get(itemId)
        const replaced = new Set(lanes.map((lane) => lane.property))
        next.set(itemId, {
          ...existing,
          itemId,
          animationVersion: ANIMATION_CORE_VERSION,
          properties: [
            ...(existing?.properties ?? []).filter((lane) => !replaced.has(lane.property)),
            ...lanes,
          ],
        })
      }
      store.setKeyframes([...next.values()])
    })
    setItemEffects(updates)
  })
  return true
}

export function copyGradeWithFeedback(itemId: string): boolean {
  const copied = copyGradeFromItem(itemId)
  if (copied) {
    toast.success(i18n.t('timeline.clipboard.gradeCopied'))
  }
  return copied
}

export function pasteGradeWithFeedback(itemIds: string[]): boolean {
  const { itemById } = useItemsStore.getState()
  const targetCount = [...new Set(itemIds)].filter((id) => {
    const item = itemById[id]
    return item !== undefined && item.type !== 'audio'
  }).length
  const pasted = pasteGradeToItems(itemIds)
  if (pasted && targetCount > 0) {
    toast.success(i18n.t('timeline.clipboard.gradePasted', { count: targetCount }))
  }
  return pasted
}
