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

const GPU_EFFECT_SEARCH_ALIASES: Record<string, readonly string[]> = {
  'gpu-motion-blur': ['motion blur', 'blur', 'directional blur', 'linear blur'],
  'gpu-gaussian-blur': ['blur', 'gaussian', 'fast blur', 'defocus', 'soften'],
  'gpu-box-blur': ['blur', 'box blur', 'fast box blur'],
  'gpu-radial-blur': ['blur', 'radial', 'spin blur'],
  'gpu-zoom-blur': ['blur', 'zoom', 'radial zoom'],
  'gpu-glow': ['glow', 'bloom', 'optical glow', 'deep glow'],
  'gpu-sharpen': ['sharpen', 'unsharp', 'detail', 'clarity'],
  'gpu-lut': ['lut', 'color', 'lumetri', 'cube', 'look', 'grade'],
  'gpu-color-wheels': ['color', 'lumetri', 'wheels', 'lift', 'gamma', 'gain', 'grade'],
  'gpu-curves': ['color', 'curves', 'lumetri', 'grade'],
  'gpu-brightness': ['color', 'brightness', 'exposure', 'grade'],
  'gpu-contrast': ['color', 'contrast', 'grade'],
  'gpu-exposure': ['color', 'exposure', 'grade'],
  'gpu-hue-shift': ['color', 'hue', 'tint', 'grade'],
  'gpu-invert': ['color', 'invert', 'negative'],
  'gpu-levels': ['color', 'levels', 'grade'],
  'gpu-saturation': ['color', 'saturation', 'grade'],
  'gpu-temperature': ['color', 'temperature', 'white balance', 'warm', 'cool'],
  'gpu-grayscale': ['color', 'grayscale', 'monochrome', 'black and white'],
  'gpu-sepia': ['color', 'sepia', 'vintage', 'warm'],
  'gpu-vibrance': ['color', 'vibrance', 'saturation', 'grade'],
  'gpu-gradient-map': ['color', 'gradient', 'tint', 'duotone'],
  'gpu-secondary-qualifier': ['color', 'qualifier', 'hsl', 'key'],
  'gpu-power-window': ['color', 'power window', 'vignette', 'mask'],
  'gpu-vignette': ['vignette', 'lens', 'dark edges'],
  'gpu-grain': ['grain', 'film grain', 'noise'],
  'gpu-color-glitch': ['glitch', 'chromatic', 'rgb split', 'distortion'],
  'gpu-block-glitch': ['glitch', 'digital', 'artifacts', 'distortion'],
  'gpu-rgb-split': ['glitch', 'rgb split', 'chromatic aberration', 'prism'],
  'gpu-scanlines': ['scanlines', 'crt', 'retro', 'glitch'],
  'gpu-crt': ['crt', 'retro', 'scanlines', 'vhs'],
  'gpu-vhs': ['vhs', 'retro', 'tape', 'glitch'],
  'gpu-chroma-key': ['chroma key', 'keying', 'green screen', 'matte'],
  'gpu-luma-key': ['luma key', 'keying', 'luminance', 'matte', 'alpha'],
  'gpu-displacement-map': ['displacement', 'displace', 'warp', 'layer', 'map'],
  'gpu-set-matte': ['set matte', 'matte', 'track matte', 'alpha', 'layer'],
  'gpu-compound-blur': ['compound blur', 'blur', 'depth of field', 'layer'],
  'gpu-calculations': ['calculations', 'blend', 'channel', 'composite', 'layer'],
}

const GPU_CATEGORY_SEARCH_ALIASES: Record<string, readonly string[]> = {
  color: ['color', 'lumetri', 'grade'],
  blur: ['blur'],
  distort: ['distort', 'warp'],
  stylize: ['stylize', 'fx'],
  keying: ['keying', 'matte'],
}

const PRESET_SEARCH_ALIASES: Record<string, readonly string[]> = {
  'trigger-wave-layer': ['trigger wave', 'wave', 'glitch', 'scanlines', 'grain'],
  crt: ['crt', 'retro', 'scanlines', 'vignette', 'grain', 'color'],
  'retro-tv': ['retro', 'tv', 'vhs', 'crt', 'scanlines', 'grain', 'glitch'],
  vintage: ['vintage', 'sepia', 'retro', 'color'],
  noir: ['noir', 'grayscale', 'monochrome', 'color'],
  cold: ['cold', 'cool', 'color'],
  warm: ['warm', 'sepia', 'color'],
  dramatic: ['dramatic', 'contrast', 'color'],
  faded: ['faded', 'matte', 'color'],
}

function matchesSearchTokens(tokens: readonly string[], terms: readonly string[]): boolean {
  if (tokens.length === 0) return true
  const haystack = terms.join(' ').toLowerCase()
  return tokens.every((token) => haystack.includes(token))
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
  presets,
  gpuCategories,
}: EffectsCatalogueFilterInput<TPreset, TEffect>): FilteredEffectsCatalogue<TPreset, TEffect> {
  const normalized = query.trim().toLowerCase()
  const tokens = normalized.length > 0 ? normalized.split(/\s+/).filter(Boolean) : []

  if (tokens.length === 0) {
    const effectCount = gpuCategories.reduce((sum, group) => sum + group.effects.length, 0)
    return {
      quickActions: ALL_QUICK_ACTIONS,
      presets,
      gpuCategories,
      totalMatches: ALL_QUICK_ACTIONS.length + presets.length + effectCount,
    }
  }

  const quickActions = ALL_QUICK_ACTIONS.filter((actionId) =>
    matchesSearchTokens(tokens, [actionId, ...QUICK_ACTION_SEARCH_TERMS[actionId]]),
  )

  const filteredPresets = presets.filter((preset) => {
    const childEffectAliases = (preset.effects ?? []).flatMap((effect) => [
      effect.gpuEffectType,
      ...(GPU_EFFECT_SEARCH_ALIASES[effect.gpuEffectType] ?? []),
    ])
    return matchesSearchTokens(tokens, [
      preset.id,
      preset.name,
      'preset',
      ...(PRESET_SEARCH_ALIASES[preset.id] ?? []),
      ...childEffectAliases,
    ])
  })

  const filteredCategories = gpuCategories
    .map(({ category, effects }) => ({
      category,
      effects: effects.filter((def) =>
        matchesSearchTokens(tokens, [
          def.id,
          def.name,
          def.category,
          category,
          ...(GPU_EFFECT_SEARCH_ALIASES[def.id] ?? []),
          ...(GPU_CATEGORY_SEARCH_ALIASES[def.category] ?? []),
        ]),
      ),
    }))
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
