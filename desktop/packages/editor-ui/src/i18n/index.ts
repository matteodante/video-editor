import i18n from 'i18next'
import { initReactI18next } from 'react-i18next'
import LanguageDetector from 'i18next-browser-languagedetector'
import { createLogger } from '@/shared/logging/logger'
import { DEFAULT_LANGUAGE, SUPPORTED_LANGUAGE_CODES, resolveSupportedLanguage } from './languages'
import en from './locales/en.json'

const log = createLogger('i18n')

export const I18N_STORAGE_KEY = 'freecut-language'

type LocaleTree = Record<string, unknown>

const enBase: LocaleTree = en as LocaleTree

const lazyBaseLocaleModules = import.meta.glob<{ default: LocaleTree }>([
  './locales/*.json',
  '!./locales/en.json',
])

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function deepMerge(target: Record<string, unknown>, source: Record<string, unknown>): void {
  for (const [key, value] of Object.entries(source)) {
    const existing = target[key]
    if (isPlainObject(existing) && isPlainObject(value)) {
      deepMerge(existing, value)
    } else {
      target[key] = value
    }
  }
}

function normalizePartialSlice(path: string, slice: LocaleTree): LocaleTree {
  if (path.endsWith('/effects.json') && !isPlainObject(slice.effects)) {
    return { effects: slice }
  }

  return slice
}

const enPartialModules = import.meta.glob<{ default: LocaleTree }>('./locales/partials/en/*.json', {
  eager: true,
})

const lazyPartialModules = import.meta.glob<{ default: LocaleTree }>([
  './locales/partials/*/*.json',
  '!./locales/partials/en/*.json',
])

const enMerged: LocaleTree = structuredClone(enBase)
for (const [path, mod] of Object.entries(enPartialModules).sort(([a], [b]) => a.localeCompare(b))) {
  deepMerge(enMerged, normalizePartialSlice(path, mod.default ?? {}))
}

const resources = {
  [DEFAULT_LANGUAGE]: {
    translation: enMerged,
  },
}

const i18nInitPromise = i18n
  .use(LanguageDetector)
  .use(initReactI18next)
  .init({
    resources,
    fallbackLng: DEFAULT_LANGUAGE,
    supportedLngs: SUPPORTED_LANGUAGE_CODES as string[],
    load: 'currentOnly',
    interpolation: {
      escapeValue: false,
    },
    detection: {
      order: ['localStorage', 'navigator'],
      lookupLocalStorage: I18N_STORAGE_KEY,
      caches: ['localStorage'],
      convertDetectedLanguage: resolveSupportedLanguage,
    },
    returnEmptyString: false,
  })
  .catch((err) => {
    log.error('Failed to initialize i18n', err)
  })

function syncDocumentLanguage(lng: string): void {
  if (typeof document === 'undefined') return
  const resolved = resolveSupportedLanguage(lng)
  document.documentElement.lang = resolved === 'zh' ? 'zh-Hans' : resolved
}

syncDocumentLanguage(i18n.resolvedLanguage ?? i18n.language ?? DEFAULT_LANGUAGE)
i18n.on('languageChanged', syncDocumentLanguage)

const loadedLanguages = new Set<string>([DEFAULT_LANGUAGE])
const loadedBaseTrees = new Map<string, LocaleTree>([
  [DEFAULT_LANGUAGE, structuredClone(enMerged)],
])
let activeI18nOverrides: Readonly<Record<string, LocaleTree>> = {}

function replaceObjectContents(target: LocaleTree, source: LocaleTree): void {
  for (const key of Object.keys(target)) {
    delete target[key]
  }
  Object.assign(target, source)
}

export function applyI18nOverrides(
  overrides?: Readonly<Record<string, Record<string, unknown>>>,
): void {
  activeI18nOverrides = overrides ?? {}
  for (const lang of loadedLanguages) {
    const base = loadedBaseTrees.get(lang)
    if (!base) continue
    const rebuilt = structuredClone(base)
    const patch = activeI18nOverrides[lang]
    if (patch) {
      deepMerge(rebuilt, patch)
    }
    if (lang === DEFAULT_LANGUAGE) {
      replaceObjectContents(enMerged, rebuilt)
    }
    if (i18n.hasResourceBundle(lang, 'translation')) {
      i18n.removeResourceBundle(lang, 'translation')
    }
    i18n.addResourceBundle(lang, 'translation', rebuilt, false, true)
  }
}

export async function loadLanguageResources(lang: string): Promise<void> {
  const resolved = resolveSupportedLanguage(lang)
  if (loadedLanguages.has(resolved)) return
  const baseLoader = lazyBaseLocaleModules[`./locales/${resolved}.json`]
  const tree: LocaleTree = baseLoader
    ? structuredClone((await baseLoader()).default ?? {})
    : {}
  const prefix = `./locales/partials/${resolved}/`
  const entries = Object.entries(lazyPartialModules)
    .filter(([path]) => path.startsWith(prefix))
    .sort(([a], [b]) => a.localeCompare(b))
  for (const [path, loader] of entries) {
    const mod = await loader()
    deepMerge(tree, normalizePartialSlice(path, mod.default ?? {}))
  }
  loadedBaseTrees.set(resolved, structuredClone(tree))
  const override = activeI18nOverrides[resolved]
  if (override) {
    deepMerge(tree, override)
  }
  i18n.addResourceBundle(resolved, 'translation', tree, false, true)
  loadedLanguages.add(resolved)
}

export async function changeAppLanguage(lang: string): Promise<void> {
  const resolved = resolveSupportedLanguage(lang)
  await loadLanguageResources(resolved)
  await i18n.changeLanguage(resolved)
}

export const i18nReady: Promise<void> = (async () => {
  await i18nInitPromise
  const persistedLanguage =
    typeof localStorage === 'undefined' ? null : localStorage.getItem(I18N_STORAGE_KEY)
  const detectedLanguage = typeof navigator === 'undefined' ? DEFAULT_LANGUAGE : navigator.language
  const initial = resolveSupportedLanguage(
    persistedLanguage ?? detectedLanguage,
  )
  if (initial !== DEFAULT_LANGUAGE) {
    await loadLanguageResources(initial)
    await i18n.changeLanguage(initial)
  } else {
    syncDocumentLanguage(DEFAULT_LANGUAGE)
  }
})().catch((err) => {
  log.error('Failed to preload language resources', err)
})

export { i18n }
export default i18n
