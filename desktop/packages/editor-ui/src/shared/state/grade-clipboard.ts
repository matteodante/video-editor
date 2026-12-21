import { create } from 'zustand'
import { isColorGradeEffectType } from '@/infrastructure/gpu-effects'
import type { ItemEffect, VisualEffect } from '@/types/effects'
import type { Keyframe } from '@/types/keyframe'

export interface GradeClipboardEntry {
  effect: VisualEffect
  enabled: boolean
  lanes?: Array<{ paramKey: string; keyframes: Keyframe[] }>
}

export function isColorGradeEntry(entry: ItemEffect): boolean {
  return entry.effect.type === 'gpu-effect' && isColorGradeEffectType(entry.effect.gpuEffectType)
}

/** Replacing a grade must not move an existing correction across a blur, keyer or other effect. */
export function replaceGradeInStack(
  effects: readonly ItemEffect[] = [],
  grade: readonly GradeClipboardEntry[],
  createId: (index: number) => string = () => crypto.randomUUID(),
): ItemEffect[] {
  if (!grade.length) return [...effects]
  const replacements = grade.map(({ effect, enabled }, index) => ({
    id: createId(index),
    effect: { ...effect, params: { ...effect.params } },
    enabled,
  }))
  const result: ItemEffect[] = []
  let slot = 0
  let insertAt = effects.length
  for (const entry of effects) {
    if (!isColorGradeEntry(entry)) {
      result.push(entry)
      continue
    }
    const replacement = replacements[slot++]
    if (replacement) result.push(replacement)
    insertAt = result.length
  }
  if (slot < replacements.length) result.splice(insertAt, 0, ...replacements.slice(slot))
  return result
}

interface GradeClipboardState {
  grade: GradeClipboardEntry[] | null
}

interface GradeClipboardActions {
  setGrade: (grade: GradeClipboardEntry[]) => void
}

export const useGradeClipboardStore = create<GradeClipboardState & GradeClipboardActions>(
  (set) => ({
    grade: null,
    setGrade: (grade) => set({ grade }),
  }),
)
