import type { SpeedCurve, SpeedKey } from './curve'
import type { SpeedEase, SpeedEaseSlice } from './ease'

export interface EaseFields {
  readonly ease?: SpeedEase
  readonly easeSlice?: SpeedEaseSlice
}

export function easeFieldsForWindow(curve: SpeedCurve, from: number, to: number): EaseFields {
  const { keys } = curve
  let index = -1
  for (const [candidate, key] of keys.entries()) {
    if (key.frame <= from) index = candidate
  }
  const start = keys[index]
  const end = keys[index + 1]
  if (start === undefined || end === undefined) return {}
  if (start.ease === undefined || start.ease === 'linear') return {}
  const parentLength = start.easeSlice?.length ?? end.frame - start.frame
  const offset = (start.easeSlice?.offset ?? 0) + (from - start.frame)
  const full = offset === 0 && to - from === parentLength
  if (full) {
    return start.easeSlice === undefined
      ? { ease: start.ease }
      : { ease: start.ease, easeSlice: start.easeSlice }
  }
  return {
    ease: start.ease,
    easeSlice: {
      offset,
      length: parentLength,
      from: start.easeSlice?.from ?? start.speed,
      to: start.easeSlice?.to ?? end.speed,
    },
  }
}

function sameParent(left: SpeedEaseSlice, right: SpeedEaseSlice): boolean {
  return left.length === right.length && left.from === right.from && left.to === right.to
}

export function coalesceEaseSlices(keys: readonly SpeedKey[]): SpeedKey[] {
  const merged: SpeedKey[] = []
  for (const [index, key] of keys.entries()) {
    const previous = merged[merged.length - 1]
    const isInner = index < keys.length - 1
    if (
      isInner &&
      previous !== undefined &&
      previous.ease !== undefined &&
      previous.ease === key.ease &&
      previous.easeSlice !== undefined &&
      key.easeSlice !== undefined &&
      sameParent(previous.easeSlice, key.easeSlice) &&
      previous.easeSlice.offset + (key.frame - previous.frame) === key.easeSlice.offset
    ) {
      continue
    }
    merged.push(key)
  }
  return merged.map((key, index) => {
    const next = merged[index + 1]
    const slice = key.easeSlice
    if (slice === undefined || next === undefined) return key
    if (slice.offset !== 0 || next.frame - key.frame !== slice.length) return key
    return { frame: key.frame, speed: slice.from, ease: key.ease }
  })
}

export function scaledEaseFields(
  key: SpeedKey,
  factor: number,
  speedDivisor: number,
): EaseFields {
  if (key.ease === undefined) return {}
  const slice = key.easeSlice
  if (slice === undefined) return { ease: key.ease }
  const scaleSpeed = (speed: number): number =>
    speedDivisor === 1 ? speed : Math.round((speed / speedDivisor) * 100) / 100
  return {
    ease: key.ease,
    easeSlice: {
      offset: Math.round(slice.offset * factor),
      length: Math.max(1, Math.round(slice.length * factor)),
      from: scaleSpeed(slice.from),
      to: scaleSpeed(slice.to),
    },
  }
}
