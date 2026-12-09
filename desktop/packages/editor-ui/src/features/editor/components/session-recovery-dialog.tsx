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

  if (!pendingRecovery) return null

  return (
    <AlertDialog open>
      <AlertDialogContent data-testid="crash-recovery-dialog">
        <AlertDialogHeader>
          <AlertDialogTitle>{t('editor.recovery.title')}</AlertDialogTitle>
          <AlertDialogDescription>
            {t('editor.recovery.description', { count: pendingRecovery.status.entryCount })}
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel
            data-testid="crash-recovery-discard"
            onClick={() => void discardPendingJournal()}
          >
            {t('editor.recovery.discard')}
          </AlertDialogCancel>
          <AlertDialogAction
            data-testid="crash-recovery-recover"
            onClick={() => void recoverPendingJournal()}
          >
            {t('editor.recovery.recover')}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}
