export interface GpuEffect {
  type: 'gpu-effect'
  gpuEffectType: string
  params: Record<string, number | boolean | string>
}

export type VisualEffect = GpuEffect

interface AudioPulseBeat {
  frame: number
  amplitude: number
}

export interface AudioPulseModulation {
  enabled: boolean
  beats: AudioPulseBeat[]
  durationFrames: number
  strength: number
  chroma: number
  glowColorBase: number
}

export interface ItemEffect {
  id: string
  effect: VisualEffect
  enabled: boolean
  audioPulse?: AudioPulseModulation
}

/** Match the same occurrence of an effect across a selection. Instance IDs are local to a clip. */
export function getMappedSelectionEffectEntry(
  displayEffects: readonly ItemEffect[] | undefined,
  itemEffects: readonly ItemEffect[] | undefined,
  displayEffectId: string,
): ItemEffect | null {
  const display = displayEffects?.find((entry) => entry.id === displayEffectId)
  if (!display || !displayEffects || !itemEffects) return null
  const matches = (entry: ItemEffect) => entry.effect.gpuEffectType === display.effect.gpuEffectType
  const occurrence = displayEffects.filter(matches).indexOf(display)
  return itemEffects.filter(matches)[occurrence] ?? null
}

interface EffectPreset {
  id: string
  name: string
  effects: VisualEffect[]
}

export const EFFECT_PRESETS: EffectPreset[] = [
  {
    id: 'trigger-wave-layer',
    name: 'Trigger Wave Layer',
    effects: [
      {
        type: 'gpu-effect',
        gpuEffectType: 'gpu-trigger-wave',
        params: {
          strength: 0.045,
          radius: 0.95,
          frequency: 22,
          decay: 0.07,
          phase: 0,
          speed: 0.9,
          centerX: 0.5,
          centerY: 0.5,
          chroma: 0.009,
          scanlineMix: 0.24,
          glowColor: '#2e6b8c',
        },
      },
      {
        type: 'gpu-effect',
        gpuEffectType: 'gpu-rgb-split',
        params: { amount: 0.006, angle: 0 },
      },
      {
        type: 'gpu-effect',
        gpuEffectType: 'gpu-scanlines',
        params: { density: 8, opacity: 0.16, speed: 0.6 },
      },
      {
        type: 'gpu-effect',
        gpuEffectType: 'gpu-grain',
        params: { amount: 0.05, size: 1.2, speed: 0.8 },
      },
    ],
  },
  {
    id: 'crt',
    name: 'CRT',
    effects: [
      {
        type: 'gpu-effect',
        gpuEffectType: 'gpu-crt',
        params: { curvature: 0.35, scanlines: 0.35, vignette: 0.35, chroma: 0.5 },
      },
      {
        type: 'gpu-effect',
        gpuEffectType: 'gpu-grain',
        params: { amount: 0.06, size: 1.2, speed: 1 },
      },
      {
        type: 'gpu-effect',
        gpuEffectType: 'gpu-saturation',
        params: { amount: 1.1 },
      },
    ],
  },
  {
    id: 'retro-tv',
    name: 'Retro TV',
    effects: [
      {
        type: 'gpu-effect',
        gpuEffectType: 'gpu-vhs',
        params: { bleed: 0.5, waviness: 0.4, noise: 0.2, scanline: 0.2, speed: 1 },
      },
      {
        type: 'gpu-effect',
        gpuEffectType: 'gpu-crt',
        params: { curvature: 0.3, scanlines: 0.3, vignette: 0.35, chroma: 0.4 },
      },
      {
        type: 'gpu-effect',
        gpuEffectType: 'gpu-grain',
        params: { amount: 0.05, size: 1.2, speed: 1 },
      },
    ],
  },
  {
    id: 'vintage',
    name: 'Vintage',
    effects: [
      { type: 'gpu-effect', gpuEffectType: 'gpu-sepia', params: { amount: 0.4 } },
      { type: 'gpu-effect', gpuEffectType: 'gpu-contrast', params: { amount: 1.1 } },
      { type: 'gpu-effect', gpuEffectType: 'gpu-brightness', params: { amount: -0.1 } },
    ],
  },
  {
    id: 'noir',
    name: 'Noir',
    effects: [
      { type: 'gpu-effect', gpuEffectType: 'gpu-grayscale', params: { amount: 1 } },
      { type: 'gpu-effect', gpuEffectType: 'gpu-contrast', params: { amount: 1.3 } },
    ],
  },
  {
    id: 'cold',
    name: 'Cold',
    effects: [
      { type: 'gpu-effect', gpuEffectType: 'gpu-hue-shift', params: { shift: 0.5 } },
      { type: 'gpu-effect', gpuEffectType: 'gpu-saturation', params: { amount: 0.8 } },
    ],
  },
  {
    id: 'warm',
    name: 'Warm',
    effects: [
      { type: 'gpu-effect', gpuEffectType: 'gpu-sepia', params: { amount: 0.2 } },
      { type: 'gpu-effect', gpuEffectType: 'gpu-saturation', params: { amount: 1.2 } },
    ],
  },
  {
    id: 'dramatic',
    name: 'Dramatic',
    effects: [
      { type: 'gpu-effect', gpuEffectType: 'gpu-contrast', params: { amount: 1.5 } },
      { type: 'gpu-effect', gpuEffectType: 'gpu-saturation', params: { amount: 1.3 } },
    ],
  },
  {
    id: 'faded',
    name: 'Faded',
    effects: [
      { type: 'gpu-effect', gpuEffectType: 'gpu-contrast', params: { amount: 0.8 } },
      { type: 'gpu-effect', gpuEffectType: 'gpu-brightness', params: { amount: 0.1 } },
      { type: 'gpu-effect', gpuEffectType: 'gpu-saturation', params: { amount: 0.7 } },
    ],
  },
]
