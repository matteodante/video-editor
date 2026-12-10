import { useEffect, useState } from 'react'
import type { TranscriptionModel } from '@editor/host-bridge'
import { createLogger } from '@/shared/logging/logger'
import { useTranscriptionPromptStore } from './transcription-prompts'

const logger = createLogger('TranscriptionModels')

export type TranscriptionModelsState =
  | { readonly status: 'loading' }
  | { readonly status: 'ready'; readonly models: readonly TranscriptionModel[] }
  | { readonly status: 'unavailable' }

/**
 * The models the native engine offers, read from its local model folder (no network) while `active`, and again
 * after each transcription prompt closes so a finished download shows as installed.
 */
export function useTranscriptionModels(active: boolean): TranscriptionModelsState {
  const [state, setState] = useState<TranscriptionModelsState>({ status: 'loading' })
  const promptOpen = useTranscriptionPromptStore((s) => s.prompt !== null)

  useEffect(() => {
    if (!active || promptOpen) return
    const ai = window.editorHost?.ai
    if (!ai) {
      setState({ status: 'unavailable' })
      return
    }
    let current = true
    ai.models().then(
      (models) => {
        if (current) setState({ status: 'ready', models })
      },
      (error: unknown) => {
        logger.warn('Could not list transcription models', { error })
        if (current) setState({ status: 'unavailable' })
      },
    )
    return () => {
      current = false
    }
  }, [active, promptOpen])

  return state
}
