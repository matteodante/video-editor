import { modelWorkerOptions } from '@/shared/utils/host-policy'
import ClipWorker from './clip-worker.ts?worker'

export function createClipWorker(): Worker {
  return new ClipWorker(modelWorkerOptions())
}
