import { useCallback, useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Button } from '@/components/ui/button'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { Download, FileVideo, FolderOpen, Loader2, Music, RefreshCw, Trash2 } from 'lucide-react'
import { toast } from 'sonner'
import { createLogger } from '@/shared/logging/logger'
import {
  deleteExportFile,
  listExportFiles,
  readExportFile,
  workspaceFolderName,
  type ExportFileEntry,
} from '@/infrastructure/storage'
import { formatBytes } from '../deps/renderer'
import { useRenderQueueStore } from '../stores/render-queue-store'
import { RenderQueueList } from './render-queue-panel'

const log = createLogger('Export')

export interface ExportsDialogProps {
  open: boolean
  onClose: () => void
  projectId: string
}

const AUDIO_EXTENSIONS = ['.mp3', '.aac', '.wav', '.m4a', '.opus']

function isAudioFile(name: string): boolean {
  const lower = name.toLowerCase()
  return AUDIO_EXTENSIONS.some((ext) => lower.endsWith(ext))
}

function ExportFileRow({ entry, onChanged }: { entry: ExportFileEntry; onChanged: () => void }) {
  const { t } = useTranslation()
  const [busy, setBusy] = useState(false)
  const canReveal = Boolean(
    typeof window !== 'undefined' &&
      window.editorHost?.files?.showItemInFolder &&
      window.editorHost?.workspace?.resolvePath,
  )

  const handleShowInFolder = async () => {
    const showItemInFolder = window.editorHost?.files?.showItemInFolder
    const resolvePath = window.editorHost?.workspace?.resolvePath
    if (!showItemInFolder || !resolvePath) return
    setBusy(true)
    try {
      const absPath = await resolvePath(entry.path.join('/'))
      const res = await showItemInFolder(absPath)
      if (!res.ok) {
        toast.error(t('media.card.fileMissingOnDisk'))
        onChanged()
      }
    } catch {
      toast.error(t('media.card.fileMissingOnDisk'))
    } finally {
      setBusy(false)
    }
  }

  const handleDownload = async () => {
    setBusy(true)
    try {
      const blob = await readExportFile(entry.path)
      if (!blob) {
        toast.error(t('export.renderQueue.missingFile'))
        onChanged()
        return
      }
      const url = URL.createObjectURL(blob)
      const anchor = document.createElement('a')
      anchor.href = url
      anchor.download = entry.name
      document.body.appendChild(anchor)
      anchor.click()
      anchor.remove()
      requestIdleCallback(() => URL.revokeObjectURL(url))
    } catch (err) {
      log.error('Failed to download export', err)
      toast.error(t('export.renderQueue.downloadFailed'))
    } finally {
      setBusy(false)
    }
  }

  const handleDelete = async () => {
    setBusy(true)
    try {
      await deleteExportFile(entry.path)
      toast.success(t('export.renderQueue.deleted', { name: entry.name }))
      onChanged()
    } catch (err) {
      log.error('Failed to delete export', err)
      toast.error(t('export.renderQueue.deleteFailed'))
      setBusy(false)
    }
  }

  const FileIcon = isAudioFile(entry.name) ? Music : FileVideo

  return (
    <div className="flex items-center gap-2.5 rounded-lg border border-border bg-muted/20 p-3">
      <FileIcon className="h-4 w-4 flex-shrink-0 text-muted-foreground" />
      <div className="min-w-0 flex-1">
        <div className="truncate text-sm font-medium">{entry.name}</div>
        <div className="mt-0.5 flex flex-wrap items-center gap-x-2 text-xs text-muted-foreground tabular-nums">
          <span>{formatBytes(entry.size)}</span>
          {entry.lastModified > 0 && (
            <span>{new Date(entry.lastModified).toLocaleString()}</span>
          )}
        </div>
      </div>
      <div className="flex flex-shrink-0 items-center gap-0.5">
        {canReveal ? (
          <Button
            variant="default"
            size="sm"
            className="h-7 gap-1.5 px-2 text-xs"
            disabled={busy}
            data-testid="export-row-show-in-folder"
            onClick={() => void handleShowInFolder()}
          >
            <FolderOpen className="h-3.5 w-3.5" />
            {t('export.complete.showInFolder')}
          </Button>
        ) : (
          <Button
            variant="ghost"
            size="icon"
            className="h-7 w-7"
            disabled={busy}
            onClick={handleDownload}
            aria-label={t('export.renderQueue.download')}
            data-tooltip={t('export.renderQueue.download')}
          >
            <Download className="h-4 w-4" />
          </Button>
        )}
        <Button
          variant="ghost"
          size="icon"
          className="h-7 w-7"
          disabled={busy}
          onClick={handleDelete}
          aria-label={t('export.renderQueue.delete')}
          data-tooltip={t('export.renderQueue.delete')}
        >
          <Trash2 className="h-4 w-4" />
        </Button>
      </div>
    </div>
  )
}

function ExportsList({ projectId }: { projectId: string }) {
  const { t } = useTranslation()
  const [entries, setEntries] = useState<ExportFileEntry[] | null>(null)
  const [loading, setLoading] = useState(false)
  const [loadError, setLoadError] = useState(false)
  const request = useRef(0)
  const completedCount = useRenderQueueStore(
    (s) => s.jobs.filter((j) => j.status === 'completed').length,
  )
  const folder = workspaceFolderName()

  const load = useCallback(async () => {
    const token = ++request.current
    setLoading(true)
    try {
      const files = await listExportFiles(projectId)
      if (token !== request.current) return
      setLoadError(false)
      setEntries(files)
    } catch (err) {
      log.error('Failed to list exports', err)
      if (token === request.current) setLoadError(true)
    } finally {
      if (token === request.current) setLoading(false)
    }
  }, [projectId])

  useEffect(() => {
    void load()
  }, [load, completedCount])

  return (
    <div className="space-y-3">
      {/* Tell users where the files actually live (browsers can't open the OS folder). */}
      <div className="flex items-start gap-2 rounded-md border border-border bg-muted/30 px-3 py-2 text-xs text-muted-foreground">
        <FolderOpen className="mt-0.5 h-4 w-4 flex-shrink-0" />
        <span>
          {folder
            ? t('export.renderQueue.exportsLocation', { folder })
            : t('export.renderQueue.exportsLocationGeneric')}
        </span>
      </div>

      <div className="flex items-center justify-end">
        <Button variant="ghost" size="sm" className="gap-1.5" onClick={() => void load()}>
          <RefreshCw className={`h-4 w-4 ${loading ? 'animate-spin' : ''}`} />
          {t('export.renderQueue.refresh')}
        </Button>
      </div>

      <div className="max-h-[50vh] overflow-y-auto pr-1">
        {loadError ? (
          <p role="alert" className="py-10 text-center text-sm text-destructive">
            {t('export.renderQueue.exportsLoadError')}
          </p>
        ) : entries === null ? (
          <div className="flex items-center justify-center gap-2 py-10 text-sm text-muted-foreground">
            <Loader2 className="h-4 w-4 animate-spin" />
            {t('common.loading')}
          </div>
        ) : entries.length === 0 ? (
          <div className="flex flex-col items-center gap-2 py-10 text-center text-sm text-muted-foreground">
            <FolderOpen className="h-6 w-6" />
            {t('export.renderQueue.exportsEmpty')}
          </div>
        ) : (
          <div className="space-y-2">
            {entries.map((entry) => (
              <ExportFileRow
                key={entry.path.join('/')}
                entry={entry}
                onChanged={() => void load()}
              />
            ))}
          </div>
        )}
      </div>
    </div>
  )
}

export function ExportsDialog({ open, onClose, projectId }: ExportsDialogProps) {
  const { t } = useTranslation()
  const activeCount = useRenderQueueStore(
    (s) => s.jobs.filter((j) => j.status === 'queued' || j.status === 'rendering').length,
  )

  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()}>
      <DialogContent className="sm:max-w-[600px]">
        <DialogHeader>
          <DialogTitle>{t('export.renderQueue.dialogTitle')}</DialogTitle>
          <DialogDescription>{t('export.renderQueue.description')}</DialogDescription>
        </DialogHeader>

        <Tabs defaultValue={activeCount > 0 ? 'queue' : 'exports'}>
          <TabsList className="grid w-full grid-cols-2">
            <TabsTrigger value="queue" className="gap-1.5">
              {t('export.renderQueue.tabQueue')}
              {activeCount > 0 && (
                <span className="rounded-full bg-primary px-1.5 text-[10px] font-medium leading-tight text-primary-foreground">
                  {activeCount}
                </span>
              )}
            </TabsTrigger>
            <TabsTrigger value="exports">{t('export.renderQueue.tabExports')}</TabsTrigger>
          </TabsList>

          <TabsContent value="queue" className="mt-4">
            <RenderQueueList />
          </TabsContent>
          <TabsContent value="exports" className="mt-4">
            <ExportsList projectId={projectId} />
          </TabsContent>
        </Tabs>
      </DialogContent>
    </Dialog>
  )
}
