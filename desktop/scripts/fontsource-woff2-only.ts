import type { Plugin } from 'vite-plus'

const LEGACY_WOFF_SOURCE = /,\s*url\([^)]*?\.woff\)\s*format\(\s*['"]woff['"]\s*\)/g

const FONTSOURCE_CSS_DIR = '/node_modules/@fontsource/'

function removeLegacyWoffSources(css: string): string {
  return css.replace(LEGACY_WOFF_SOURCE, '')
}

export function fontsourceWoff2Only(): Plugin {
  return {
    name: 'editor-fontsource-woff2-only',
    // Before Vite's own CSS plugin turns url() into emitted assets.
    enforce: 'pre',
    transform(code, id) {
      const normalizedId = id.replaceAll('\\', '/')
      if (!normalizedId.endsWith('.css') || !normalizedId.includes(FONTSOURCE_CSS_DIR)) {
        return null
      }
      return removeLegacyWoffSources(code)
    },
  }
}
