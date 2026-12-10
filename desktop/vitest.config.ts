import { createHash } from 'node:crypto'
import { readdirSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { defineConfig, type Plugin } from 'vitest/config'

const packagesDir = fileURLToPath(new URL('./packages', import.meta.url))

/**
 * `fsModuleCache` keys a transformed module by its own source, but a module that calls `import.meta.glob` also
 * depends on which files exist: add a locale partial and the cached module still lists the old set. This salts the
 * key of every such module with the names of the source files, so adding, removing or renaming one misses the cache.
 */
function globAwareModuleCache(): Plugin {
  let fileNames: string | undefined
  return {
    name: 'glob-aware-module-cache',
    configureVitest({ defineCacheKeyGenerator }) {
      defineCacheKeyGenerator(({ sourceCode }) => {
        if (!sourceCode.includes('import.meta.glob')) return undefined
        fileNames ??= createHash('sha256')
          .update(
            (readdirSync(packagesDir, { recursive: true }) as string[])
              .filter((name) => /[\\/]src[\\/]/.test(name) && !name.includes('node_modules'))
              .sort()
              .join('\n'),
          )
          .digest('hex')
        return fileNames
      })
    },
  }
}

export default defineConfig({
  plugins: [globAwareModuleCache()],
  resolve: {
    alias: {
      '@': fileURLToPath(new URL('./packages/editor-ui/src', import.meta.url)),
    },
  },
  test: {
    include: ['packages/*/src/**/*.test.{ts,tsx}', 'packages/*/test/**/*.test.ts'],
    setupFiles: ['./vitest.setup.ts'],
    fsModuleCache: true,
  },
})
