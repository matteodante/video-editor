import { useEffect, useRef } from 'react'
import { isRevisionConflictError } from '@editor/host-bridge'
import { toast } from 'sonner'
import { useSettingsStore } from '@/features/editor/deps/settings'
import {
  TimelineSaveAbortedError,
  TimelineTransactionActiveError,
} from '@/features/editor/deps/timeline-store'
import { createLogger } from '@/shared/logging/logger'
import { i18n } from '@/i18n'

const logger = createLogger('AutoSave')

interface UseAutoSaveOptions {
  isDirty: boolean
  onSave: () => Promise<void>
  enabled?: boolean
}

export async function runAutoSaveAttempt(
  onSave: () => Promise<void>,
  autoSaveInterval: number,
): Promise<void> {
  const event = logger.startEvent('save')
  event.set('interval_min', autoSaveInterval)

  try {
    await onSave()
    event.success()
  } catch (error) {
    if (error instanceof TimelineSaveAbortedError) {
      event.set('aborted', true)
      return
    }
    if (error instanceof TimelineTransactionActiveError) {
      event.set('deferred', true)
      return
    }
    if (isRevisionConflictError(error)) {
      event.set('conflict', true)
      return
    }
    event.failure(error)
    toast.error(i18n.t('editor.autoSave.failed'))
  }
}

export function useAutoSave({ isDirty, onSave, enabled = true }: UseAutoSaveOptions) {
  const autoSaveInterval = useSettingsStore((s) => s.autoSaveInterval)
  const isSavingRef = useRef(false)

  useEffect(() => {
    if (autoSaveInterval === 0 || !enabled) {
      return
    }

    const intervalMs = autoSaveInterval * 60 * 1000

    let idleCallbackId: number | undefined

    const intervalId = setInterval(() => {
      if (!isDirty || isSavingRef.current) {
        return
      }

      idleCallbackId = requestIdleCallback(
        async () => {
          if (isSavingRef.current) return
          isSavingRef.current = true
          try {
            await runAutoSaveAttempt(onSave, autoSaveInterval)
          } finally {
            isSavingRef.current = false
          }
        },
        { timeout: 10_000 },
      )
    }, intervalMs)

    return () => {
      clearInterval(intervalId)
      if (idleCallbackId !== undefined) cancelIdleCallback(idleCallbackId)
    }
  }, [autoSaveInterval, isDirty, onSave, enabled])
}
