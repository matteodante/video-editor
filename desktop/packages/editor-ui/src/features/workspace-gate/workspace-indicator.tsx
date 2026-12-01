/**
 * WorkspaceIndicator (native disk workspace switcher).
 */

import { useCallback, useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Check, ChevronDown, FolderOpen, Plus, Trash2 } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { cn } from '@/shared/ui/cn'
import { createLogger } from '@/shared/logging/logger'
import { getHostBridge, requireWorkspaceHost } from '@/studio/desktop/bridge'

const logger = createLogger('WorkspaceIndicator')

function baseName(dirPath: string): string {
  const clean = dirPath.replace(/[/\\]+$/, '')
  const parts = clean.split(/[/\\]/)
  return parts[parts.length - 1] || clean
}

interface WorkspaceEntry {
  path: string
  name: string
  isActive: boolean
}

export function WorkspaceIndicator() {
  const { t } = useTranslation()
  const [entries, setEntries] = useState<WorkspaceEntry[] | null>(null)
  const [activePath, setActivePath] = useState<string | null>(null)
  const [popoverOpen, setPopoverOpen] = useState(false)
  const [confirmRemovePath, setConfirmRemovePath] = useState<string | null>(null)

  const loadEntries = useCallback(async () => {
    const workspace = getHostBridge()?.workspace
    if (!workspace) {
      setEntries([])
      return
    }
    try {
      const state = await workspace.getState()
      setActivePath(state.activePath)
      const uniquePaths = state.activePath && !state.recentPaths.includes(state.activePath)
        ? [state.activePath, ...state.recentPaths]
        : state.recentPaths
      setEntries(
        uniquePaths.map((dirPath) => ({
          path: dirPath,
          name: baseName(dirPath),
          isActive: dirPath === state.activePath,
        })),
      )
    } catch (error) {
      logger.warn('Failed to load workspaces', error)
      setEntries([])
    }
  }, [])

  useEffect(() => {
    void loadEntries()
  }, [loadEntries])

  useEffect(() => {
    if (!popoverOpen) setConfirmRemovePath(null)
  }, [popoverOpen])

  const handleAdd = useCallback(async () => {
    try {
      const next = await requireWorkspaceHost().chooseDirectory()
      if (next.activePath) {
        window.location.reload()
      }
    } catch (error) {
      logger.error('Add workspace failed', error)
    }
  }, [])

  const handleSwitch = useCallback(async (dirPath: string) => {
    try {
      await requireWorkspaceHost().selectDirectory(dirPath)
      window.location.reload()
    } catch (error) {
      logger.error('Switch workspace failed', error)
    }
  }, [])

  const handleForget = useCallback(async (dirPath: string, wasActive: boolean) => {
    try {
      await requireWorkspaceHost().forgetDirectory(dirPath)
      if (wasActive) {
        window.location.reload()
        return
      }
      setConfirmRemovePath(null)
      await loadEntries()
    } catch (error) {
      logger.error('Forget workspace failed', error)
    }
  }, [loadEntries])

  if (!activePath) return null

  const activeName = baseName(activePath)

  return (
    <Popover open={popoverOpen} onOpenChange={setPopoverOpen}>
      <PopoverTrigger asChild>
        <Button
          variant="outline"
          size="sm"
          className="h-8 gap-2 text-xs font-normal max-w-[240px]"
          title={activePath}
        >
          <FolderOpen className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
          <span className="truncate">{activeName}</span>
          <ChevronDown className="h-3 w-3 shrink-0 text-muted-foreground" />
        </Button>
      </PopoverTrigger>
      <PopoverContent align="start" className="w-80 p-2">
        <div className="px-2 py-1.5 text-xs font-medium text-muted-foreground">
          {t('projects.workspaceGate.workspacesHeading', { defaultValue: 'Workspaces' })}
        </div>
        <div className="space-y-1 max-h-60 overflow-y-auto">
          {(entries ?? []).map((entry) => {
            const confirming = confirmRemovePath === entry.path
            return (
              <div
                key={entry.path}
                className={cn(
                  'flex items-center justify-between gap-2 rounded px-2 py-1.5 text-xs',
                  entry.isActive ? 'bg-accent text-accent-foreground' : 'hover:bg-accent/50',
                )}
              >
                <button
                  type="button"
                  className="flex items-center gap-2 min-w-0 flex-1 text-left"
                  title={entry.path}
                  onClick={() => {
                    if (!entry.isActive) void handleSwitch(entry.path)
                  }}
                >
                  <Check
                    className={cn(
                      'h-3.5 w-3.5 shrink-0',
                      entry.isActive ? 'opacity-100' : 'opacity-0',
                    )}
                  />
                  <div className="min-w-0 flex-1">
                    <div className="font-medium truncate">{entry.name}</div>
                    <div className="text-[10px] text-muted-foreground truncate">{entry.path}</div>
                  </div>
                </button>
                {confirming ? (
                  <div className="flex items-center gap-1 shrink-0">
                    <Button
                      size="sm"
                      variant="destructive"
                      className="h-6 px-2 text-[11px]"
                      onClick={() => void handleForget(entry.path, entry.isActive)}
                    >
                      {t('common.remove', { defaultValue: 'Remove' })}
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      className="h-6 px-1.5 text-[11px]"
                      onClick={() => setConfirmRemovePath(null)}
                    >
                      {t('common.cancel', { defaultValue: 'Cancel' })}
                    </Button>
                  </div>
                ) : (
                  <Button
                    size="icon"
                    variant="ghost"
                    className="h-6 w-6 shrink-0 text-muted-foreground hover:text-destructive"
                    onClick={() => setConfirmRemovePath(entry.path)}
                    title={t('common.remove', { defaultValue: 'Remove' })}
                  >
                    <Trash2 className="h-3 w-3" />
                  </Button>
                )}
              </div>
            )
          })}
        </div>
        <div className="mt-2 border-t pt-2">
          <Button
            variant="ghost"
            size="sm"
            className="w-full justify-start gap-2 h-8 text-xs"
            onClick={() => void handleAdd()}
          >
            <Plus className="h-3.5 w-3.5" />
            {t('projects.workspaceGate.chooseDifferentFolder', { defaultValue: 'Choose folder…' })}
          </Button>
        </div>
      </PopoverContent>
    </Popover>
  )
}
