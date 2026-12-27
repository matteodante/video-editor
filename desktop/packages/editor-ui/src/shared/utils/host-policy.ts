import type { HostNetworkPolicy } from '@editor/host-bridge'

const OFFLINE_WORKER = 'local-models-only'

export function offlineOnly(): boolean {
  // Dedicated workers have no preload. Their creator sets the policy before module evaluation.
  return typeof window === 'undefined'
    ? typeof self !== 'undefined' && self.name === OFFLINE_WORKER
    : window.editorHost?.networkPolicy?.offlineOnly === true
}

export function modelWorkerOptions(): WorkerOptions | undefined {
  return offlineOnly() ? { name: OFFLINE_WORKER } : undefined
}

type OptionalFeature = 'kokoro-tts' | 'moss-tts' | 'supertonic-tts' | 'musicgen' | 'clap'
  | 'lottie-online' | 'url-media-import'

export function featureEnabled(feature: OptionalFeature): boolean {
  const policy: HostNetworkPolicy | undefined = globalThis.window?.editorHost?.networkPolicy
  if (policy?.disabledOptionalFeatures?.includes(feature)) return false
  // These two engines use their own downloaders and cannot consume verified local packs.
  if (offlineOnly() && ['kokoro-tts', 'moss-tts', 'lottie-online', 'url-media-import'].includes(feature)) return false
  return feature !== 'lottie-online' || !policy?.disabledOptionalFeatures?.includes('url-media-import')
}

export function requireFeature(feature: OptionalFeature): void {
  if (!featureEnabled(feature)) throw new Error('Host policy disables ' + feature)
}

export function configureTransformers(env: Pick<typeof import('@huggingface/transformers').env,
  'useBrowserCache' | 'allowLocalModels' | 'allowRemoteModels' | 'localModelPath'>): void {
  const offline = offlineOnly()
  env.useBrowserCache = !offline
  env.allowLocalModels = offline
  if (offline) {
    env.allowRemoteModels = false
    env.localModelPath = '/__local_models/'
  }
}
