import { useCallback, useMemo } from 'react'
import { getGpuCategoriesWithEffects } from '@/_legacy/infrastructure/gpu-effects'
import { prewarmEffectPreviews } from '../components/effect-thumbnail/engine'

export function useGpuEffectPreviewData() {
  const gpuCategories = useMemo(() => getGpuCategoriesWithEffects(), [])
  const triggerPreviews = useCallback(() => prewarmEffectPreviews(), [])
  return { gpuCategories, triggerPreviews }
}
