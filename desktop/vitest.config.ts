import { fileURLToPath } from 'node:url'
import { defineConfig } from 'vitest/config'

// The packages' unit tests (`npm test`, part of `npm run check`), with the UI's `@/` alias as tsconfig.json has it.
// test/*.test.ts are node:test files, run by `node --test`.
export default defineConfig({
  resolve: {
    alias: {
      '@': fileURLToPath(new URL('./packages/editor-ui/src', import.meta.url)),
    },
  },
  test: {
    include: ['packages/*/src/**/*.test.{ts,tsx}', 'packages/*/test/**/*.test.ts'],
  },
})
