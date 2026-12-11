import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog'
import { useSessionStore } from '@/features/editor/deps/timeline-store'

export function SessionRecoveryDialog() {
  const { t } = useTranslation()
  const pendingRecovery = useSessionStore((s) => s.pendingRecovery)
  const recoverPendingJournal = useSessionStore((s) => s.recoverPendingJournal)
  const discardPendingJournal = useSessionStore((s) => s.discardPendingJournal)
  const [busy, setBusy] = useState(false)
  const [errorMessage, setErrorMessage] = useState<string | null>(null)

  if (!pendingRecovery) return null

  const handleDiscard = async () => {
    if (busy) return
    setBusy(true)
    setErrorMessage(null)
    try {
      await discardPendingJournal()
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err))
    } finally {
      setBusy(false)
    }
  }

  const handleRecover = async () => {
    if (busy) return
    setBusy(true)
    setErrorMessage(null)
    try {
      await recoverPendingJournal()
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : String(err))
    } finally {
      setBusy(false)
    }
  }

  return (
    <AlertDialog open>
      <AlertDialogContent data-testid="crash-recovery-dialog">
        <AlertDialogHeader>
          <AlertDialogTitle>{t('editor.recovery.title')}</AlertDialogTitle>
          <AlertDialogDescription>
            {t('editor.recovery.description', { count: pendingRecovery.status.entryCount })}
          </AlertDialogDescription>
          {errorMessage ? (
            <p
              role="alert"
              data-testid="crash-recovery-error"
              className="mt-2 rounded border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive"
            >
              {errorMessage}
            </p>
          ) : null}
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel
            data-testid="crash-recovery-discard"
            disabled={busy}
            onClick={(event) => {
              event.preventDefault()
              void handleDiscard()
            }}
          >
            {t('editor.recovery.discard')}
          </AlertDialogCancel>
          <AlertDialogAction
            data-testid="crash-recovery-recover"
            disabled={busy}
            onClick={(event) => {
              event.preventDefault()
              void handleRecover()
            }}
          >
            {t('editor.recovery.recover')}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}
