import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { AlertTriangle, CopyPlus, RefreshCw, Save, Trash2, X } from 'lucide-react'
import { toast } from 'sonner'
import { isRevisionConflictError } from '@editor/host-bridge'
import { Button } from '@/components/ui/button'
import { useSessionStore } from '@/features/editor/deps/timeline-store'
import {
  copyConflictVersion,
  keepLocalEditsAndSave,
  reloadExternalProjectNow,
  saveDivergentJournalAsCopy,
  useExternalProjectSyncStore,
  type ReloadExternalProjectNowResult,
} from '../services/external-project-sync'

export async function runExternalProjectReload(
  projectId: string,
  t: (key: string) => string,
  reload: typeof reloadExternalProjectNow = reloadExternalProjectNow,
): Promise<ReloadExternalProjectNowResult> {
  try {
    const outcome = await reload(projectId)
    if (outcome === 'reloaded') {
      toast.success(t('editor.externalSync.reloaded'))
    } else if (outcome === 'failed') {
      toast.error(t('editor.externalSync.reloadFailed'))
    }
    return outcome
  } catch {
    toast.error(t('editor.externalSync.reloadFailed'))
    return 'failed'
  }
}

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

export function ExternalProjectConflictCollapsedBanner({
  diskRevision,
  busy,
  onReload,
  onKeepLocal,
  onReopen,
}: {
  readonly diskRevision: number
  readonly busy: boolean
  readonly onReload: () => void
  readonly onKeepLocal: () => void
  readonly onReopen: () => void
}) {
  const { t } = useTranslation()

  return (
    <div
      role="status"
      data-testid="external-project-conflict-collapsed"
      className="flex shrink-0 items-center justify-between gap-2 border-b border-amber-500/30 bg-amber-500/10 px-4 py-1 text-[11px] text-amber-100"
    >
      <button
        type="button"
        data-testid="external-project-conflict-reopen"
        className="flex min-w-0 items-center gap-1.5 text-left font-medium text-amber-50 hover:underline"
        onClick={onReopen}
      >
        <AlertTriangle className="h-3.5 w-3.5 shrink-0 text-amber-400" aria-hidden />
        <span className="truncate">
          {t('editor.externalSync.conflictTitle')} (r{diskRevision})
        </span>
      </button>
      <div className="flex shrink-0 items-center gap-1.5">
        <Button
          type="button"
          variant="outline"
          size="sm"
          data-testid="external-project-conflict-collapsed-reload"
          disabled={busy}
          className="h-6 shrink-0 border-amber-500/40 bg-transparent px-2 text-[11px] text-amber-50 hover:bg-amber-500/20"
          onClick={onReload}
        >
          <RefreshCw className="mr-1 h-3 w-3" aria-hidden />
          {t('editor.externalSync.reloadFromDisk')}
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="sm"
          data-testid="external-project-conflict-collapsed-keep"
          disabled={busy}
          className="h-6 shrink-0 px-2 text-[11px] text-amber-100 hover:bg-amber-500/20"
          onClick={onKeepLocal}
        >
          <Save className="mr-1 h-3 w-3" aria-hidden />
          {t('editor.externalSync.keepLocalAndSave')}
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
    s.status === 'conflict' && s.projectId === projectId ? s.diskRevision : null,
  )
  const conflictDismissed = useExternalProjectSyncStore((s) =>
    s.status === 'conflict' && s.projectId === projectId ? s.dismissed : false,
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

  /** Either choice gives up one version, so that one is stored first. */
  const keepOtherVersion = async (version: 'mine' | 'disk', diskRevision?: number): Promise<boolean> => {
    const suffix = t(`editor.externalSync.copySuffix.${version}`)
    try {
      const copy = await copyConflictVersion(projectId, version, suffix, diskRevision)
      if (copy) {
        toast.info(t('editor.externalSync.otherVersionKept', { name: copy.name }))
        return true
      }
      // Without an open session there are no edits to lose, but a file that cannot be read is not stored.
      if (version === 'mine') return true
      toast.error(t('editor.recovery.divergentSaveFailed'))
    } catch (error) {
      toast.error(
        isRevisionConflictError(error)
          ? t('editor.externalSync.saveConflict')
          : t('editor.recovery.divergentSaveFailed'),
      )
    }
    return false
  }

  const handleReload = async () => {
    if (busyAction !== null) return
    setBusyAction('reload')
    try {
      if (!(await keepOtherVersion('mine'))) return
      await runExternalProjectReload(projectId, t)
    } finally {
      setBusyAction(null)
    }
  }

  const handleKeepLocal = async () => {
    if (busyAction !== null || conflictRevision === null) return
    const confirmedDiskRevision = conflictRevision
    setBusyAction('keep')
    try {
      if (!(await keepOtherVersion('disk', confirmedDiskRevision))) return
      const saved = await keepLocalEditsAndSave(projectId, {
        expectedDiskRevision: confirmedDiskRevision,
      })
      if (saved) {
        toast.success(t('editor.editor.projectSaved'))
      }
    } catch (error) {
      toast.error(
        isRevisionConflictError(error)
          ? t('editor.externalSync.saveConflict')
          : t('editor.editor.projectSaveFailed'),
      )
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
      {conflictRevision !== null && !conflictDismissed ? (
        <ExternalProjectConflictBanner
          diskRevision={conflictRevision}
          busy={busyAction !== null}
          onReload={() => void handleReload()}
          onKeepLocal={() => void handleKeepLocal()}
          onDismiss={() => useExternalProjectSyncStore.getState().dismissConflict(projectId)}
        />
      ) : null}
      {conflictRevision !== null && conflictDismissed ? (
        <ExternalProjectConflictCollapsedBanner
          diskRevision={conflictRevision}
          busy={busyAction !== null}
          onReload={() => void handleReload()}
          onKeepLocal={() => void handleKeepLocal()}
          onReopen={() => useExternalProjectSyncStore.getState().reopenConflict(projectId)}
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
