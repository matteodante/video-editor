import { useState, useMemo, useEffect, useCallback } from 'react'
import { useTranslation } from 'react-i18next'
import { createLogger } from '@/shared/logging/logger'

const logger = createLogger('MissingMediaDialog')

import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogFooter,
} from '@/components/ui/dialog'
import { Button } from '@/components/ui/button'
import { Link2Off, RefreshCw, FolderOpen, X, AlertTriangle, Search, Folder } from 'lucide-react'
import { useMediaLibraryStore } from '../stores/media-library-store'
import { importMediaLibraryService } from '../services/media-library-service-loader'
import { useProjectStore } from '@/features/media-library/deps/projects'
import { getHostBridge } from '@/studio/desktop/bridge'
import { showMediaFilePicker } from '@/features/media-library/utils/media-file-picker'
import { getProjectBrokenMediaInfo } from '@/features/media-library/utils/broken-media'

export function MissingMediaDialog() {
  const { t } = useTranslation()
  const showDialog = useMediaLibraryStore((s) => s.showMissingMediaDialog)
  const closeDialog = useMediaLibraryStore((s) => s.closeMissingMediaDialog)
  const brokenMediaInfo = useMediaLibraryStore((s) => s.brokenMediaInfo)
  const mediaById = useMediaLibraryStore((s) => s.mediaById)
  const relinkMedia = useMediaLibraryStore((s) => s.relinkMedia)
  const relinkMediaPath = useMediaLibraryStore((s) => s.relinkMediaPath)
  const relinkMediaPathBatch = useMediaLibraryStore((s) => s.relinkMediaPathBatch)
  const markMediaHealthy = useMediaLibraryStore((s) => s.markMediaHealthy)
  const dismissMissingMediaWarnings = useMediaLibraryStore((s) => s.dismissMissingMediaWarnings)

  const currentProject = useProjectStore((s) => s.currentProject)
  const projectRootFolderPath = currentProject?.rootFolderPath
  const projectRootFolderName = currentProject?.rootFolderName

  const [relinking, setRelinking] = useState<string | null>(null)
  const [locatingFolder, setLocatingFolder] = useState(false)
  const [scanningProjectFolder, setScanningProjectFolder] = useState(false)
  const [relinkedIds, setRelinkedIds] = useState<Set<string>>(new Set())
  const [autoScanned, setAutoScanned] = useState(false)

  const brokenItems = useMemo(
    () =>
      getProjectBrokenMediaInfo(brokenMediaInfo, mediaById).filter(
        (item) => !relinkedIds.has(item.mediaId),
      ),
    [brokenMediaInfo, mediaById, relinkedIds],
  )

  const permissionDenied = brokenItems.filter((b) => b.errorType === 'permission_denied')
  const fileMissing = brokenItems.filter((b) => b.errorType === 'file_missing')

  const scanNativeDirectoryForMatches = useCallback(
    async (dirPath: string, itemsToMatch: typeof brokenItems) => {
      const files = getHostBridge()?.files
      if (!files) return []
      const fileNames = Array.from(new Set(itemsToMatch.map((item) => item.fileName)))
      const matches = await files.scanFolderForMedia(dirPath, fileNames)
      const relinks: Array<{
        mediaId: string
        info: { path: string; name: string; size: number; mtimeMs: number }
      }> = []
      for (const item of itemsToMatch) {
        const hit =
          matches[item.fileName] ??
          matches[item.fileName.toLowerCase()] ??
          Object.entries(matches).find(
            ([name]) => name.toLowerCase() === item.fileName.toLowerCase(),
          )?.[1]
        if (hit) {
          relinks.push({ mediaId: item.mediaId, info: hit })
        }
      }
      return relinks
    },
    [],
  )

  const handleScanProjectFolder = useCallback(async () => {
    if (!projectRootFolderPath || brokenItems.length === 0) return

    setScanningProjectFolder(true)
    try {
      const foundRelinks = await scanNativeDirectoryForMatches(projectRootFolderPath, brokenItems)
      if (foundRelinks.length > 0) {
        const { success } = await relinkMediaPathBatch(foundRelinks)
        setRelinkedIds((prev) => new Set([...prev, ...success]))
        logger.info(`Auto-relinked ${success.length} files from project folder`)
      }
    } catch (error) {
      logger.error('Project folder scan failed:', error)
    } finally {
      setScanningProjectFolder(false)
    }
  }, [projectRootFolderPath, brokenItems, relinkMediaPathBatch, scanNativeDirectoryForMatches])

  useEffect(() => {
    if (showDialog && projectRootFolderPath && brokenItems.length > 0 && !autoScanned) {
      setAutoScanned(true)
      void handleScanProjectFolder()
    }
  }, [
    showDialog,
    projectRootFolderPath,
    brokenItems.length,
    autoScanned,
    handleScanProjectFolder,
  ])

  useEffect(() => {
    if (!showDialog) {
      setAutoScanned(false)
    }
  }, [showDialog])

  const handleRestoreSingle = async (item: (typeof brokenItems)[number]) => {
    setRelinking(item.mediaId)
    try {
      if (item.errorType === 'permission_denied') {
        const { mediaLibraryService } = await importMediaLibraryService()
        const granted = await mediaLibraryService.requestPermission(item.mediaId)
        if (granted) {
          markMediaHealthy(item.mediaId)
          setRelinkedIds((prev) => new Set([...prev, item.mediaId]))
        }
        return
      }

      const files = getHostBridge()?.files
      if (files) {
        const picked = await files.pickMediaFiles({ multiple: false })
        const first = picked[0]
        if (!first) return
        const success = await relinkMediaPath(item.mediaId, first)
        if (success) {
          setRelinkedIds((prev) => new Set([...prev, item.mediaId]))
        }
        return
      }

      const handles = await showMediaFilePicker({ multiple: false })
      const handle = handles[0]
      if (!handle) return
      const success = await relinkMedia(item.mediaId, handle)
      if (success) {
        setRelinkedIds((prev) => new Set([...prev, item.mediaId]))
      }
    } catch (error) {
      if (error instanceof Error && error.name !== 'AbortError') {
        logger.error('Media restore failed:', error)
      }
    } finally {
      setRelinking(null)
    }
  }

  const handleLocateFolder = async () => {
    const files = getHostBridge()?.files
    if (!files) return
    setLocatingFolder(true)
    try {
      const dirPath = await files.pickDirectory()
      if (!dirPath) return
      const foundRelinks = await scanNativeDirectoryForMatches(dirPath, brokenItems)
      if (foundRelinks.length > 0) {
        const { success } = await relinkMediaPathBatch(foundRelinks)
        setRelinkedIds((prev) => new Set([...prev, ...success]))
      }
    } catch (error) {
      logger.error('Folder scan failed:', error)
    } finally {
      setLocatingFolder(false)
    }
  }

  const handleDismissAll = () => {
    dismissMissingMediaWarnings(brokenItems.map((item) => item.mediaId))
    setRelinkedIds(new Set())
  }

  const handleClose = useCallback(() => {
    setRelinkedIds(new Set())
    closeDialog()
  }, [closeDialog])

  useEffect(() => {
    if (showDialog && brokenItems.length === 0) {
      handleClose()
    }
  }, [showDialog, brokenItems.length, handleClose])

  if (showDialog && brokenItems.length === 0) {
    return null
  }

  return (
    <Dialog open={showDialog} onOpenChange={(open) => !open && handleClose()}>
      <DialogContent className="sm:max-w-[600px] max-h-[80vh]">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <Link2Off className="w-5 h-5 text-destructive" />
            {t('media.missingMedia.title')}
          </DialogTitle>
          <DialogDescription>
            {t('media.missingMedia.description', { count: brokenItems.length })}
          </DialogDescription>
        </DialogHeader>

        <div className="space-y-4 py-4">
          <div className="flex gap-2 text-xs">
            {permissionDenied.length > 0 && (
              <div className="flex items-center gap-1 px-2 py-1 bg-yellow-500/10 border border-yellow-500/30 rounded">
                <AlertTriangle className="w-3 h-3 text-yellow-500" />
                <span>
                  {t('media.missingMedia.needPermission', { count: permissionDenied.length })}
                </span>
              </div>
            )}
            {fileMissing.length > 0 && (
              <div className="flex items-center gap-1 px-2 py-1 bg-destructive/10 border border-destructive/30 rounded">
                <X className="w-3 h-3 text-destructive" />
                <span>{t('media.missingMedia.notFound', { count: fileMissing.length })}</span>
              </div>
            )}
          </div>

          {projectRootFolderPath && (
            <Button
              variant="default"
              className="w-full"
              onClick={handleScanProjectFolder}
              disabled={scanningProjectFolder}
            >
              {scanningProjectFolder ? (
                <RefreshCw className="w-4 h-4 mr-2 animate-spin" />
              ) : (
                <Folder className="w-4 h-4 mr-2" />
              )}
              {t('media.missingMedia.scanProjectFolder', { name: projectRootFolderName ?? '' })}
            </Button>
          )}

          <Button
            variant="outline"
            className="w-full"
            onClick={handleLocateFolder}
            disabled={locatingFolder}
          >
            {locatingFolder ? (
              <RefreshCw className="w-4 h-4 mr-2 animate-spin" />
            ) : (
              <FolderOpen className="w-4 h-4 mr-2" />
            )}
            {projectRootFolderPath
              ? t('media.missingMedia.browseAnotherFolder')
              : t('media.missingMedia.locateFolder')}
          </Button>

          <div className="max-h-[300px] overflow-y-auto space-y-2 pr-2">
            {brokenItems.map((item) => (
              <div
                key={item.mediaId}
                className="flex items-center gap-3 p-3 bg-secondary/50 rounded-lg border border-border"
              >
                <div
                  className={`p-1.5 rounded ${
                    item.errorType === 'permission_denied'
                      ? 'bg-yellow-500/20'
                      : 'bg-destructive/20'
                  }`}
                >
                  {item.errorType === 'permission_denied' ? (
                    <AlertTriangle className="w-4 h-4 text-yellow-500" />
                  ) : (
                    <X className="w-4 h-4 text-destructive" />
                  )}
                </div>

                <div className="flex-1 min-w-0">
                  <p className="text-sm font-medium truncate">{item.fileName}</p>
                  <p className="text-xs text-muted-foreground">
                    {item.errorType === 'permission_denied'
                      ? t('media.missingMedia.permissionExpired')
                      : t('media.missingMedia.fileMovedOrDeleted')}
                  </p>
                </div>

                <Button
                  size="sm"
                  variant="outline"
                  onClick={() => handleRestoreSingle(item)}
                  disabled={relinking === item.mediaId}
                >
                  {relinking === item.mediaId ? (
                    <RefreshCw className="w-3 h-3 animate-spin" />
                  ) : (
                    <>
                      <Search className="w-3 h-3 mr-1" />
                      {item.errorType === 'permission_denied'
                        ? t('media.missingMedia.grantAccess')
                        : t('media.missingMedia.locate')}
                    </>
                  )}
                </Button>
              </div>
            ))}
          </div>
        </div>

        <DialogFooter className="flex-col sm:flex-row gap-2">
          <Button variant="ghost" onClick={handleDismissAll} className="text-muted-foreground">
            {t('media.missingMedia.workOffline')}
          </Button>
          <Button variant="outline" onClick={handleClose}>
            {t('common.close')}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
