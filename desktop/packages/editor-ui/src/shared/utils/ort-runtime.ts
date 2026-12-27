import ortWasmLoaderUrl from 'onnxruntime-web/ort-wasm-simd-threaded.jsep.mjs?url'
import ortWasmBinaryUrl from 'onnxruntime-web/ort-wasm-simd-threaded.jsep.wasm?url'
import transformersWasmLoaderUrl from 'onnxruntime-web/ort-wasm-simd-threaded.asyncify.mjs?url'
import transformersWasmBinaryUrl from 'onnxruntime-web/ort-wasm-simd-threaded.asyncify.wasm?url'
export interface OrtWasmPaths {
  mjs: string
  wasm: string
}

function servedAsset(url: string): string {
  return new URL(url, import.meta.url).href
}

export const ORT_WASM_PATHS: OrtWasmPaths = {
  mjs: servedAsset(ortWasmLoaderUrl),
  wasm: servedAsset(ortWasmBinaryUrl),
}

/**
 * The build `@huggingface/transformers` picks by default in a browser (its
 * asyncify variant), used by the Whisper worker and the other transformers.js
 * consumers. The library's own default is a jsdelivr URL (no-cdn-ok: it names
 * the default these paths replace); setting these makes it load from this app
 * instead.
 */
export const TRANSFORMERS_WASM_PATHS: OrtWasmPaths = {
  mjs: servedAsset(transformersWasmLoaderUrl),
  wasm: servedAsset(transformersWasmBinaryUrl),
}

export type OrtModule = typeof import('onnxruntime-web')
export type OrtSession = Awaited<ReturnType<OrtModule['InferenceSession']['create']>>

let ortPromise: Promise<OrtModule> | null = null

export function getOrt(): Promise<OrtModule> {
  if (!ortPromise) {
    ortPromise = import('onnxruntime-web').then((module) => {
      module.env.wasm.wasmPaths = ORT_WASM_PATHS
      module.env.wasm.numThreads = 1
      return module
    })
  }
  return ortPromise
}
