export type TransitionType = 'crossfade'

export type TransitionCategory =
  | 'basic'
  | 'dissolve'
  | 'motion'
  | 'wipe'
  | 'slide'
  | 'flip'
  | 'mask'
  | 'iris'
  | 'shape'
  | 'light'
  | 'chromatic'
  | 'custom'

export type BuiltinTransitionPresentation =
  | 'fade'
  | 'barnDoor'
  | 'wipe'
  | 'slide'
  | 'split'
  | 'flip'
  | 'clockWipe'
  | 'iris'
  | 'dissolve'
  | 'additiveDissolve'
  | 'blurDissolve'
  | 'dipToColorDissolve'
  | 'nonAdditiveDissolve'
  | 'smoothCut'
  | 'sparkles'
  | 'glitch'
  | 'pixelate'
  | 'chromatic'
  | 'radialBlur'
  | 'liquidDistort'
  | 'lensWarpZoom'
  | 'lightLeakBurn'
  | 'filmGateSlip'
  | 'arrowIris'
  | 'crossIris'
  | 'diamondIris'
  | 'eyeIris'
  | 'hexagonIris'
  | 'ovalIris'
  | 'pentagonIris'
  | 'squareIris'
  | 'triangleIris'
  | 'boxShape'
  | 'heartShape'
  | 'starShape'
  | 'triangleLeftShape'
  | 'triangleRightShape'
  | 'bandWipe'
  | 'centerWipe'
  | 'edgeWipe'
  | 'radialWipe'
  | 'spiralWipe'
  | 'venetianBlindWipe'
  | 'xWipe'

export type TransitionPresentation = BuiltinTransitionPresentation | (string & {})

export type WipeDirection = 'from-left' | 'from-right' | 'from-top' | 'from-bottom'

export type SlideDirection = 'from-left' | 'from-right' | 'from-top' | 'from-bottom'

export type FlipDirection = 'from-left' | 'from-right' | 'from-top' | 'from-bottom'

export type TransitionTiming = 'linear' | 'ease-in' | 'ease-out' | 'ease-in-out' | 'cubic-bezier'

export interface BezierPoints {
  x1: number
  y1: number
  x2: number
  y2: number
}

export interface Transition {
  id: string
  type: TransitionType
  presentation: TransitionPresentation
  timing: TransitionTiming
  leftClipId: string
  rightClipId: string
  trackId: string
  durationInFrames: number
  direction?: WipeDirection | SlideDirection | FlipDirection
  alignment?: number
  bezierPoints?: BezierPoints
  presetId?: string
  properties?: Record<string, unknown>
  createdAt?: number
  lastModifiedAt?: number
}

export type TransitionBreakageReason =
  | 'clip_deleted'
  | 'not_adjacent'
  | 'not_overlapping'
  | 'cross_track'
  | 'invalid_duration'
  | 'invalid_type'
  | 'insufficient_handle'

export interface TransitionBreakage {
  transitionId: string
  transition: Transition
  reason: TransitionBreakageReason
  message: string
  affectedClipIds: string[]
}

export interface TransitionRepairResult {
  valid: Transition[]
  repaired: Array<{ original: Transition; repaired: Transition; action: string }>
  broken: TransitionBreakage[]
}

export interface ClipTransitionIndex {
  outgoing?: Transition
  incoming?: Transition
}

interface TransitionConfig {
  label: string
  description: string
  defaultDuration: number
  minDuration: number
  maxDuration: number
}

export const TRANSITION_CONFIGS: Record<TransitionType, TransitionConfig> = {
  crossfade: {
    label: 'Crossfade',
    description: 'Smooth opacity blend between clips',
    defaultDuration: 30,
    minDuration: 30,
    maxDuration: 90,
  },
}

export interface TransitionDefinition {
  id: string
  label: string
  description: string
  category: TransitionCategory
  icon: string
  hasDirection: boolean
  directions?: Array<WipeDirection | SlideDirection | FlipDirection>
  supportedTimings: TransitionTiming[]
  defaultDuration: number
  minDuration: number
  maxDuration: number
  requiresWebGL?: boolean
  parameters?: TransitionParameterDefinition[]
}

export type TransitionParameterType = 'number' | 'color'

export interface TransitionParameterDefinition {
  key: string
  label: string
  type: TransitionParameterType
  defaultValue: number | [number, number, number]
  min?: number
  max?: number
  step?: number
  unit?: string
  description?: string
  valueFormat?: 'rgb-array'
}

export interface PresentationConfig {
  id: TransitionPresentation
  label: string
  description: string
  icon: string
  category: TransitionCategory
  direction?: WipeDirection | SlideDirection | FlipDirection
  directions?: Array<WipeDirection | SlideDirection | FlipDirection>
  defaultDirection?: WipeDirection | SlideDirection | FlipDirection
}

export interface CanAddTransitionResult {
  canAdd: boolean
  reason?: string
  leftHandle?: number
  rightHandle?: number
}
