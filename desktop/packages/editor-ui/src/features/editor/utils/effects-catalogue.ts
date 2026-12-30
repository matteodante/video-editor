import type { TFunction } from 'i18next'
import { createEffectSearch } from '@/shared/utils/effect-search'
import type { VisualEffect } from '@/types/effects'
import type { RememberedMotionBlur } from '@/studio/motion-blur/ui/actions'
import { DEFAULT_SHUTTER_DEGREES, flowSettingsOf } from '@/studio/motion-blur/settings'
import type { MotionBlurSettings } from '@/studio/motion-blur/types'

type EffectsQuickActionId = 'adjustment-layer' | 'twixtor-optical-flow' | 'rsmb-motion-blur'

const QUICK_ACTION_SEARCH_TERMS: Record<EffectsQuickActionId, readonly string[]> = {
  'adjustment-layer': [
    'adjustment',
    'adjustment layer',
    'blank adjustment layer',
    'null',
    'effect layer',
  ],
  'twixtor-optical-flow': [
    'twixtor',
    'optical flow',
    'slow motion',
    'slow-mo',
    'slowmo',
    'smooth slow motion',
    'retimer',
    'retiming',
    'frame interpolation',
  ],
  'rsmb-motion-blur': [
    'rsmb',
    'reel smart',
    'reelsmart',
    'vector blur',
    'vector motion blur',
    'motion blur',
    'blur',
    'shutter',
  ],
}

export interface EffectsCatalogueFilterInput<
  TPreset extends { id: string; name: string; effects?: readonly VisualEffect[] } = {
    id: string
    name: string
    effects?: readonly VisualEffect[]
  },
  TEffect extends { id: string; name: string; category: string } = {
    id: string
    name: string
    category: string
  },
> {
  t?: TFunction
  query: string
  presets: readonly TPreset[]
  gpuCategories: readonly { category: string; effects: readonly TEffect[] }[]
}

export interface FilteredEffectsCatalogue<
  TPreset extends { id: string; name: string; effects?: readonly VisualEffect[] },
  TEffect extends { id: string; name: string; category: string },
> {
  quickActions: readonly EffectsQuickActionId[]
  presets: readonly TPreset[]
  gpuCategories: readonly { category: string; effects: readonly TEffect[] }[]
  totalMatches: number
}

const ALL_QUICK_ACTIONS: readonly EffectsQuickActionId[] = [
  'adjustment-layer',
  'twixtor-optical-flow',
  'rsmb-motion-blur',
]

/**
 * Pure filter for the Effects & Presets catalogue across quick actions, presets,
 * and GPU effects using names, categories, and AE/editor aliases.
 */
export function filterEffectsCatalogue<
  TPreset extends { id: string; name: string; effects?: readonly VisualEffect[] },
  TEffect extends { id: string; name: string; category: string },
>({
  query,
  t,
  presets,
  gpuCategories,
}: EffectsCatalogueFilterInput<TPreset, TEffect>): FilteredEffectsCatalogue<TPreset, TEffect> {
  if (!query.trim()) {
    const effectCount = gpuCategories.reduce((sum, group) => sum + group.effects.length, 0)
    return {
      quickActions: ALL_QUICK_ACTIONS,
      presets,
      gpuCategories,
      totalMatches: ALL_QUICK_ACTIONS.length + presets.length + effectCount,
    }
  }

  const search = createEffectSearch(query, t)
  const labels = {
    'adjustment-layer': [t?.('editor.mediaSidebar.blankAdjustmentLayer'), t?.('editor.mediaSidebar.adjustmentLayer')],
    'twixtor-optical-flow': [
      t?.('editor.mediaSidebar.twixtorQuickApply'), t?.('editor.mediaSidebar.twixtorSubtitle'),
      t?.('effects.searchAliases.slowMotion'),
    ],
    'rsmb-motion-blur': [
      t?.('editor.mediaSidebar.rsmbQuickApply'), t?.('editor.mediaSidebar.rsmbSubtitle'),
      t?.('effects.searchAliases.motionBlur'),
    ],
  }
  const quickActions = ALL_QUICK_ACTIONS.filter((id) =>
    search.matches([id, ...QUICK_ACTION_SEARCH_TERMS[id], labels[id].join(' ')]),
  )
  const filteredPresets = presets.filter(search.preset)
  const filteredCategories = gpuCategories
    .map(({ category, effects }) => ({ category, effects: effects.filter(search.effect) }))
    .filter((group) => group.effects.length > 0)

  const filteredEffectCount = filteredCategories.reduce((sum, group) => sum + group.effects.length, 0)
  return {
    quickActions,
    presets: filteredPresets,
    gpuCategories: filteredCategories,
    totalMatches: quickActions.length + filteredPresets.length + filteredEffectCount,
  }
}

export function computeNextMotionBlurForQuickAction(
  existing: MotionBlurSettings | undefined,
  mode: 'optical-flow' | 'rsmb',
  isCurrentlyActive: boolean,
  remembered: RememberedMotionBlur = {},
): MotionBlurSettings | null {
  if (mode === 'optical-flow') {
    if (isCurrentlyActive) {
      return existing && existing.shutterDegrees > 0
        ? { shutterDegrees: existing.shutterDegrees }
        : null
    }
    const flow = existing?.smoothSlowMotion === 'optical-flow' ? existing : remembered.flow
    return {
      shutterDegrees: existing?.shutterDegrees ?? 0,
      smoothSlowMotion: 'optical-flow',
      ...flowSettingsOf('optical-flow', flow ?? existing ?? {}),
    }
  }

  if (isCurrentlyActive) {
    if (existing?.smoothSlowMotion) {
      return {
        shutterDegrees: 0,
        smoothSlowMotion: existing.smoothSlowMotion,
        ...flowSettingsOf(existing.smoothSlowMotion, existing),
      }
    }
    return null
  }

  return {
    shutterDegrees:
      existing && existing.shutterDegrees > 0
        ? existing.shutterDegrees
        : (remembered.shutterDegrees ?? DEFAULT_SHUTTER_DEGREES),
    ...(existing?.smoothSlowMotion
      ? {
          smoothSlowMotion: existing.smoothSlowMotion,
          ...flowSettingsOf(existing.smoothSlowMotion, existing),
        }
      : {}),
  }
}
