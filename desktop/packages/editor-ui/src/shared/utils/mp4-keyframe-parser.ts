export function nearestKeyframeBefore(keyframeTimestamps: number[], target: number): number | null {
  if (keyframeTimestamps.length === 0) return null

  if (keyframeTimestamps[0]! > target) return null

  let lo = 0
  let hi = keyframeTimestamps.length - 1

  while (lo < hi) {
    const mid = (lo + hi + 1) >>> 1
    if (keyframeTimestamps[mid]! <= target) {
      lo = mid
    } else {
      hi = mid - 1
    }
  }

  return keyframeTimestamps[lo]!
}
