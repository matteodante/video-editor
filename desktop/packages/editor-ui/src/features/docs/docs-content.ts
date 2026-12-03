import { useEffect, useMemo, useSyncExternalStore } from 'react'
import { useTranslation } from 'react-i18next'

export type DocCategory = 'Start' | 'Core Editing' | 'Creative Tools' | 'Output' | 'Reference'

export interface DocFigure {
  src: string
  alt: string
  caption?: string
}

export type DocBlock =
  | { kind: 'paragraph'; text: string }
  | { kind: 'list'; items: string[] }
  | { kind: 'steps'; items: string[] }
  | { kind: 'note'; tone?: 'tip' | 'warning' | 'info'; text: string }
  | { kind: 'table'; headers: string[]; rows: string[][] }
  | { kind: 'figure'; figure: DocFigure }

export interface DocSection {
  title: string
  items?: string[]
  blocks?: DocBlock[]
}

export interface DocPage {
  slug: string
  title: string
  description: string
  category: DocCategory
  sections: DocSection[]
  related?: string[]
}

export interface DocPageContent extends DocPage {
  order: number
}

type DocPageModule = { default: DocPageContent }

const pageModules = import.meta.glob<DocPageModule>('./pages/*.ts', { eager: true })

const orderedDocPageContent = Object.values(pageModules)
  .map((module) => module.default)
  .sort((a, b) => a.order - b.order)

export const DOC_PAGES: DocPage[] = orderedDocPageContent.map(({ order: _order, ...page }) => page)

export const DOC_GROUPS: DocCategory[] = [
  'Start',
  'Core Editing',
  'Creative Tools',
  'Output',
  'Reference',
]

export function getDocPage(slug: string): DocPage | undefined {
  return DOC_PAGES.find((page) => page.slug === slug)
}

const translatedLoaders = import.meta.glob<DocPageModule>('./pages/*/*.ts')

const loadersByLanguage = new Map<string, Array<() => Promise<DocPageModule>>>()
for (const [path, loader] of Object.entries(translatedLoaders)) {
  const code = /^\.\/pages\/([^/]+)\//.exec(path)?.[1]
  if (!code) continue
  const list = loadersByLanguage.get(code) ?? []
  list.push(loader)
  loadersByLanguage.set(code, list)
}

const loadedLanguages = new Map<string, Map<string, DocPage>>()
const pendingLanguages = new Map<string, Promise<void>>()
const listeners = new Set<() => void>()
let version = 0

function emitChange() {
  version += 1
  for (const listener of listeners) listener()
}

function subscribeDocsLanguages(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

function getDocsLanguagesVersion(): number {
  return version
}

export function loadDocsLanguage(code: string): Promise<void> {
  const loaders = loadersByLanguage.get(code)
  if (!loaders) return Promise.resolve()
  const pending = pendingLanguages.get(code)
  if (pending) return pending

  const promise = Promise.all(loaders.map((load) => load()))
    .then((modules) => {
      const pages = new Map<string, DocPage>()
      for (const { default: content } of modules) {
        const { order: _order, ...page } = content
        pages.set(page.slug, page)
      }
      loadedLanguages.set(code, pages)
      emitChange()
    })
    .catch(() => {
      pendingLanguages.delete(code)
    })
  pendingLanguages.set(code, promise)
  return promise
}

export function mergeDocPages(english: DocPage[], translated?: Map<string, DocPage>): DocPage[] {
  if (!translated) return english
  return english.map((page) => translated.get(page.slug) ?? page)
}

export function docPagesFor(code: string): DocPage[] {
  return mergeDocPages(DOC_PAGES, loadedLanguages.get(code))
}

export function useDocPages(): DocPage[] {
  const { i18n } = useTranslation()
  const code = i18n.resolvedLanguage ?? 'en'
  useEffect(() => {
    void loadDocsLanguage(code)
  }, [code])
  const loadedVersion = useSyncExternalStore(subscribeDocsLanguages, getDocsLanguagesVersion)
  // eslint-disable-next-line react-hooks/exhaustive-deps -- loadedVersion is the cache key for the loaded pages
  return useMemo(() => docPagesFor(code), [code, loadedVersion])
}

export function useDocPage(slug: string): DocPage | undefined {
  return useDocPages().find((page) => page.slug === slug)
}
