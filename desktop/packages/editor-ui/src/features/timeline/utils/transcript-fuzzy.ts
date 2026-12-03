export function normalizeForSearch(text: string): string {
  return text
    .toLowerCase()
    .normalize('NFKD')
    .replace(/[̀-ͯ]/g, '')
}

function wordKey(text: string): string {
  return normalizeForSearch(text).replace(/[^\p{L}\p{N}]+/gu, '')
}

export function boundedLevenshtein(a: string, b: string, max: number): number {
  if (a === b) return 0
  const al = a.length
  const bl = b.length
  if (al === 0) return bl
  if (bl === 0) return al
  if (Math.abs(al - bl) > max) return max + 1

  let prev = Array.from({ length: bl + 1 }, (_, j) => j)
  let curr = new Array<number>(bl + 1)

  for (let i = 1; i <= al; i++) {
    curr[0] = i
    let rowMin = i
    const ac = a.charCodeAt(i - 1)
    for (let j = 1; j <= bl; j++) {
      const cost = ac === b.charCodeAt(j - 1) ? 0 : 1
      const value = Math.min((prev[j] ?? 0) + 1, (curr[j - 1] ?? 0) + 1, (prev[j - 1] ?? 0) + cost)
      curr[j] = value
      if (value < rowMin) rowMin = value
    }
    if (rowMin > max) return max + 1
    const swap = prev
    prev = curr
    curr = swap
  }
  return prev[bl] ?? max + 1
}

export function fuzzyThreshold(length: number): number {
  if (length <= 3) return 1
  if (length <= 6) return 2
  return 3
}

const MIN_FUZZY_QUERY = 3

export interface TranscriptMatchSpan {
  start: number
  end: number
}

export interface TranscriptMatchResult {
  spans: TranscriptMatchSpan[]
  approximate: boolean
}

function matchPhrase(words: readonly string[], queryWords: string[]): TranscriptMatchSpan[] {
  const keys = queryWords.map(wordKey).filter((word) => word.length > 0)
  const span = keys.length
  if (span === 0 || span > words.length) return []

  const spans: TranscriptMatchSpan[] = []
  for (let i = 0; i + span <= words.length; i++) {
    let matched = true
    for (let k = 0; k < span; k++) {
      const token = wordKey(words[i + k] ?? '')
      const needle = keys[k] ?? ''
      const ok = k < span - 1 ? token === needle : token.startsWith(needle)
      if (!ok) {
        matched = false
        break
      }
    }
    if (matched) {
      spans.push({ start: i, end: i + span - 1 })
      i += span - 1
    }
  }
  return spans
}

export function findTranscriptWordMatches(
  words: readonly string[],
  query: string,
): TranscriptMatchResult {
  const trimmed = query.trim()
  if (!trimmed) return { spans: [], approximate: false }

  const queryWords = trimmed.split(/\s+/)
  if (queryWords.length > 1) {
    return { spans: matchPhrase(words, queryWords), approximate: false }
  }

  const needle = normalizeForSearch(trimmed)
  const exact: TranscriptMatchSpan[] = []
  for (let i = 0; i < words.length; i++) {
    if (normalizeForSearch(words[i] ?? '').includes(needle)) exact.push({ start: i, end: i })
  }
  if (exact.length > 0) return { spans: exact, approximate: false }

  const key = wordKey(trimmed)
  if (key.length < MIN_FUZZY_QUERY) return { spans: [], approximate: false }

  const max = fuzzyThreshold(key.length)
  const fuzzy: TranscriptMatchSpan[] = []
  for (let i = 0; i < words.length; i++) {
    if (boundedLevenshtein(key, wordKey(words[i] ?? ''), max) <= max) {
      fuzzy.push({ start: i, end: i })
    }
  }
  return { spans: fuzzy, approximate: fuzzy.length > 0 }
}
