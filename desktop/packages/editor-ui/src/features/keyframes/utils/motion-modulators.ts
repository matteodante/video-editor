import type { MotionModifierChannel, MotionModifierType } from '@/types/motion'
import type { MotionThumbnail } from './motion-presets'

export interface MotionModulator {
  id: MotionModifierType
  labelKey: string
  properties: MotionModifierChannel[]
  scalesBox?: boolean
  thumbnail: MotionThumbnail
}

export const MOTION_MODULATORS: MotionModulator[] = [
  {
    id: 'float-drift',
    labelKey: 'floatDrift',
    properties: ['x', 'y', 'rotation'],
    thumbnail: { kind: 'drift', loop: true },
  },
  {
    id: 'sway',
    labelKey: 'sway',
    properties: ['rotation'],
    thumbnail: { kind: 'wobble', loop: true },
  },
  {
    id: 'breath-pulse',
    labelKey: 'breathPulse',
    properties: ['width', 'height', 'opacity'],
    scalesBox: true,
    thumbnail: { kind: 'pulse', loop: true },
  },
  {
    id: 'spin',
    labelKey: 'spin',
    properties: ['rotation'],
    thumbnail: { kind: 'spin', loop: true },
  },
  {
    id: 'micro-shake',
    labelKey: 'microShake',
    properties: ['x', 'y', 'rotation'],
    thumbnail: { kind: 'micro-shake', loop: true },
  },
]
