import { useTranslation } from 'react-i18next'
import { CheckCircle2, Clock, Download, FolderOpen, HardDrive } from 'lucide-react'
import { toast } from 'sonner'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import type { ExportMode } from '@/types/export'
import { formatDuration } from '@/shared/utils/time-utils'
import { ExportPreviewPlayer } from './export-preview-player'
import { formatFileSize } from '../utils/export-format'

export interface ExportCompleteViewProps {
  mode: ExportMode
  previewUrl: string | null
  isVideoResult: boolean
  fileSize: number | undefined
  savedTo?: string | null
  savedPath?: string | null
  elapsedSeconds: number
  onClose: () => void
  onDownload: () => void
}

export function ExportCompleteView({
  mode,
  previewUrl,
  isVideoResult,
  fileSize,
  savedTo,
  savedPath,
  elapsedSeconds,
  onClose,
  onDownload,
}: ExportCompleteViewProps) {
  const { t } = useTranslation()
  const showItemInFolder =
    typeof window !== 'undefined' ? window.editorHost?.files?.showItemInFolder : undefined
  const canShowInFolder = Boolean(savedPath && showItemInFolder)

  const handleShowInFolder = () => {
    if (!savedPath || !showItemInFolder) return
    void showItemInFolder(savedPath)
      .then((res) => {
        if (!res.ok) {
          toast.error(t('media.card.fileMissingOnDisk'))
        }
      })
      .catch(() => {
        toast.error(t('media.card.fileMissingOnDisk'))
      })
  }

  return (
    <div className="space-y-4 py-4">
      {previewUrl && <ExportPreviewPlayer src={previewUrl} isVideo={isVideoResult} />}

      <Alert className="border-green-900 bg-green-950" data-testid="export-complete-banner">
        <CheckCircle2 className="h-4 w-4 text-green-500" />
        <AlertDescription className="break-all text-green-400">
          {savedTo
            ? t('export.complete.savedTo', { path: savedTo, defaultValue: 'Saved to {{path}}' })
            : mode === 'audio'
              ? t('export.complete.audioSuccess')
              : t('export.complete.videoSuccess')}
        </AlertDescription>
      </Alert>

      <div className="flex flex-wrap gap-x-6 gap-y-2">
        {fileSize && (
          <div className="flex items-center gap-2 text-sm">
            <HardDrive className="h-4 w-4 text-muted-foreground" />
            <span className="text-muted-foreground">{t('export.complete.fileSizeLabel')}</span>
            <span className="font-medium">{formatFileSize(fileSize)}</span>
          </div>
        )}
        {elapsedSeconds > 0 && (
          <div className="flex items-center gap-2 text-sm">
            <Clock className="h-4 w-4 text-muted-foreground" />
            <span className="text-muted-foreground">{t('export.complete.timeTakenLabel')}</span>
            <span className="font-medium">{formatDuration(elapsedSeconds)}</span>
          </div>
        )}
      </div>

      <div className="flex justify-end gap-2">
        <Button variant="outline" onClick={onClose}>
          {t('common.close')}
        </Button>
        {canShowInFolder && (
          <Button data-testid="export-show-in-folder" onClick={handleShowInFolder}>
            <FolderOpen className="mr-2 h-4 w-4" />
            {t('export.complete.showInFolder')}
          </Button>
        )}
        {!savedTo && (
          <Button onClick={onDownload}>
            <Download className="mr-2 h-4 w-4" />
            {t('export.complete.download')}
          </Button>
        )}
      </div>
    </div>
  )
}
