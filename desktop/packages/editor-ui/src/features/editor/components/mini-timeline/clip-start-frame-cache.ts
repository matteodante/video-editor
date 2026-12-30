import { clipSourceOffsetSeconds, drawnSourceSeconds } from '@/studio/speed'
import type { MiniFilmTileClip } from './types'

const MAX_CACHE_ENTRIES = 256
const TILE_WIDTH = 160
const TILE_HEIGHT = 90

const tileUrlCache = new Map<string, string>()
const inFlight = new Map<string, Promise<string | null>>()

// Match the timeline filmstrip's source mapping. A reverse clip starts one
// source frame before its exclusive out point, irrespective of playback speed.
export function clipStartFrameRange(
  clip: MiniFilmTileClip,
  projectFps: number,
  mediaDuration: number,
  mediaFps: number,
) {
  const fps = Math.max(1, projectFps)
  const sourceFps = clip.sourceFps || mediaFps || fps
  const frameSeconds = mediaDuration > 0 && clip.sourceDuration
    ? mediaDuration / clip.sourceDuration
    : 1 / sourceFps
  const effectiveStart = Math.max(0, (clip.sourceStart ?? 0) * frameSeconds + clip.trimStartFrames / fps)
  const sourceOffsetAt = clipSourceOffsetSeconds({ ...clip, sourceFps }, fps)
  const forward = (clipSeconds: number) => drawnSourceSeconds({
    clipSeconds, effectiveStart, effectiveEnd: effectiveStart,
    speed: clip.speed ?? 1, isReversed: false, sourceOffsetAt,
  })
  const end = clip.sourceEnd === undefined
    ? forward(clip.durationInFrames / fps)
    : clip.sourceEnd * frameSeconds
  const sourceDurationSeconds = mediaDuration > 0 ? mediaDuration : (clip.sourceDuration
    ? clip.sourceDuration * frameSeconds
    : end)
  const clipEndSeconds = Math.min(end, sourceDurationSeconds)
  const startSeconds = clip.isReversed
    ? Math.max(effectiveStart, clipEndSeconds - frameSeconds)
    : forward(0)
  return { startSeconds, clipEndSeconds, sourceDurationSeconds }
}

export function resolveClipStartTileTimestamp(
  startSeconds: number,
  sourceDurationSeconds: number,
  clipEndSeconds = sourceDurationSeconds,
): number {
  const start = Number.isFinite(startSeconds) ? Math.max(0, startSeconds) : 0
  const end = Math.min(
    sourceDurationSeconds > 0 ? sourceDurationSeconds : Infinity,
    clipEndSeconds > 0 ? clipEndSeconds : Infinity,
  )
  if (start >= end) return Math.max(0, end - 0.01)
  const quantized = Math.max(start, Math.ceil(start * 20 - 1e-9) / 20)
  // There may be no 50 ms grid point inside a single mounted frame.
  return quantized < end ? quantized : start
}

// Native filmstrip paths contain only the supplied id, time and dimensions.
// Give a relink its own directory so a late decode cannot overwrite the new tile.
export function clipFrameSourceKey(mediaId: string, diskPath: string, revision: string): string {
  const source = JSON.stringify([diskPath, revision])
  let hash = 0x811c9dc5
  for (let i = 0; i < source.length; i++) {
    hash = Math.imul(hash ^ source.charCodeAt(i), 0x01000193)
  }
  return `${mediaId}-${(hash >>> 0).toString(16)}`
}

/**
 * Picks a 1 fps fallback index inside `[startSeconds, clipEndSeconds]` whenever
 * possible instead of flooring up to 1 s before a trimmed clip's real start.
 */
export function pickFallbackStartFrameIndex(
  startSeconds: number,
  clipEndSeconds: number,
  sourceDurationSeconds: number,
): number {
  const safeStart = Math.max(0, Number.isFinite(startSeconds) ? startSeconds : 0)
  const maxIndex = Math.max(0, Math.ceil(Math.max(0, sourceDurationSeconds)) - 1)
  const ceiled = Math.ceil(safeStart)
  if (ceiled <= maxIndex && (clipEndSeconds <= safeStart || ceiled < clipEndSeconds)) {
    return ceiled
  }
  return Math.min(maxIndex, Math.floor(safeStart))
}

export async function getExactClipStartFrameUrl(
  mediaId: string,
  diskPath: string,
  startSeconds: number,
  sourceDurationSeconds: number,
  clipEndSeconds = sourceDurationSeconds,
  revision = '',
): Promise<string | null> {
  const mediaBridge = typeof window !== 'undefined' ? window.editorHost?.media : undefined
  if (!mediaBridge?.extractFilmstrip || !diskPath) return null

  const ts = resolveClipStartTileTimestamp(startSeconds, sourceDurationSeconds, clipEndSeconds)
  const sourceKey = clipFrameSourceKey(mediaId, diskPath, revision)
  const cacheKey = `${sourceKey}:${ts}`
  const cached = tileUrlCache.get(cacheKey)
  if (cached) {
    tileUrlCache.delete(cacheKey)
    tileUrlCache.set(cacheKey, cached)
    return cached
  }

  const pending = inFlight.get(cacheKey)
  if (pending) return pending

  const job = (async (): Promise<string | null> => {
    try {
      const tiles = await mediaBridge.extractFilmstrip(
        sourceKey,
        diskPath,
        [ts],
        TILE_WIDTH,
        TILE_HEIGHT,
      )
      const url = tiles[0]?.url ?? null
      if (url) {
        if (tileUrlCache.size >= MAX_CACHE_ENTRIES) {
          const oldest = tileUrlCache.keys().next().value
          if (oldest !== undefined) tileUrlCache.delete(oldest)
        }
        tileUrlCache.set(cacheKey, url)
      }
      return url
    } catch {
      return null
    } finally {
      inFlight.delete(cacheKey)
    }
  })()

  inFlight.set(cacheKey, job)
  return job
}

export function clearClipStartFrameCache(): void {
  tileUrlCache.clear()
  inFlight.clear()
}
