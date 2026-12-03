import type {
  EasingConfig,
  EasingType,
  TransformAnimatableProperty,
} from './keyframe'

export type MotionModifierType = 'float-drift' | 'breath-pulse' | 'micro-shake' | 'sway' | 'spin'

export type MotionModifierChannel = 'x' | 'y' | 'width' | 'height' | 'rotation' | 'opacity'

export type MotionModifierChannelGains = Partial<Record<MotionModifierChannel, number>>

export interface MotionModifier {
  version?: 2
  id: string
  type: MotionModifierType
  enabled: boolean
  amplitude: number
  frequency: number
  phaseFrames: number
  seed: number
  channelGains?: MotionModifierChannelGains
}

export type MotionLayerBlendMode = 'add' | 'multiply'

export interface MotionLayerKeyframe {
  id: string
  frame: number
  value: number
  easing: EasingType
  easingConfig?: EasingConfig
}

export interface MotionLayerTrack {
  property: TransformAnimatableProperty
  blend: MotionLayerBlendMode
  keyframes: MotionLayerKeyframe[]
}

export interface MotionAnimationLayer {
  id: string
  name: string
  enabled: boolean
  source: 'built-in-preset' | 'saved-preset'
  sourcePresetId: string
  tracks: MotionLayerTrack[]
}
