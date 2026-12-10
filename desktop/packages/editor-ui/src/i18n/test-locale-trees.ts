import i18next, { type TFunction } from 'i18next'

/**
 * Locale trees for tests that check translations language by language. It runs the merge
 * `./index.ts` runs (base file, then partials in path order) over its own eager globs, and
 * translates with no English fallback, so a missing key reads as missing.
 */

type Tree = Record<string, unknown>

const baseLocales = import.meta.glob<{ default: Tree }>('./locales/*.json', { eager: true })
const partialLocales = import.meta.glob<{ default: Tree }>('./locales/partials/*/*.json', {
  eager: true,
})

function isTree(value: unknown): value is Tree {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function deepMerge(target: Tree, source: Tree): void {
  for (const [key, value] of Object.entries(source)) {
    const existing = target[key]
    if (isTree(existing) && isTree(value)) deepMerge(existing, value)
    else target[key] = value
  }
}

export function localeTree(lang: string): Tree {
  const tree: Tree = structuredClone(baseLocales[`./locales/${lang}.json`]?.default ?? {})
  const prefix = `./locales/partials/${lang}/`
  for (const [path, mod] of Object.entries(partialLocales)
    .filter(([path]) => path.startsWith(prefix))
    .sort(([a], [b]) => a.localeCompare(b))) {
    const slice = mod.default
    deepMerge(tree, path.endsWith('/effects.json') && !isTree(slice.effects) ? { effects: slice } : slice)
  }
  return tree
}

export function localeTranslator(lang: string): TFunction {
  const instance = i18next.createInstance()
  void instance.init({
    lng: lang,
    fallbackLng: false,
    initAsync: false,
    resources: { [lang]: { translation: localeTree(lang) } },
    interpolation: { escapeValue: false },
  })
  return instance.t
}
