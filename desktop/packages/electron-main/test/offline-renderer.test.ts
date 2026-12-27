import { readFile } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { afterEach, expect, it, vi } from 'vitest'
import { LottieRenderer } from '@/infrastructure/lottie/lottie-frame-provider'
import { mediaLibraryService } from '@/features/media-library/services/media-library-service'

afterEach(() => {
  vi.unstubAllGlobals()
})

it('renders local animation data with the packaged WASM and blocks remote fallback requests', async () => {
  vi.stubGlobal('window', { editorHost: { networkPolicy: { offlineOnly: true } } })
  vi.stubGlobal('location', new URL('editor://app/'))
  const wasm = createRequire(import.meta.url).resolve('@lottiefiles/dotlottie-web/dotlottie-player.wasm')
  const network = vi.fn(async (input: string) => {
    if (!String(input).endsWith('dotlottie-player.wasm') || /^https?:/.test(input)) throw new Error('external request')
    return new Response(await readFile(wasm), { headers: { 'Content-Type': 'application/wasm' } })
  })
  vi.stubGlobal('fetch', network)
  const putImageData = vi.fn()
  const canvas = {
    width: 8, height: 8,
    getContext: () => ({ putImageData, createImageData: () => ({ data: new Uint8ClampedArray(256) }) }),
  } as unknown as HTMLCanvasElement
  const data = JSON.stringify({ v: '5.7.0', fr: 30, ip: 0, op: 30, w: 8, h: 8, assets: [], layers: [
    { ty: 1, ind: 1, sw: 8, sh: 8, sc: '#ff0000', ip: 0, op: 30, st: 0,
      ks: { o: { k: 100 }, p: { k: [0, 0] }, a: { k: [0, 0] }, s: { k: [100, 100] }, r: { k: 0 } } },
  ] })
  const renderer = new LottieRenderer({ canvas, data })
  try {
    await renderer.ready
    expect(renderer.isLoaded).toBe(true)
    renderer.renderFrame(3)
    expect(putImageData).toHaveBeenCalled()
    await expect(globalThis.fetch('https://example.org/dotlottie-player.wasm')).rejects.toThrow('Offline')
    expect(network).toHaveBeenCalledTimes(1)
  } finally {
    renderer.destroy()
  }
})

it.each([true, false])('rejects remote media and Lottie imports before fetch, offline=%s', async (offlineOnly) => {
  const disabledOptionalFeatures = offlineOnly ? [] : ['url-media-import']
  vi.stubGlobal('window', { editorHost: { networkPolicy: { offlineOnly, disabledOptionalFeatures } } })
  const network = vi.fn(async () => { throw new Error('external request') })
  vi.stubGlobal('fetch', network)
  await expect(mediaLibraryService.importMediaFromUrl('https://example.org/video.mp4', 'p')).rejects.toThrow('policy')
  await expect(mediaLibraryService.importLottieFromUrl('https://example.org/animation.json', 'p')).rejects.toThrow('policy')
  expect(network).not.toHaveBeenCalled()
})
