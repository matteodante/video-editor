import type { TFunction } from 'i18next'
import type { VisualEffect } from '@/types/effects'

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
  'gpu-temperature': ['color', 'temperature', 'white balance'],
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
  warm: ['warm', 'color'],
  dramatic: ['dramatic', 'contrast', 'color'],
  faded: ['faded', 'matte', 'color'],
}

function normalize(text: string): string {
  return text.toLowerCase().normalize('NFKD').replace(/[\u0300-\u036f]/g, '').replace(/ı/g, 'i')
}

const LOCALIZED_ALIASES = new Set([
  'gpu-temperature', 'gpu-grayscale', 'gpu-chroma-key', 'gpu-gaussian-blur',
])

export function createEffectSearch(query: string, t?: TFunction) {
  const tokens = normalize(query).split(/\s+/).filter(Boolean)
  const matches = (terms: string[]) => {
    const haystack = normalize(terms.join(' '))
    return tokens.every((token) => haystack.includes(token))
  }
  const name = (id: string) => t?.(`effects.names.${id}`, { defaultValue: '' }) ?? ''

  return {
    matches,
    effect(def: { id: string; name: string; category: string }) {
      return matches([
        def.id, def.name, name(def.id), def.category,
        t?.(`effects.categories.${def.category}`, { defaultValue: '' }) ?? '',
        LOCALIZED_ALIASES.has(def.id) ? t?.(`effects.searchAliases.${def.id}`) ?? '' : '',
        def.id === 'gpu-temperature' ? 'warm cool' : '',
        ...(GPU_EFFECT_SEARCH_ALIASES[def.id] ?? []),
        ...(GPU_CATEGORY_SEARCH_ALIASES[def.category] ?? []),
      ])
    },
    preset(preset: { id: string; name: string; effects?: readonly VisualEffect[] }) {
      return matches([
        preset.id, preset.name, 'preset', t?.('effects.section.presets') ?? '',
        t?.(`effects.builtInPresets.${preset.id}`, { defaultValue: '' }) ?? '',
        ...(PRESET_SEARCH_ALIASES[preset.id] ?? []),
        ...(preset.effects ?? []).flatMap(({ gpuEffectType: id }) => [
          id, name(id), ...(GPU_EFFECT_SEARCH_ALIASES[id] ?? []),
        ]),
      ])
    },
  }
}
