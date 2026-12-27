import assert from 'node:assert/strict'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { build } from 'vite'
import { optionalAi, optionalAiPublicFilter } from '../scripts/optional-ai.mjs'

test('optional engine exclusions keep the host public directory and strip the full Kokoro dependency tree', async () => {
  const src = fileURLToPath(new URL('../packages/editor-ui/src', import.meta.url))
  const disabled = ['kokoro-tts', 'moss-tts']
  const plugin = optionalAi(disabled)
  assert.equal(plugin.config({ publicDir: 'host/public' }), undefined)
  assert.deepEqual(plugin.config({ publicDir: fileURLToPath(new URL('../packages/editor-ui/public', import.meta.url)) }), { publicDir: false })
  assert.equal(optionalAiPublicFilter(disabled)('editor-ui/public/moss-tts/runtime.js'), false)
  assert.equal(optionalAiPublicFilter(disabled)('editor-ui\\public\\moss-tts'), false)
  assert.equal(optionalAiPublicFilter([])('editor-ui/public/moss-tts/runtime.js'), true)
  const modules = new Set<string>()
  await build({
    configFile: false,
    logLevel: 'error',
    publicDir: false,
    plugins: [plugin, {
      name: 'check-exclusions',
      moduleParsed(info) { modules.add(info.id.replaceAll('\\', '/')) },
    }],
    resolve: { alias: { '@': src } },
    build: {
      write: false,
      lib: { entry: src + '/features/editor/services/kokoro-tts-service.ts', formats: ['es'] },
    },
  })
  assert.ok([...modules].some((id) => id.includes('editor:disabled-kokoro')))
  assert.deepEqual([...modules].filter((id) => /kokoro-runtime|kokoro-js|phonemizer|espeak-ng/.test(id)), [])
})
