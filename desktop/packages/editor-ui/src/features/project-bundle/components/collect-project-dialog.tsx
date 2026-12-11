import { useCallback, useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import {
  AlertCircle,
  CheckCircle2,
  FolderArchive,
  FolderOpen,
  HardDrive,
  Loader2,
  Scissors,
} from 'lucide-react'
import type { ProjectCollectMode, ProjectCollectSummary } from '@editor/host-bridge'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Button } from '@/components/ui/button'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { getHostBridge } from '@/studio/desktop/bridge'
import { formatBytes } from '@/shared/utils/format-utils'
import {
  COLLECT_HANDLE_PRESETS,
  collectProjectToFolder,
} from '../services/project-collect-service'

export interface CollectProjectDialogProps {
  readonly open: boolean
  readonly onClose: () => void
  readonly projectId: string
  readonly onBeforeCollect?: () => Promise<void>
}

export function CollectProjectDialog({
  open,
  onClose,
  projectId,
  onBeforeCollect,
}: CollectProjectDialogProps) {
  const { t } = useTranslation()
  const [destinationDir, setDestinationDir] = useState('')
  const [mode, setMode] = useState<ProjectCollectMode>('full')
  const [handleFrames, setHandleFrames] = useState(24)
  const [running, setRunning] = useState(false)
  const [summary, setSummary] = useState<ProjectCollectSummary | null>(null)
  const [error, setError] = useState<string | null>(null)

  const hasNativeCollect = Boolean(getHostBridge()?.projectCollect)

  useEffect(() => {
    if (!open) {
      setRunning(false)
      setSummary(null)
      setError(null)
    }
  }, [open])

  const handleChooseFolder = useCallback(async () => {
    const files = getHostBridge()?.files
    if (!files) return
    const picked = await files.pickDirectory()
    if (picked) {
      setDestinationDir(picked)
      setError(null)
    }
  }, [])

  const handleCollect = useCallback(async () => {
    if (!destinationDir.trim()) return
    setRunning(true)
    setError(null)
    setSummary(null)
    try {
      const result = await collectProjectToFolder({
        projectId,
        destinationDir: destinationDir.trim(),
        mode,
        handleFrames,
        onBeforeCollect,
      })
      setSummary(result)
    } catch (err) {
      setError(err instanceof Error ? err.message : t('workspaces.collect.failed'))
    } finally {
      setRunning(false)
    }
  }, [destinationDir, handleFrames, mode, onBeforeCollect, projectId, t])

  return (
    <Dialog open={open} onOpenChange={(next) => !next && !running && onClose()}>
      <DialogContent
        className="sm:max-w-[480px]"
        hideCloseButton={running}
        onPointerDownOutside={(e) => running && e.preventDefault()}
        onEscapeKeyDown={(e) => running && e.preventDefault()}
      >
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            {running ? (
              <Loader2 className="h-5 w-5 animate-spin text-primary" />
            ) : summary ? (
              <CheckCircle2 className="h-5 w-5 text-green-500" />
            ) : (
              <FolderArchive className="h-5 w-5" />
            )}
            {t('workspaces.collect.title')}
          </DialogTitle>
          <DialogDescription>{t('workspaces.collect.description')}</DialogDescription>
        </DialogHeader>

        <div className="space-y-4 py-2">
          {!hasNativeCollect && (
            <Alert variant="destructive">
              <AlertCircle className="h-4 w-4" />
              <AlertDescription>{t('workspaces.collect.desktopRequired')}</AlertDescription>
            </Alert>
          )}

          {/* Destination folder */}
          <div className="space-y-1.5">
            <label className="text-xs font-medium text-muted-foreground">
              {t('workspaces.collect.destinationLabel')}
            </label>
            <div className="flex items-center gap-2">
              <input
                type="text"
                value={destinationDir}
                onChange={(e) => setDestinationDir(e.target.value)}
                disabled={running}
                placeholder={t('workspaces.collect.destinationPlaceholder')}
                data-testid="collect-destination-input"
                className="h-8 flex-1 rounded-md border border-input bg-background px-2.5 text-xs focus:outline-none focus:ring-1 focus:ring-ring"
              />
              <Button
                type="button"
                variant="outline"
                size="sm"
                className="h-8 gap-1.5"
                disabled={running || !hasNativeCollect}
                onClick={() => void handleChooseFolder()}
                data-testid="collect-browse-btn"
              >
                <FolderOpen className="h-3.5 w-3.5" />
                {t('workspaces.collect.browse')}
              </Button>
            </div>
          </div>

          {/* Copy mode */}
          <div className="space-y-1.5">
            <label className="text-xs font-medium text-muted-foreground">
              {t('workspaces.collect.modeLabel')}
            </label>
            <div className="grid grid-cols-2 gap-2">
              <button
                type="button"
                disabled={running}
                onClick={() => setMode('full')}
                data-testid="collect-mode-full"
                className={`flex flex-col items-start gap-1 rounded-md border p-2.5 text-left transition-colors ${
                  mode === 'full'
                    ? 'border-primary bg-primary/10'
                    : 'border-border hover:bg-muted/50'
                }`}
              >
                <span className="flex items-center gap-1.5 text-xs font-medium">
                  <HardDrive className="h-3.5 w-3.5" />
                  {t('workspaces.collect.modeFull')}
                </span>
                <span className="text-[11px] text-muted-foreground">
                  {t('workspaces.collect.modeFullHint')}
                </span>
              </button>

              <button
                type="button"
                disabled={running}
                onClick={() => setMode('trimmed')}
                data-testid="collect-mode-trimmed"
                className={`flex flex-col items-start gap-1 rounded-md border p-2.5 text-left transition-colors ${
                  mode === 'trimmed'
                    ? 'border-primary bg-primary/10'
                    : 'border-border hover:bg-muted/50'
                }`}
              >
                <span className="flex items-center gap-1.5 text-xs font-medium">
                  <Scissors className="h-3.5 w-3.5" />
                  {t('workspaces.collect.modeTrimmed')}
                </span>
                <span className="text-[11px] text-muted-foreground">
                  {t('workspaces.collect.modeTrimmedHint')}
                </span>
              </button>
            </div>
          </div>

          {/* Handle frames selector when trimmed */}
          {mode === 'trimmed' && (
            <div className="space-y-1.5">
              <label className="text-xs font-medium text-muted-foreground">
                {t('workspaces.collect.handlesLabel')}
              </label>
              <div className="flex items-center gap-1.5">
                {COLLECT_HANDLE_PRESETS.map((frames) => (
                  <Button
                    key={frames}
                    type="button"
                    size="sm"
                    variant={handleFrames === frames ? 'default' : 'outline'}
                    disabled={running}
                    className="h-7 px-2.5 text-xs"
                    data-testid={`collect-handles-${frames}`}
                    onClick={() => setHandleFrames(frames)}
                  >
                    {t('workspaces.collect.handlesFrames', { count: frames })}
                  </Button>
                ))}
              </div>
            </div>
          )}

          {error && (
            <Alert variant="destructive">
              <AlertCircle className="h-4 w-4" />
              <AlertDescription>{error}</AlertDescription>
            </Alert>
          )}

          {summary && (
            <Alert className="border-green-500/40 bg-green-500/10">
              <CheckCircle2 className="h-4 w-4 text-green-500" />
              <AlertDescription className="space-y-1 text-xs">
                <p className="font-medium text-foreground">
                  {t('workspaces.collect.successSummary', {
                    count: summary.collectedCount,
                    trimmed: summary.trimmedCount,
                    size: formatBytes(summary.totalBytes),
                  })}
                </p>
                <p className="truncate font-mono text-[11px] text-muted-foreground">
                  {summary.manifestPath}
                </p>
              </AlertDescription>
            </Alert>
          )}
        </div>

        <DialogFooter>
          <Button type="button" variant="outline" disabled={running} onClick={onClose}>
            {t('common.close')}
          </Button>
          <Button
            type="button"
            disabled={running || !hasNativeCollect || destinationDir.trim().length === 0}
            onClick={() => void handleCollect()}
            data-testid="collect-start-btn"
          >
            {running && <Loader2 className="mr-1.5 h-3.5 w-3.5 animate-spin" />}
            {running ? t('workspaces.collect.collecting') : t('workspaces.collect.collectAction')}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
