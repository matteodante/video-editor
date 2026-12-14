import { DEFAULT_TEXT_FONT_FAMILY, FONT_CATALOG, type FontCatalogEntry } from './font-catalog'
import { CATALOG_FONT_SOURCES } from '@/studio/fonts/catalog-fonts'

export const FONT_WEIGHT_MAP: Record<string, number> = {
  normal: 400,
  medium: 500,
  semibold: 600,
  bold: 700,
}

interface FontConfig {
  family: string
  weights: readonly number[]
}

const FONT_CONFIGS = new Map<string, FontConfig>()

function normalizeWeights(weights: readonly number[]): number[] {
  const uniqueWeights = [...new Set(weights)]
    .filter((weight) => Number.isFinite(weight) && weight > 0)
    .sort((a, b) => a - b)

  return uniqueWeights.length > 0 ? uniqueWeights : [400]
}

function toConfigEntry(family: string, weights: readonly number[]): FontConfig {
  return {
    family,
    weights: normalizeWeights(weights),
  }
}

function registerFont(
  fontKey: string,
  cssFamilyOrWeights: string | readonly number[] = fontKey,
  weights: readonly number[] = [400],
): void {
  if (typeof cssFamilyOrWeights === 'string') {
    FONT_CONFIGS.set(fontKey, toConfigEntry(cssFamilyOrWeights, weights))
    return
  }

  FONT_CONFIGS.set(fontKey, toConfigEntry(fontKey, cssFamilyOrWeights))
}

function registerFontCatalog(catalog: readonly FontCatalogEntry[]): void {
  for (const font of catalog) {
    registerFont(font.value, font.family, font.weights)
  }
}

function getFontConfig(fontName: string): FontConfig {
  const existing = FONT_CONFIGS.get(fontName)
  if (existing) {
    return existing
  }

  const fallback = toConfigEntry(fontName, [400])
  FONT_CONFIGS.set(fontName, fallback)
  return fallback
}

registerFontCatalog(FONT_CATALOG)

async function importBundledFaces(fontName: string, weights: readonly number[]): Promise<void> {
  if (typeof document === 'undefined') {
    return
  }

  const bundled = CATALOG_FONT_SOURCES.get(fontName)
  if (!bundled) {
    return
  }

  await Promise.all(weights.map((weight) => bundled.weights.get(weight)?.()))
}

export async function ensureFontsLoaded(
  fontNames: readonly string[],
  weights: readonly number[] = [400],
): Promise<void> {
  if (fontNames.length === 0 || typeof document === 'undefined' || !document.fonts) {
    return
  }

  const uniqueFonts = [...new Set(fontNames.map((name) => name.trim() || DEFAULT_TEXT_FONT_FAMILY))]

  await Promise.all(
    uniqueFonts.map((fontName) => {
      const config = getFontConfig(fontName)
      const weightsToLoad = weights.length > 0 ? weights : config.weights
      return importBundledFaces(fontName, weightsToLoad)
    }),
  )

  await Promise.all(
    uniqueFonts.flatMap((fontName) => {
      const config = getFontConfig(fontName)
      const family = config.family
      const weightsToLoad = weights.length > 0 ? weights : config.weights
      return weightsToLoad.map((weight) =>
        document.fonts.load(`${weight} 16px "${family}"`, 'BESbswy'),
      )
    }),
  )
}

