import { defineConfig } from 'vite-plus'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'
import { fileURLToPath } from 'node:url'
import { fontsourceWoff2Only } from '../../scripts/fontsource-woff2-only'

const editorUiSrc = fileURLToPath(new URL('../../packages/editor-ui/src', import.meta.url))
const hostBridgeSrc = fileURLToPath(new URL('../../packages/host-bridge/src/index.ts', import.meta.url))
const editorUiPublic = fileURLToPath(new URL('../../packages/editor-ui/public', import.meta.url))

export default defineConfig({
  base: '/',
  publicDir: editorUiPublic,
  plugins: [fontsourceWoff2Only(), react(), tailwindcss()],
  resolve: {
    alias: {
      '@': editorUiSrc,
      '@editor/ui': fileURLToPath(new URL('../../packages/editor-ui/src/index.ts', import.meta.url)),
      '@editor/host-bridge': hostBridgeSrc,
    },
    dedupe: ['react', 'react-dom'],
  },
  worker: {
    format: 'es',
    plugins: () => [fontsourceWoff2Only()],
  },
  build: {
    target: 'esnext',
    outDir: 'dist/ui',
    emptyOutDir: true,
    sourcemap: false,
    reportCompressedSize: false,
    chunkSizeWarningLimit: 1200,
    rollupOptions: {
      output: {
        manualChunks: (id) => {
          const norm = id.replaceAll('\\', '/')
          if (norm.endsWith('/shared/logging/logger.ts')) return 'core-logger'
          if (norm.includes('/node_modules/react-dom/') || norm.includes('/node_modules/react/')) return 'react-vendor'
          return undefined
        },
      },
    },
  },
})
