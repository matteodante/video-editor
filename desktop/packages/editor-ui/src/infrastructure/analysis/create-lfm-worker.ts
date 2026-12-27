import { modelWorkerOptions } from '@/shared/utils/host-policy'
import LfmSceneWorker from './lfm-scene-worker.ts?worker'

export function createLfmSceneWorker(): Worker {
  return new LfmSceneWorker(modelWorkerOptions())
}
