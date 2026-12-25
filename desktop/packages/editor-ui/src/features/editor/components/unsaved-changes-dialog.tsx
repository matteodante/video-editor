import { useState } from 'react'
import { useNavigate } from '@tanstack/react-router'
import { Trans, useTranslation } from 'react-i18next'
import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog'
import { Button } from '@/components/ui/button'
import { Save, Trash2 } from 'lucide-react'
import { createLogger } from '@/shared/logging/logger'
import { useSessionStore } from '@/features/editor/deps/timeline-store'

const logger = createLogger('UnsavedChangesDialog')

interface UnsavedChangesDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  onSave: () => Promise<void>
  projectName?: string
}

export async function runSaveAndExit({
  onSave,
  onOpenChange,
  onNavigateProjects,
}: {
  onSave: () => Promise<void>
  onOpenChange: (open: boolean) => void
  onNavigateProjects: () => void
}): Promise<boolean> {
  try {
    await onSave()
    onOpenChange(false)
    onNavigateProjects()
    return true
  } catch (error) {
    logger.error('Failed to save project:', error)
    return false
  }
}

export function UnsavedChangesDialog({
  open,
  onOpenChange,
  onSave,
  projectName,
}: UnsavedChangesDialogProps) {
  const navigate = useNavigate()
  const { t } = useTranslation()
  const [isSaving, setIsSaving] = useState(false)

  const handleSaveAndExit = async () => {
    setIsSaving(true)
    try {
      await runSaveAndExit({
        onSave,
        onOpenChange,
        onNavigateProjects: () => navigate({ to: '/projects' }),
      })
    } finally {
      setIsSaving(false)
    }
  }

  const handleDiscard = () => {
    useSessionStore.getState().discardJournalOnReset()
    onOpenChange(false)
    navigate({ to: '/projects' })
  }

  return (
    <AlertDialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!isSaving) onOpenChange(nextOpen)
      }}
    >
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{t('unsavedChanges.title')}</AlertDialogTitle>
          <AlertDialogDescription>
            {projectName ? (
              <Trans
                i18nKey="unsavedChanges.descriptionWithName"
                values={{ name: projectName }}
                components={{ strong: <strong /> }}
              />
            ) : (
              t('unsavedChanges.description')
            )}
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter className="gap-2 sm:gap-0">
          <AlertDialogCancel disabled={isSaving}>{t('common.cancel')}</AlertDialogCancel>
          <Button
            data-testid="unsaved-discard"
            variant="destructive"
            onClick={handleDiscard}
            disabled={isSaving}
            className="gap-2"
          >
            <Trash2 className="w-4 h-4" />
            {t('unsavedChanges.discard')}
          </Button>
          <Button
            data-testid="unsaved-save-and-exit"
            onClick={() => void handleSaveAndExit()}
            disabled={isSaving}
            className="gap-2"
          >
            <Save className="w-4 h-4" />
            {isSaving ? t('unsavedChanges.saving') : t('unsavedChanges.saveAndExit')}
          </Button>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}
