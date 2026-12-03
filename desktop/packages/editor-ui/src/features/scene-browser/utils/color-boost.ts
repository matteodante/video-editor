import { deltaE2000, type LabColor, type PaletteEntry } from '../deps/analysis'

export interface ColorBoostResult {
  boost: number
  family: string
  deltaE: number
  matched: PaletteEntry
}

const MAX_BOOST = 0.18
const ZERO_BOOST_DELTA_E = 30

function boostFromDeltaE(deltaE: number, weight: number): number {
  if (deltaE >= ZERO_BOOST_DELTA_E) return 0
  const linear = (ZERO_BOOST_DELTA_E - deltaE) / ZERO_BOOST_DELTA_E
  const weightFactor = Math.min(1, weight / 0.2)
  return MAX_BOOST * linear * weightFactor
}

const CHROMATIC_FAMILIES = new Set([
  'red',
  'orange',
  'yellow',
  'green',
  'teal',
  'blue',
  'purple',
  'pink',
  'coral',
])

const MIN_ENTRY_CHROMA = 15

const MAX_HUE_DELTA_DEG = 45

function labHueDeg(a: number, b: number): number {
  const deg = (Math.atan2(b, a) * 180) / Math.PI
  return deg < 0 ? deg + 360 : deg
}

function labChroma(a: number, b: number): number {
  return Math.sqrt(a * a + b * b)
}

function hueDelta(h1: number, h2: number): number {
  const diff = Math.abs(h1 - h2) % 360
  return diff > 180 ? 360 - diff : diff
}

function paletteEntryCompatibleWithFamily(
  family: ColorFamilyDefinition,
  entry: PaletteEntry,
): boolean {
  if (!CHROMATIC_FAMILIES.has(family.family)) return true
  if (labChroma(entry.a, entry.b) < MIN_ENTRY_CHROMA) return false
  const familyHue = labHueDeg(family.lab.a, family.lab.b)
  const entryHue = labHueDeg(entry.a, entry.b)
  return hueDelta(familyHue, entryHue) <= MAX_HUE_DELTA_DEG
}

export interface ColorFamilyDefinition {
  family: string
  lab: LabColor
  synonyms: string[]
}

export interface ParsedColorQuery {
  colors: ColorFamilyDefinition[]
  paletteOnly: boolean
}

const COLOR_FAMILIES: ColorFamilyDefinition[] = [
  {
    family: 'red',
    lab: { l: 53, a: 70, b: 50 },
    synonyms: ['red', 'crimson', 'scarlet', 'maroon', 'ruby', 'burgundy'],
  },
  {
    family: 'orange',
    lab: { l: 65, a: 40, b: 65 },
    synonyms: ['orange', 'amber', 'tangerine', 'peach', 'apricot'],
  },
  {
    family: 'yellow',
    lab: { l: 90, a: -5, b: 80 },
    synonyms: ['yellow', 'golden', 'gold', 'mustard', 'lemon'],
  },
  {
    family: 'green',
    lab: { l: 60, a: -55, b: 50 },
    synonyms: ['green', 'emerald', 'lime', 'olive', 'forest', 'mint', 'sage'],
  },
  {
    family: 'teal',
    lab: { l: 60, a: -40, b: -15 },
    synonyms: ['teal', 'turquoise', 'cyan', 'aqua'],
  },
  {
    family: 'blue',
    lab: { l: 40, a: 15, b: -60 },
    synonyms: ['blue', 'navy', 'azure', 'cobalt', 'indigo', 'sapphire'],
  },
  {
    family: 'purple',
    lab: { l: 40, a: 50, b: -45 },
    synonyms: ['purple', 'violet', 'magenta', 'lavender', 'plum', 'lilac'],
  },
  { family: 'pink', lab: { l: 70, a: 50, b: -8 }, synonyms: ['pink', 'rose', 'fuchsia'] },
  { family: 'coral', lab: { l: 68, a: 45, b: 25 }, synonyms: ['coral', 'salmon'] },
  {
    family: 'brown',
    lab: { l: 40, a: 15, b: 35 },
    synonyms: ['brown', 'tan', 'beige', 'chocolate', 'khaki', 'sepia'],
  },
  {
    family: 'white',
    lab: { l: 95, a: 0, b: 0 },
    synonyms: ['white', 'ivory', 'cream', 'snow', 'pearl'],
  },
  {
    family: 'black',
    lab: { l: 10, a: 0, b: 0 },
    synonyms: ['black', 'ebony', 'charcoal', 'midnight', 'onyx'],
  },
  {
    family: 'gray',
    lab: { l: 55, a: 0, b: 0 },
    synonyms: ['gray', 'grey', 'silver', 'slate', 'ash'],
  },
]

const SYNONYM_TO_FAMILY = new Map<string, ColorFamilyDefinition>()
for (const def of COLOR_FAMILIES) {
  for (const synonym of def.synonyms) SYNONYM_TO_FAMILY.set(synonym, def)
}

const COLOR_INTENT_TOKENS = new Set([
  'color',
  'colors',
  'palette',
  'palettes',
  'tint',
  'tints',
  'tone',
  'tones',
  'hue',
  'hues',
  'grade',
  'graded',
  'grading',
  'dominant',
  'swatch',
  'swatches',
])

const COLOR_QUERY_FILLER_TOKENS = new Set([
  'a',
  'an',
  'the',
  'and',
  'or',
  'of',
  'with',
  'in',
  'on',
  'at',
  'to',
  'for',
  'from',
  'by',
  'show',
  'find',
  'me',
  'shot',
  'shots',
  'scene',
  'scenes',
  'clip',
  'clips',
  'frame',
  'frames',
  'image',
  'images',
  'video',
  'videos',
  'please',
])

function tokenize(text: string): string[] {
  return text
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s]/gu, ' ')
    .split(/\s+/)
    .filter(Boolean)
}

export function parseColorQuery(query: string): ParsedColorQuery {
  const tokens = tokenize(query)
  const explicitIntent = tokens.some((token) => COLOR_INTENT_TOKENS.has(token))
  const seen = new Set<string>()
  const colors: ColorFamilyDefinition[] = []
  for (const token of tokens) {
    const def = SYNONYM_TO_FAMILY.get(token)
    if (def && !seen.has(def.family)) {
      seen.add(def.family)
      colors.push(def)
    }
  }

  const allTokensAreColors =
    tokens.length > 0 && tokens.every((token) => SYNONYM_TO_FAMILY.has(token))
  if (allTokensAreColors) {
    return { colors, paletteOnly: true }
  }

  if (!explicitIntent || colors.length === 0) {
    return { colors: [], paletteOnly: false }
  }

  const paletteOnly = !tokens.some(
    (token) =>
      !COLOR_INTENT_TOKENS.has(token) &&
      !COLOR_QUERY_FILLER_TOKENS.has(token) &&
      !SYNONYM_TO_FAMILY.has(token),
  )

  return { colors, paletteOnly }
}

export function extractQueryColors(query: string): ColorFamilyDefinition[] {
  return parseColorQuery(query).colors
}

export function colorBoostFor(
  queryColors: ColorFamilyDefinition[],
  palette: PaletteEntry[] | undefined,
): ColorBoostResult | null {
  if (queryColors.length === 0 || !palette || palette.length === 0) return null

  let best: ColorBoostResult | null = null
  for (const query of queryColors) {
    for (const entry of palette) {
      if (!paletteEntryCompatibleWithFamily(query, entry)) continue
      const distance = deltaE2000(query.lab, { l: entry.l, a: entry.a, b: entry.b })
      const boost = boostFromDeltaE(distance, entry.weight)
      if (boost <= 0) continue
      if (!best || boost > best.boost) {
        best = { boost, family: query.family, deltaE: distance, matched: entry }
      }
    }
  }
  return best
}

export function nearestColorFamily(entry: LabColor): string | null {
  let bestFamily: string | null = null
  let bestDistance = Number.POSITIVE_INFINITY
  for (const def of COLOR_FAMILIES) {
    const distance = deltaE2000(def.lab, entry)
    if (distance < bestDistance) {
      bestDistance = distance
      bestFamily = def.family
    }
  }
  return bestDistance < ZERO_BOOST_DELTA_E ? bestFamily : null
}

export function palettePairDistance(a: PaletteEntry[], b: PaletteEntry[]): number {
  if (a.length === 0 || b.length === 0) return Number.POSITIVE_INFINITY
  const forward = greedyDirectionalDistance(a, b)
  const reverse = greedyDirectionalDistance(b, a)
  if (!Number.isFinite(forward) || !Number.isFinite(reverse)) {
    return Number.POSITIVE_INFINITY
  }
  return (forward + reverse) / 2
}

function greedyDirectionalDistance(source: PaletteEntry[], target: PaletteEntry[]): number {
  let totalWeight = 0
  let totalWeighted = 0
  for (const s of source) {
    let best = Number.POSITIVE_INFINITY
    for (const t of target) {
      const d = deltaE2000({ l: s.l, a: s.a, b: s.b }, { l: t.l, a: t.a, b: t.b })
      if (d < best) best = d
    }
    if (!Number.isFinite(best)) continue
    totalWeighted += best * s.weight
    totalWeight += s.weight
  }
  if (totalWeight <= 0) return Number.POSITIVE_INFINITY
  return totalWeighted / totalWeight
}

export interface PaletteSimilarityResult {
  boost: number
  distance: number
}

export function paletteSimilarityBoost(
  reference: PaletteEntry[] | undefined,
  candidate: PaletteEntry[] | undefined,
): PaletteSimilarityResult | null {
  if (!reference || !candidate) return null
  const distance = palettePairDistance(reference, candidate)
  if (!Number.isFinite(distance) || distance >= ZERO_BOOST_DELTA_E) return null
  const linear = (ZERO_BOOST_DELTA_E - distance) / ZERO_BOOST_DELTA_E
  return { boost: MAX_BOOST * linear, distance }
}
