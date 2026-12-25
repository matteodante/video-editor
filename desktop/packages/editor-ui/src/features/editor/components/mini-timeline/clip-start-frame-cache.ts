const MAX_CACHE_ENTRIES = 256
const TILE_WIDTH = 160
const TILE_HEIGHT = 90

const tileUrlCache = new Map<string, string>()
const inFlight = new Map<string, Promise<string | null>>()

/**
 * Quantizes a trimmed clip's start time to a 50ms grid while keeping it at or
 * after the real start (never flooring up to 1 s earlier into a black leader).
 */
export function resolveClipStartTileTimestamp(
  startSeconds: number,
  sourceDurationSeconds: number,
): number {
  const safeStart = Number.isFinite(startSeconds) ? Math.max(0, startSeconds) : 0
  const maxTs =
    Number.isFinite(sourceDurationSeconds) && sourceDurationSeconds > 0
      ? Math.max(0, sourceDurationSeconds - 0.01)
      : safeStart
  const clamped = Math.min(safeStart, maxTs)
  const quantized = Math.ceil(clamped * 20 - 1e-9) / 20
  return Math.min(Math.max(0, quantized), maxTs)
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
): Promise<string | null> {
  const mediaBridge = typeof window !== 'undefined' ? window.editorHost?.media : undefined
  if (!mediaBridge?.extractFilmstrip || !diskPath) return null

  const ts = resolveClipStartTileTimestamp(startSeconds, sourceDurationSeconds)
  const cacheKey = `${mediaId}:${Math.round(ts * 1000)}`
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
        mediaId,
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
