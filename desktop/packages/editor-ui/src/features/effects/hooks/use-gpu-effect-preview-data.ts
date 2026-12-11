import { useCallback, useMemo } from 'react'
import { getGpuCategoriesWithEffects } from '@/infrastructure/gpu-effects'
import {
  ensureSecondaryColorEffectsRegistered,
  SECONDARY_COLOR_EFFECT_DEFINITIONS,
} from '../utils/secondary-color-definitions'
import { prewarmEffectPreviews } from '../components/effect-thumbnail/engine'

export function useGpuEffectPreviewData() {
  const gpuCategories = useMemo(() => {
    ensureSecondaryColorEffectsRegistered()
    return getGpuCategoriesWithEffects().map(({ category, effects }) => {
      if (category !== 'color') return { category, effects }
      const existingIds = new Set(effects.map((def) => def.id))
      const extras = SECONDARY_COLOR_EFFECT_DEFINITIONS.filter((def) => !existingIds.has(def.id))
      return extras.length > 0 ? { category, effects: [...effects, ...extras] } : { category, effects }
    })
  }, [])
  const triggerPreviews = useCallback(() => prewarmEffectPreviews(), [])
  return { gpuCategories, triggerPreviews }
}
