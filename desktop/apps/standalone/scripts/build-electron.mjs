import { createRequire } from 'node:module'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const here = path.dirname(fileURLToPath(import.meta.url))
const appDir = path.resolve(here, '..')
const desktopDir = path.resolve(appDir, '../..')
const distDir = path.join(appDir, 'dist')
const esbuild = createRequire(path.join(desktopDir, 'package.json'))('esbuild')

const common = {
  bundle: true,
  logLevel: 'warning',
  sourcemap: 'inline',
  platform: 'node',
  format: 'cjs',
  target: 'node24',
  external: ['electron'],
}

esbuild.buildSync({ ...common, entryPoints: [path.join(appDir, 'electron/main.ts')], outfile: path.join(distDir, 'main.cjs') })
esbuild.buildSync({ ...common, entryPoints: [path.join(appDir, 'electron/preload.ts')], outfile: path.join(distDir, 'preload.cjs') })
esbuild.buildSync({
  ...common,
  entryPoints: [path.join(desktopDir, 'packages/electron-main/src/engine-worker.ts')],
  outfile: path.join(distDir, 'engine-worker.cjs'),
})
esbuild.buildSync({
  ...common,
  external: ['electron', '@huggingface/transformers', 'onnxruntime-node', 'sharp'],
  entryPoints: [path.join(desktopDir, 'packages/electron-main/src/ai-worker.ts')],
  outfile: path.join(distDir, 'ai-worker.cjs'),
})
console.log('standalone: electron shell built into dist/')
