export type TextSelectorMode =
  | 'add'
  | 'subtract'
  | 'intersect'
  | 'min'
  | 'max'
  | 'difference'

export type TextSelectorBasis =
  | 'characters'
  | 'charactersExcludingSpaces'
  | 'words'
  | 'lines'

export type TextRangeUnits = 'percent' | 'index'

export type TextRangeShape =
  | 'square'
  | 'rampUp'
  | 'rampDown'
  | 'triangle'
  | 'round'
  | 'smooth'

export interface TextRangeSelector {
  type: 'range'
  id: string
  mode: TextSelectorMode
  basedOn: TextSelectorBasis
  units: TextRangeUnits
  start: number
  end: number
  offset: number
  shape: TextRangeShape
  smoothness: number
  easeHigh: number
  easeLow: number
  randomizeOrder: boolean
  randomSeed: number
  amount: number
}

export interface TextWigglySelector {
  type: 'wiggly'
  id: string
  mode: TextSelectorMode
  basedOn: TextSelectorBasis
  maxAmount: number
  minAmount: number
  wigglesPerSecond: number
  correlation: number
  temporalPhase: number
  spatialPhase: number
  lockDimensions: boolean
  randomSeed: number
}

export type TextSelector = TextRangeSelector | TextWigglySelector

export interface TextAnimatorProperties {
  position?: [number, number]
  scale?: [number, number]
  rotation?: number
  skew?: number
  skewAxis?: number
  tracking?: number
  fillColor?: string
  strokeColor?: string
  opacity?: number
  blur?: number
}

export type TextAnimatorPropertyKey = keyof TextAnimatorProperties

export interface TextAnimator {
  id: string
  name: string
  enabled: boolean
  properties: TextAnimatorProperties
  selectors: TextSelector[]
}

export interface TextPathVertex {
  position: [number, number]
  inHandle: [number, number]
  outHandle: [number, number]
}

export interface TextPath {
  vertices: TextPathVertex[]
  closed: boolean
  reversed: boolean
  perpendicular: boolean
  forceAlignment: boolean
  firstMargin: number
  lastMargin: number
}
