export function isGifUrl(url: string): boolean {
  if (!url) return false
  const lowerUrl = url.toLowerCase()
  return lowerUrl.endsWith('.gif') || lowerUrl.includes('.gif')
}

export function isWebpUrl(url: string): boolean {
  if (!url) return false
  const lowerUrl = url.toLowerCase()
  return lowerUrl.endsWith('.webp') || lowerUrl.includes('.webp')
}

export function isItemEnabled(item: { enabled?: boolean } | null | undefined): boolean {
  return item?.enabled !== false
}

export interface TimeRemapKeyframesEntryLike {
  readonly itemId?: unknown
  readonly properties?: readonly unknown[]
  readonly lanes?: readonly unknown[]
}

/** True when a single item's keyframe entry (UI `properties` or canonical 2.1 `lanes`) has `timeRemap` keys. */
export function hasTimeRemapKeyframesEntry(entry: unknown): boolean {
  if (!entry || typeof entry !== 'object') return false
  const record = entry as TimeRemapKeyframesEntryLike
  for (const list of [record.lanes, record.properties]) {
    if (!Array.isArray(list)) continue
    for (const rawProp of list) {
      if (!rawProp || typeof rawProp !== 'object') continue
      const prop = rawProp as { property?: unknown; keyframes?: unknown }
      if (
        prop.property === 'timeRemap' &&
        Array.isArray(prop.keyframes) &&
        prop.keyframes.length > 0
      ) {
        return true
      }
    }
  }
  return false
}

/**
 * Canonical check for active Time Remapping on a composition item across UI keyframe records/maps
 * (`properties`) and serialized canonical 2.1 arrays (`lanes` / `properties`).
 */
export function hasActiveTimeRemap(
  item: { readonly type?: unknown; readonly id?: unknown; readonly timeRemap?: unknown } | null | undefined,
  keyframes?:
    | readonly unknown[]
    | ReadonlyMap<string, unknown>
    | Readonly<Record<string, unknown>>
    | TimeRemapKeyframesEntryLike
    | null,
): boolean {
  if (!item || item.type !== 'composition') return false
  if (item.timeRemap !== undefined) return true
  if (!keyframes) return false
  if (Array.isArray(keyframes)) {
    const itemId = item.id
    if (typeof itemId !== 'string') return false
    return keyframes.some(
      (entry) =>
        Boolean(entry) &&
        typeof entry === 'object' &&
        (entry as { itemId?: unknown }).itemId === itemId &&
        hasTimeRemapKeyframesEntry(entry),
    )
  }
  if (keyframes instanceof Map) {
    return typeof item.id === 'string' && hasTimeRemapKeyframesEntry(keyframes.get(item.id))
  }
  if ('properties' in keyframes || 'lanes' in keyframes) {
    return hasTimeRemapKeyframesEntry(keyframes)
  }
  return (
    typeof item.id === 'string' &&
    hasTimeRemapKeyframesEntry((keyframes as Record<string, unknown>)[item.id])
  )
}

export interface MediaPieceSpanLike {
  readonly jobId: string
  readonly startFrame: number
  readonly frames: number
}

export interface MediaJobRangeLike {
  readonly jobId?: string
  readonly startFrame: number
  readonly endFrame: number
}

/**
 * Resolves the active piece index covering `sourceFrame`: prefers the newest piece whose own job
 * range covers `sourceFrame`, falling back to the newest piece whose frame span covers it.
 */
export function resolveCoveringMediaPieceIndex(
  pieces: readonly MediaPieceSpanLike[],
  ranges: readonly MediaJobRangeLike[],
  sourceFrame: number,
): number | null {
  let newestCovering: number | null = null
  for (let index = pieces.length - 1; index >= 0; index--) {
    const piece = pieces[index]!
    const pieceFrame = sourceFrame - piece.startFrame
    if (pieceFrame < 0 || pieceFrame >= piece.frames) continue
    if (
      piece.jobId.length > 0 &&
      ranges.some(
        (range) =>
          range.jobId === piece.jobId &&
          range.startFrame <= sourceFrame &&
          sourceFrame < range.endFrame,
      )
    ) {
      return index
    }
    newestCovering ??= index
  }
  return newestCovering
}
