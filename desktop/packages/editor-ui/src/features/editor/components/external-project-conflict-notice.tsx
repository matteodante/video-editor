import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { AlertTriangle, CopyPlus, RefreshCw, Save, Trash2, X } from 'lucide-react'
import { toast } from 'sonner'
import { Button } from '@/components/ui/button'
import { useSessionStore } from '@/features/editor/deps/timeline-store'
import {
  keepLocalEditsAndSave,
  reloadExternalProjectNow,
  saveDivergentJournalAsCopy,
  useExternalProjectSyncStore,
} from '../services/external-project-sync'

interface ExternalProjectConflictBannerProps {
  readonly diskRevision: number
  readonly busy: boolean
  readonly onReload: () => void
  readonly onKeepLocal: () => void
  readonly onDismiss: () => void
}

export function ExternalProjectConflictBanner({
  diskRevision,
  busy,
  onReload,
  onKeepLocal,
  onDismiss,
}: ExternalProjectConflictBannerProps) {
  const { t } = useTranslation()

  return (
    <div
      role="alert"
      data-testid="external-project-conflict-notice"
      className="flex shrink-0 items-center gap-3 border-b border-amber-500/40 bg-amber-500/10 px-4 py-2 text-xs text-amber-100"
    >
      <AlertTriangle className="h-4 w-4 shrink-0 text-amber-400" aria-hidden />
      <div className="min-w-0 flex-1 space-y-0.5">
        <p className="font-semibold text-amber-50">{t('editor.externalSync.conflictTitle')}</p>
        <p data-testid="external-project-conflict-description">
          {t('editor.externalSync.conflictDescription', { revision: diskRevision })}
        </p>
      </div>
      <div className="flex shrink-0 items-center gap-2">
        <Button
          type="button"
          variant="outline"
          size="sm"
          data-testid="external-project-conflict-reload"
          disabled={busy}
          className="h-7 shrink-0 border-amber-500/50 bg-transparent text-amber-50 hover:bg-amber-500/20"
          onClick={onReload}
        >
          <RefreshCw className="mr-1.5 h-3.5 w-3.5" aria-hidden />
          {t('editor.externalSync.reloadFromDisk')}
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="sm"
          data-testid="external-project-conflict-keep"
          disabled={busy}
          className="h-7 shrink-0 text-amber-100 hover:bg-amber-500/20"
          onClick={onKeepLocal}
        >
          <Save className="mr-1.5 h-3.5 w-3.5" aria-hidden />
          {t('editor.externalSync.keepLocalAndSave')}
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="icon"
          data-testid="external-project-conflict-dismiss"
          disabled={busy}
          className="h-7 w-7 shrink-0 text-amber-100 hover:bg-amber-500/20"
          aria-label={t('editor.externalSync.dismiss')}
          onClick={onDismiss}
        >
          <X className="h-4 w-4" />
        </Button>
      </div>
    </div>
  )
}

interface ExternalProjectConflictNoticeProps {
  readonly projectId: string
}

export function ExternalProjectConflictNotice({ projectId }: ExternalProjectConflictNoticeProps) {
  const { t } = useTranslation()
  const conflictRevision = useExternalProjectSyncStore((s) =>
    s.status === 'conflict' && s.projectId === projectId && !s.dismissed ? s.diskRevision : null,
  )
  const divergentJournal = useSessionStore((s) =>
    s.divergentJournal && s.divergentJournal.projectId === projectId && !s.divergentJournal.dismissed
      ? s.divergentJournal
      : null,
  )
  const [busyAction, setBusyAction] = useState<'reload' | 'keep' | 'recoverCopy' | 'discardCopy' | null>(null)

  if (conflictRevision === null && divergentJournal === null) {
    return null
  }

  const handleReload = async () => {
    if (busyAction !== null) return
    setBusyAction('reload')
    try {
      const reloaded = await reloadExternalProjectNow(projectId)
      if (reloaded) {
        toast.success(t('editor.externalSync.reloaded'))
      } else {
        toast.error(t('editor.externalSync.reloadFailed'))
      }
    } catch {
      toast.error(t('editor.externalSync.reloadFailed'))
    } finally {
      setBusyAction(null)
    }
  }

  const handleKeepLocal = async () => {
    if (busyAction !== null) return
    setBusyAction('keep')
    try {
      await keepLocalEditsAndSave(projectId)
      toast.success(t('editor.editor.projectSaved'))
    } catch {
      toast.error(t('editor.editor.projectSaveFailed'))
    } finally {
      setBusyAction(null)
    }
  }

  const handleSaveRecoveredCopy = async () => {
    if (busyAction !== null) return
    setBusyAction('recoverCopy')
    try {
      const copy = await saveDivergentJournalAsCopy(projectId, t('editor.recovery.divergentCopySuffix'))
      if (copy) {
        toast.success(t('editor.recovery.divergentSaved', { name: copy.name }))
      }
    } catch {
      toast.error(t('editor.recovery.divergentSaveFailed'))
    } finally {
      setBusyAction(null)
    }
  }

  const handleDiscardDivergent = async () => {
    if (busyAction !== null) return
    setBusyAction('discardCopy')
    try {
      await useSessionStore.getState().discardDivergentJournal()
    } finally {
      setBusyAction(null)
    }
  }

  return (
    <>
      {conflictRevision !== null ? (
        <ExternalProjectConflictBanner
          diskRevision={conflictRevision}
          busy={busyAction !== null}
          onReload={() => void handleReload()}
          onKeepLocal={() => void handleKeepLocal()}
          onDismiss={() => useExternalProjectSyncStore.getState().dismissConflict(projectId)}
        />
      ) : null}
      {divergentJournal !== null ? (
        <div
          role="alert"
          data-testid="divergent-journal-recovery-notice"
          className="flex shrink-0 items-center gap-3 border-b border-amber-500/40 bg-amber-500/10 px-4 py-2 text-xs text-amber-100"
        >
          <AlertTriangle className="h-4 w-4 shrink-0 text-amber-400" aria-hidden />
          <div className="min-w-0 flex-1 space-y-0.5">
            <p className="font-semibold text-amber-50">{t('editor.recovery.divergentTitle')}</p>
            <p data-testid="divergent-journal-recovery-description">
              {t('editor.recovery.divergentDescription', {
                count: divergentJournal.entryCount,
                baseRevision: divergentJournal.baseRevision,
                diskRevision: divergentJournal.diskRevision,
              })}
            </p>
          </div>
          <div className="flex shrink-0 items-center gap-2">
            <Button
              type="button"
              variant="outline"
              size="sm"
              data-testid="divergent-journal-save-copy"
              disabled={busyAction !== null}
              className="h-7 shrink-0 border-amber-500/50 bg-transparent text-amber-50 hover:bg-amber-500/20"
              onClick={() => void handleSaveRecoveredCopy()}
            >
              <CopyPlus className="mr-1.5 h-3.5 w-3.5" aria-hidden />
              {t('editor.recovery.divergentSaveCopy')}
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              data-testid="divergent-journal-discard"
              disabled={busyAction !== null}
              className="h-7 shrink-0 text-amber-100 hover:bg-amber-500/20"
              onClick={() => void handleDiscardDivergent()}
            >
              <Trash2 className="mr-1.5 h-3.5 w-3.5" aria-hidden />
              {t('editor.recovery.discard')}
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="icon"
              data-testid="divergent-journal-dismiss"
              disabled={busyAction !== null}
              className="h-7 w-7 shrink-0 text-amber-100 hover:bg-amber-500/20"
              aria-label={t('editor.externalSync.dismiss')}
              onClick={() => useSessionStore.getState().dismissDivergentJournal()}
            >
              <X className="h-4 w-4" />
            </Button>
          </div>
        </div>
      ) : null}
    </>
  )
}
