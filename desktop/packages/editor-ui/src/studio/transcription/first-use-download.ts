import { formatBytes } from '@/shared/utils/format-utils'
import { pickTranscriptionModel } from '@/shared/utils/whisper-settings'
import { useSettingsStore } from '@/features/media-library/deps/settings-contract'

export interface PendingTranscriptionDownload {
  modelLabel: string
  sizeLabel: string
}

/**
 * The speech model a transcription would ask to download first, or null when it is installed or the desktop engine
 * is absent. Reads the engine's model list only; nothing touches the network.
 */
export async function getPendingDefaultTranscriptionDownload(): Promise<PendingTranscriptionDownload | null> {
  const ai = globalThis.window?.editorHost?.ai
  if (!ai) return null
  const model = pickTranscriptionModel(await ai.models(), useSettingsStore.getState().defaultWhisperModel)
  if (!model || model.installed) return null
  return { modelLabel: model.label, sizeLabel: formatBytes(model.downloadBytes) }
}
