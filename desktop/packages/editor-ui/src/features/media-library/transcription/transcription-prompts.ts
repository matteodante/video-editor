import { create } from 'zustand'
import type { AiBridge, MemoryReservation, TranscriptionModel } from '@editor/host-bridge'
import { i18n } from '@/i18n'
import {
  classifyTranscriptionError,
  type TranscriptionFailure,
} from '@/shared/utils/native-transcript'

export type ModelDownloadOutcome =
  | { readonly kind: 'installed' }
  | { readonly kind: 'declined' }
  | { readonly kind: 'failed'; readonly error: unknown }

export interface ModelDownloadPrompt {
  readonly kind: 'download'
  readonly model: TranscriptionModel
  readonly phase: 'confirm' | 'downloading' | 'failed'
  readonly receivedBytes: number
  readonly totalBytes: number
  readonly failure: TranscriptionFailure | null
}

export interface OverBudgetPrompt extends MemoryReservation {
  readonly kind: 'over-budget'
  readonly fileName: string
}

export type TranscriptionPrompt = ModelDownloadPrompt | OverBudgetPrompt

interface TranscriptionPromptState {
  readonly prompt: TranscriptionPrompt | null
  /** The mounted hosts in mount order; the first one renders the prompt. */
  readonly hosts: readonly number[]
}

/** The one prompt on screen; `TranscriptionPromptHost` renders it and calls the actions below. */
export const useTranscriptionPromptStore = create<TranscriptionPromptState>(() => ({
  prompt: null,
  hosts: [],
}))

type Pending =
  | {
      readonly kind: 'download'
      readonly ai: AiBridge
      readonly resolve: (outcome: ModelDownloadOutcome) => void
      lastError: unknown
    }
  | { readonly kind: 'over-budget'; readonly resolve: (proceed: boolean) => void }

let pending: Pending | null = null
let queue: Promise<unknown> = Promise.resolve()
let nextHostId = 1

/** Called by each mounted host; returns its id and its unregister function. */
export function registerTranscriptionPromptHost(): { id: number; unregister: () => void } {
  const id = nextHostId++
  useTranscriptionPromptStore.setState((state) => ({ hosts: [...state.hosts, id] }))
  return {
    id,
    unregister: () =>
      useTranscriptionPromptStore.setState((state) => ({
        hosts: state.hosts.filter((host) => host !== id),
      })),
  }
}

/** Shows prompts one after another, so a second job never replaces the one the user is answering. */
function enqueue<T>(show: () => Promise<T>): Promise<T> {
  if (useTranscriptionPromptStore.getState().hosts.length === 0) {
    return Promise.reject(new Error(i18n.t('transcription.errors.noPromptHost')))
  }
  const next = queue.then(show, show)
  queue = next.catch(() => undefined)
  return next
}

function settle(): Pending | null {
  const current = pending
  pending = null
  useTranscriptionPromptStore.setState({ prompt: null })
  return current
}

function setDownload(patch: Partial<ModelDownloadPrompt>): void {
  useTranscriptionPromptStore.setState(({ prompt }) =>
    prompt?.kind === 'download' ? { prompt: { ...prompt, ...patch } } : {},
  )
}

/**
 * Asks before the model's first download and downloads it only after the user clicks Download. Resolves when the
 * model is installed, the user declines or cancels, or the user closes the prompt after a failed download.
 */
export function askToDownloadModel(ai: AiBridge, model: TranscriptionModel): Promise<ModelDownloadOutcome> {
  return enqueue(
    () =>
      new Promise<ModelDownloadOutcome>((resolve) => {
        pending = { kind: 'download', ai, resolve, lastError: null }
        useTranscriptionPromptStore.setState({
          prompt: {
            kind: 'download',
            model,
            phase: 'confirm',
            receivedBytes: 0,
            totalBytes: model.downloadBytes,
            failure: null,
          },
        })
      }),
  )
}

/** Asks whether to transcribe although the memory budget cannot grant the reservation. */
export function askToTranscribeOverBudget(fileName: string, reservation: MemoryReservation): Promise<boolean> {
  return enqueue(
    () =>
      new Promise<boolean>((resolve) => {
        pending = { kind: 'over-budget', resolve }
        useTranscriptionPromptStore.setState({
          prompt: { kind: 'over-budget', fileName, ...reservation },
        })
      }),
  )
}

/** The Download (or Try again) button: the only place a model download starts. */
export async function startModelDownload(): Promise<void> {
  const current = pending
  const prompt = useTranscriptionPromptStore.getState().prompt
  if (current?.kind !== 'download' || prompt?.kind !== 'download' || prompt.phase === 'downloading') return
  setDownload({ phase: 'downloading', receivedBytes: 0, failure: null })
  try {
    await current.ai.downloadModel(prompt.model.id, (progress) => {
      if (pending === current) {
        setDownload({ receivedBytes: progress.receivedBytes, totalBytes: progress.totalBytes })
      }
    })
    if (pending === current) settle()
    current.resolve({ kind: 'installed' })
  } catch (error) {
    const failure = classifyTranscriptionError(error)
    if (failure.kind === 'download-cancelled') {
      if (pending === current) settle()
      current.resolve({ kind: 'declined' })
      return
    }
    if (pending !== current) return
    current.lastError = error
    setDownload({ phase: 'failed', failure })
  }
}

/** Cancel or Close on the download prompt: declines, stops a running download, or gives up after a failure. */
export function closeModelDownloadPrompt(): void {
  const current = pending
  const prompt = useTranscriptionPromptStore.getState().prompt
  if (current?.kind !== 'download' || prompt?.kind !== 'download') return
  if (prompt.phase === 'downloading') {
    void current.ai.cancelModelDownload(prompt.model.id)
    return
  }
  settle()
  current.resolve(
    prompt.phase === 'failed' ? { kind: 'failed', error: current.lastError } : { kind: 'declined' },
  )
}

export function answerOverBudget(proceed: boolean): void {
  const current = pending
  if (current?.kind !== 'over-budget') return
  settle()
  current.resolve(proceed)
}

/** Withdraws the open prompt when its job is cancelled elsewhere (the Stop button, the SDK). */
export function withdrawTranscriptionPrompt(): void {
  const current = pending
  const prompt = useTranscriptionPromptStore.getState().prompt
  if (!current || !prompt) return
  if (current.kind === 'download' && prompt.kind === 'download' && prompt.phase === 'downloading') {
    void current.ai.cancelModelDownload(prompt.model.id)
    return
  }
  settle()
  if (current.kind === 'download') current.resolve({ kind: 'declined' })
  else current.resolve(false)
}
