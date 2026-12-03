import { nearestKeyframeBefore } from './mp4-keyframe-parser'

const registry = new Map<string, number[]>()

export function registerKeyframeIndex(srcUrl: string, timestamps: number[]): void {
  registry.set(srcUrl, timestamps)
}

export function clearKeyframeIndex(srcUrl?: string): void {
  if (srcUrl) {
    registry.delete(srcUrl)
  } else {
    registry.clear()
  }
}

export function getKeyframeTimestamps(srcUrl: string): number[] | undefined {
  return registry.get(srcUrl)
}

export function getAdaptiveStreamStart(
  srcUrl: string,
  targetTimestamp: number,
  marginSeconds = 0.05,
): number | null {
  const timestamps = registry.get(srcUrl)
  if (!timestamps || timestamps.length === 0) return null

  const keyframeTime = nearestKeyframeBefore(timestamps, targetTimestamp)
  if (keyframeTime === null) return null

  return Math.max(0, keyframeTime - marginSeconds)
}
