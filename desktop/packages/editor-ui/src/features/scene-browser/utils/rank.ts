export interface RankableScene {
  id: string
  mediaId: string
  mediaFileName: string
  timeSec: number
  text: string
  thumbRelPath?: string
  palette?: Array<{ l: number; a: number; b: number; weight: number }>
}

export interface SceneMatchSignals {
  ranker: 'keyword' | 'semantic'
  textScore?: number
  imageScore?: number
  keywordMatched?: boolean
  colorMatch?: string
  paletteDistance?: number
}

export interface ScoredScene extends RankableScene {
  score: number
  matchSpans: Array<[number, number]>
  signals: SceneMatchSignals
}

export interface RankOptions {
  threshold?: number
}

const DEFAULT_THRESHOLD = 0.25

function normalize(text: string): string {
  return text
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s]/gu, ' ')
    .replace(/\s+/g, ' ')
    .trim()
}

function trigrams(text: string): Set<string> {
  const padded = `  ${text}  `
  const set = new Set<string>()
  for (let i = 0; i < padded.length - 2; i += 1) {
    set.add(padded.slice(i, i + 3))
  }
  return set
}

function tokenTrigramSimilarity(a: string, b: string): number {
  if (a.length < 3 || b.length < 3) return 0
  const left = trigrams(a)
  const right = trigrams(b)
  let overlap = 0
  for (const tri of left) {
    if (right.has(tri)) overlap += 1
  }
  const denominator = Math.min(left.size, right.size)
  return denominator === 0 ? 0 : overlap / denominator
}

function sharesQueryPrefix(queryToken: string, captionToken: string): boolean {
  if (queryToken.length < 3) return false
  const prefixLen = Math.min(3, Math.max(2, Math.floor(queryToken.length / 2)))
  return captionToken.startsWith(queryToken.slice(0, prefixLen))
}

function bestFuzzyTokenScore(queryToken: string, captionTokens: string[]): number {
  let best = 0
  for (const captionToken of captionTokens) {
    if (!sharesQueryPrefix(queryToken, captionToken)) continue
    const similarity = tokenTrigramSimilarity(queryToken, captionToken)
    if (similarity > best) best = similarity
    if (best === 1) return 1
  }
  return best
}

function findMatchSpans(text: string, tokens: string[]): Array<[number, number]> {
  if (tokens.length === 0) return []
  const lower = text.toLowerCase()
  const raw: Array<[number, number]> = []
  for (const token of tokens) {
    if (token.length === 0) continue
    let from = 0
    while (from <= lower.length - token.length) {
      const idx = lower.indexOf(token, from)
      if (idx < 0) break
      raw.push([idx, idx + token.length])
      from = idx + token.length
    }
  }
  if (raw.length === 0) return []
  raw.sort((a, b) => a[0] - b[0])
  const merged: Array<[number, number]> = []
  for (const span of raw) {
    const last = merged[merged.length - 1]
    if (last && span[0] <= last[1]) {
      last[1] = Math.max(last[1], span[1])
    } else {
      merged.push([span[0], span[1]])
    }
  }
  return merged
}

const FUZZY_TOKEN_THRESHOLD = 0.6

function scoreScene(query: string, queryTokens: string[], scene: RankableScene): number {
  const captionNormalized = normalize(scene.text)
  if (captionNormalized.length === 0) return 0

  if (query.length > 0 && captionNormalized.includes(query)) {
    return 1
  }

  const captionTokens = captionNormalized.split(' ')
  if (queryTokens.length === 0) return 0

  let exactOrPrefix = 0
  let fuzzySum = 0
  for (const queryToken of queryTokens) {
    if (captionTokens.some((token) => token === queryToken || token.startsWith(queryToken))) {
      exactOrPrefix += 1
      fuzzySum += 1
      continue
    }
    const fuzzy = bestFuzzyTokenScore(queryToken, captionTokens)
    if (fuzzy >= FUZZY_TOKEN_THRESHOLD) {
      fuzzySum += fuzzy
    }
  }

  const tokenScore = (exactOrPrefix / queryTokens.length) * 0.9
  const fuzzyScore = (fuzzySum / queryTokens.length) * 0.8

  return Math.max(tokenScore, fuzzyScore)
}

export function rankScenes(
  query: string,
  scenes: RankableScene[],
  options: RankOptions = {},
): ScoredScene[] {
  const normalizedQuery = normalize(query)
  if (normalizedQuery.length === 0) {
    return scenes.map((scene) => ({
      ...scene,
      score: 0,
      matchSpans: [],
      signals: { ranker: 'keyword' },
    }))
  }

  const threshold = options.threshold ?? DEFAULT_THRESHOLD
  const queryTokens = normalizedQuery.split(' ').filter(Boolean)

  const scored: ScoredScene[] = []
  for (const scene of scenes) {
    const score = scoreScene(normalizedQuery, queryTokens, scene)
    if (score < threshold) continue
    scored.push({
      ...scene,
      score,
      matchSpans: findMatchSpans(scene.text, queryTokens),
      signals: { ranker: 'keyword', keywordMatched: true },
    })
  }

  scored.sort((a, b) => {
    if (b.score !== a.score) return b.score - a.score
    if (a.mediaFileName !== b.mediaFileName) return a.mediaFileName.localeCompare(b.mediaFileName)
    return a.timeSec - b.timeSec
  })
  return scored
}
