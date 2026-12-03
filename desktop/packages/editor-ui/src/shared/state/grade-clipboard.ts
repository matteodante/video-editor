import { create } from 'zustand'
import type { VisualEffect } from '@/types/effects'

export interface GradeClipboardEntry {
  effect: VisualEffect
  enabled: boolean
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
