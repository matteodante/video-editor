import type {
  TextMotionInPresetId,
  TextMotionLoopPresetId,
  TextMotionOutPresetId,
} from '@/shared/typography/text-motion/text-motion-preset-ids'

export type TextMotionUnit = 'character' | 'word' | 'line' | 'whole-clip'

export type TextMotionOrder = 'forward' | 'backward' | 'center' | 'random'

export type TextMotionEasing = 'linear' | 'ease-in' | 'ease-out' | 'ease-in-out' | 'overshoot'

export type TextMotionSlot = 'in' | 'out' | 'loop'

export interface TextMotionEffectBase {
  durationFrames: number
  offsetFrames?: number
  staggerFrames: number
  intensity: number
  order: TextMotionOrder
  easing: TextMotionEasing
  seed: number
  unit?: TextMotionUnit
}

export interface TextMotionInEffect extends TextMotionEffectBase {
  presetId: TextMotionInPresetId
}

export interface TextMotionOutEffect extends TextMotionEffectBase {
  presetId: TextMotionOutPresetId
}

export interface TextMotionLoopEffect extends TextMotionEffectBase {
  presetId: TextMotionLoopPresetId
}

export type TextMotionEffect = TextMotionInEffect | TextMotionOutEffect | TextMotionLoopEffect

export interface TextMotionSpec {
  in?: TextMotionInEffect
  out?: TextMotionOutEffect
  loop?: TextMotionLoopEffect
}
