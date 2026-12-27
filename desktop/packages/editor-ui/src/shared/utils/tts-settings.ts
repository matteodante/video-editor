import { featureEnabled } from '@/shared/utils/host-policy'
const TTS_ENGINE_STORAGE_KEY = 'editor:ttsEngine'
export type StoredTtsEngine = 'kokoro' | 'moss' | 'supertonic'

const ENGINES: StoredTtsEngine[] = ['kokoro', 'moss', 'supertonic']

export function hasTtsEngine(): boolean {
  return ENGINES.some((engine) => featureEnabled(`${engine}-tts`))
}

function isStoredTtsEngine(value: string): value is StoredTtsEngine {
  return value === 'kokoro' || value === 'moss' || value === 'supertonic'
}

export function getStoredTtsEngine(): StoredTtsEngine {
  const fallback = ENGINES.find((engine) => featureEnabled(`${engine}-tts`)) ?? 'kokoro'
  try {
    const value = localStorage.getItem(TTS_ENGINE_STORAGE_KEY)
    return value && isStoredTtsEngine(value) && featureEnabled(`${value}-tts`) ? value : fallback
  } catch {
    return fallback
  }
}

export function setStoredTtsEngine(engine: StoredTtsEngine): void {
  try {
    localStorage.setItem(TTS_ENGINE_STORAGE_KEY, engine)
  } catch {
    // ignore persistence failures
  }
}
