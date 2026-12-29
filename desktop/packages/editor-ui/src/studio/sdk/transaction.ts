/**
 * Wraps a synchronous edit sequence in one Rust `Session` transaction with rollback on error.
 */

import { useSessionStore } from '@/features/timeline/stores/session-store'
import { StudioError } from './errors'

export interface TransactionResult<T> {
  value: T
}

function toStudioError(error: unknown): StudioError {
  if (error instanceof StudioError) return error
  const message = error instanceof Error ? error.message : String(error)
  if (
    error !== null &&
    typeof error === 'object' &&
    'kind' in error &&
    ((error as { kind?: unknown }).kind === 'engine_refusal' ||
      (error as { kind?: unknown }).kind === 'revision_conflict')
  ) {
    return new StudioError({ code: 'CONFLICT', message })
  }
  return new StudioError({ code: 'INTERNAL', message })
}

export function transaction<T>(label: string, fn: () => T): TransactionResult<T> {
  const tx = useSessionStore.getState().openTransaction(`sdk:${label}`, { kind: 'sync' })
  try {
    const value = fn()
    tx.commit({ type: label })
    return { value }
  } catch (error) {
    tx.rollback()
    throw toStudioError(error)
  }
}
