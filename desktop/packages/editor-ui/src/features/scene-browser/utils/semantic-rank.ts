import type { PaletteEntry } from '../deps/analysis'
import {
  colorBoostFor,
  paletteSimilarityBoost,
  parseColorQuery,
  type ColorBoostResult,
} from './color-boost'
import type { RankableScene, ScoredScene } from './rank'

export const SEMANTIC_MATCH_THRESHOLD = 0.3

const SEMANTIC_IMAGE_MATCH_THRESHOLD = 0.22

const SEMANTIC_TEXT_STRONG_THRESHOLD = 0.4

const SEMANTIC_IMAGE_STRONG_THRESHOLD = 0.3

export interface SemanticRankOptions {
  threshold?: number
  imageThreshold?: number
  queryImageEmbedding?: Float32Array | null
  imageEmbeddings?: Map<string, Float32Array>
  query?: string
  palettes?: Map<string, PaletteEntry[]>
  referencePalette?: PaletteEntry[] | null
}

export function cosineSimilarity(a: Float32Array, b: Float32Array): number {
  if (a.length !== b.length) return 0
  let sum = 0
  for (let i = 0; i < a.length; i += 1) {
    sum += a[i]! * b[i]!
  }
  return sum
}

export function semanticRank(
  queryEmbedding: Float32Array,
  scenes: RankableScene[],
  embeddings: Map<string, Float32Array>,
  options: SemanticRankOptions = {},
): ScoredScene[] {
  const threshold = options.threshold ?? SEMANTIC_MATCH_THRESHOLD
  const imageThreshold = options.imageThreshold ?? SEMANTIC_IMAGE_MATCH_THRESHOLD
  const queryImage = options.queryImageEmbedding ?? null
  const imageMap = options.imageEmbeddings
  const paletteMap = options.palettes
  const referencePalette = options.referencePalette ?? null

  const colorQuery = options.query
    ? parseColorQuery(options.query)
    : { colors: [], paletteOnly: false }
  const queryColors = colorQuery.colors
  const hasColorQuery = queryColors.length > 0
  const paletteOnly = !!referencePalette || colorQuery.paletteOnly

  const scored: ScoredScene[] = []
  for (const scene of scenes) {
    if (referencePalette) {
      const scenePalette = paletteMap?.get(scene.id) ?? scene.palette
      const similarity = paletteSimilarityBoost(referencePalette, scenePalette)
      if (!similarity) continue
      scored.push({
        ...scene,
        score: similarity.boost,
        matchSpans: [],
        signals: {
          ranker: 'semantic',
          paletteDistance: similarity.distance,
        },
      })
      continue
    }
    const textVector = embeddings.get(scene.id)
    const imageVector = queryImage && imageMap ? imageMap.get(scene.id) : undefined

    const textScore = textVector ? cosineSimilarity(queryEmbedding, textVector) : 0
    const imageScore = imageVector && queryImage ? cosineSimilarity(queryImage, imageVector) : 0

    let colorBoost: ColorBoostResult | null = null
    if (hasColorQuery && paletteMap) {
      colorBoost = colorBoostFor(queryColors, paletteMap.get(scene.id))
    }

    const hasTextSide = !paletteOnly && !!textVector
    const hasImageSide = !paletteOnly && !!imageVector
    const fairText = hasTextSide && textScore >= threshold
    const fairImage = hasImageSide && imageScore >= imageThreshold
    const strongText = hasTextSide && textScore >= SEMANTIC_TEXT_STRONG_THRESHOLD
    const strongImage = hasImageSide && imageScore >= SEMANTIC_IMAGE_STRONG_THRESHOLD

    let accept: boolean
    if (hasTextSide && hasImageSide) {
      accept = strongText || strongImage || (fairText && fairImage)
    } else if (hasTextSide) {
      accept = fairText
    } else if (hasImageSide) {
      accept = strongImage
    } else {
      accept = false
    }

    const textOk = accept && fairText
    const imageOk = accept && fairImage
    const colorOk = !!colorBoost
    if (!accept && !colorOk) continue

    const baseScore = Math.max(textOk ? textScore : 0, imageOk ? imageScore : 0)
    const score = colorBoost ? Math.max(baseScore, colorBoost.boost) : baseScore

    scored.push({
      ...scene,
      score,
      matchSpans: [],
      signals: {
        ranker: 'semantic',
        textScore: !paletteOnly && textVector ? textScore : undefined,
        imageScore: !paletteOnly && imageVector ? imageScore : undefined,
        colorMatch: colorBoost?.family,
      },
    })
  }
  scored.sort((a, b) => {
    if (b.score !== a.score) return b.score - a.score
    if (a.mediaFileName !== b.mediaFileName) return a.mediaFileName.localeCompare(b.mediaFileName)
    return a.timeSec - b.timeSec
  })
  return scored
}
