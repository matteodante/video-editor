export const DLOG_CURVE = {
  linearThreshold: 0.0078,
  slope: 6.025,
  offset: 0.0929,
  logScale: 0.256663,
  logGain: 0.9892,
  logOffset: 0.0108,
  bias: 0.584555,
  codeThreshold: 0.14,
  exponentScale: 3.89616,
  exponentOffset: 2.27752,
} as const

export const DLOG_M_CURVE = {
  p: 2.715683,
  q: 5.587935,
  b: 0.285082,
} as const

export interface Shoulder {
  readonly exposure: number
  readonly white: number
}

export const DLOG_SHOULDER: Shoulder = {
  exposure: 0.808,
  white: 4.08,
}
