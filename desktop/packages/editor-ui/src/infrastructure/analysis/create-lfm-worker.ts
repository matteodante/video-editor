import LfmSceneWorker from './lfm-scene-worker.ts?worker'

export function createLfmSceneWorker(): Worker {
  return new LfmSceneWorker()
}
