export interface SourceRange {
  start: number
  end: number
}

const EPSILON = 1e-4

export function normalizeRanges(ranges: readonly SourceRange[]): SourceRange[] {
  const valid = ranges
    .filter((range) => range.end - range.start > EPSILON)
    .toSorted((a, b) => a.start - b.start)

  const out: SourceRange[] = []
  for (const range of valid) {
    const last = out[out.length - 1]
    if (last && range.start <= last.end + EPSILON) {
      last.end = Math.max(last.end, range.end)
    } else {
      out.push({ start: range.start, end: range.end })
    }
  }
  return out
}

export function unionRanges(a: readonly SourceRange[], b: readonly SourceRange[]): SourceRange[] {
  return normalizeRanges([...a, ...b])
}

export function subtractRanges(
  base: readonly SourceRange[],
  cut: readonly SourceRange[],
): SourceRange[] {
  const cuts = normalizeRanges(cut)
  let result = normalizeRanges(base)

  for (const hole of cuts) {
    const next: SourceRange[] = []
    for (const range of result) {
      if (hole.end <= range.start || hole.start >= range.end) {
        next.push(range)
        continue
      }
      if (hole.start > range.start) next.push({ start: range.start, end: hole.start })
      if (hole.end < range.end) next.push({ start: hole.end, end: range.end })
    }
    result = next
  }
  return normalizeRanges(result)
}

export function overlapFraction(
  start: number,
  end: number,
  ranges: readonly SourceRange[],
): number {
  const length = end - start
  if (length <= 0) return 0
  let covered = 0
  for (const range of ranges) {
    const lo = Math.max(start, range.start)
    const hi = Math.min(end, range.end)
    if (hi > lo) covered += hi - lo
  }
  return covered / length
}

export function isSpanIgnored(
  start: number,
  end: number,
  ranges: readonly SourceRange[] | undefined,
  threshold = 0.5,
): boolean {
  if (!ranges || ranges.length === 0) return false
  return overlapFraction(start, end, ranges) >= threshold
}

export function totalRangeSeconds(ranges: readonly SourceRange[]): number {
  return normalizeRanges(ranges).reduce((sum, range) => sum + (range.end - range.start), 0)
}
