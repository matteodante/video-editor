import kokoroWasmLoaderUrl from '../../../../../../node_modules/kokoro-js/node_modules/@huggingface/transformers/dist/ort-wasm-simd-threaded.jsep.mjs?url'
import kokoroWasmBinaryUrl from '../../../../../../node_modules/kokoro-js/node_modules/@huggingface/transformers/dist/ort-wasm-simd-threaded.jsep.wasm?url'

// This engine needs its own matching WASM pair. Keep the whole dependency graph behind one build alias.
export async function loadKokoro() {
  const module = await import('kokoro-js')
  module.env.wasmPaths = {
    mjs: new URL(kokoroWasmLoaderUrl, import.meta.url).href,
    wasm: new URL(kokoroWasmBinaryUrl, import.meta.url).href,
  }
  return module
}
