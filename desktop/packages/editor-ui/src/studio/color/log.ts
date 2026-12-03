import { DLOG_CURVE, DLOG_M_CURVE } from './profiles'

function clampCode(value: number): number {
  return Math.min(Math.max(value, 0), 1)
}

export function encodeDLog(linear: number): number {
  const value = Math.max(linear, 0)
  if (value <= DLOG_CURVE.linearThreshold) {
    return DLOG_CURVE.slope * value + DLOG_CURVE.offset
  }
  return (
    DLOG_CURVE.logScale * Math.log10(DLOG_CURVE.logGain * value + DLOG_CURVE.logOffset) +
    DLOG_CURVE.bias
  )
}

export function decodeDLog(code: number): number {
  const value = clampCode(code)
  if (value <= DLOG_CURVE.codeThreshold) {
    return (value - DLOG_CURVE.offset) / DLOG_CURVE.slope
  }
  return (
    (10 ** (DLOG_CURVE.exponentScale * value - DLOG_CURVE.exponentOffset) - DLOG_CURVE.logOffset) /
    DLOG_CURVE.logGain
  )
}

export function decodeDLogM(code: number): number {
  const value = clampCode(code)
  const { p, q, b } = DLOG_M_CURVE
  return (value ** p - b * value ** q) / (1 - b)
}

export function encodeDLogM(linear: number): number {
  if (linear <= 0) {
    return 0
  }
  if (linear >= 1) {
    return 1
  }
  let low = 0
  let high = 1
  for (let step = 0; step < 60; step += 1) {
    const middle = (low + high) / 2
    if (decodeDLogM(middle) < linear) {
      low = middle
    } else {
      high = middle
    }
  }
  return (low + high) / 2
}
