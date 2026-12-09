import GemmaSceneWorker from './gemma-scene-worker.ts?worker'

export function createGemmaSceneWorker(): Worker {
  return new GemmaSceneWorker()
}
