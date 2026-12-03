import type { TextMotionUnit } from '@/types/text-motion'

export interface TextUnitSegmentation {
  lineUnitIndices: (number | null)[][]
  unitCount: number
}

const WHITESPACE_RE = /\s/u

function isWhitespaceChar(char: string): boolean {
  return WHITESPACE_RE.test(char)
}

let cachedSegmenter: Intl.Segmenter | null = null
let cachedSegmenterCtor: typeof Intl.Segmenter | undefined
function getWordSegmenter(): Intl.Segmenter | null {
  const ctor = typeof Intl !== 'undefined' ? Intl.Segmenter : undefined
  if (typeof ctor !== 'function') return null
  if (ctor !== cachedSegmenterCtor) {
    cachedSegmenterCtor = ctor
    cachedSegmenter = new ctor(undefined, { granularity: 'word' })
  }
  return cachedSegmenter
}

function segmentLineWords(
  line: string,
  segmenter: Intl.Segmenter,
  nextUnit: number,
): { indices: (number | null)[]; nextUnit: number } {
  const indices: (number | null)[] = []
  let lastUnitOnLine: number | null = null
  let pending: number[] = []

  for (const segment of segmenter.segment(line)) {
    if (segment.isWordLike) {
      const unit = nextUnit++
      for (const position of pending) indices[position] = unit
      pending = []
      lastUnitOnLine = unit
      const codePoints = Array.from(segment.segment).length
      for (let i = 0; i < codePoints; i++) indices.push(unit)
      continue
    }
    for (const char of segment.segment) {
      if (isWhitespaceChar(char)) {
        indices.push(null)
      } else if (lastUnitOnLine !== null) {
        indices.push(lastUnitOnLine)
      } else {
        pending.push(indices.length)
        indices.push(null)
      }
    }
  }

  if (pending.length > 0) {
    const unit = nextUnit++
    for (const position of pending) indices[position] = unit
  }

  return { indices, nextUnit }
}

function segmentLineWordsFallback(
  line: string,
  nextUnit: number,
): { indices: (number | null)[]; nextUnit: number } {
  const indices: (number | null)[] = []
  let inWord = false
  for (const char of line) {
    if (isWhitespaceChar(char)) {
      indices.push(null)
      inWord = false
    } else {
      if (!inWord) {
        inWord = true
        nextUnit++
      }
      indices.push(nextUnit - 1)
    }
  }
  return { indices, nextUnit }
}

export function segmentTextUnits(
  lineTexts: readonly string[],
  unit: TextMotionUnit,
): TextUnitSegmentation {
  const lineUnitIndices: (number | null)[][] = []

  if (unit === 'whole-clip') {
    lineTexts.forEach((line) => {
      lineUnitIndices.push(Array.from(line, (char) => (isWhitespaceChar(char) ? null : 0)))
    })
    return { lineUnitIndices, unitCount: 1 }
  }

  if (unit === 'line') {
    lineTexts.forEach((line, lineIndex) => {
      lineUnitIndices.push(Array.from(line, () => lineIndex))
    })
    return { lineUnitIndices, unitCount: lineTexts.length }
  }

  if (unit === 'character') {
    let nextUnit = 0
    for (const line of lineTexts) {
      const indices: (number | null)[] = []
      for (const char of line) {
        indices.push(isWhitespaceChar(char) ? null : nextUnit++)
      }
      lineUnitIndices.push(indices)
    }
    return { lineUnitIndices, unitCount: nextUnit }
  }

  const segmenter = getWordSegmenter()
  let nextUnit = 0
  for (const line of lineTexts) {
    const result = segmenter
      ? segmentLineWords(line, segmenter, nextUnit)
      : segmentLineWordsFallback(line, nextUnit)
    lineUnitIndices.push(result.indices)
    nextUnit = result.nextUnit
  }
  return { lineUnitIndices, unitCount: nextUnit }
}
