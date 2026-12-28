import { memo, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { FolderPlus, RefreshCw, Search, ShieldCheck, Trash2, X } from 'lucide-react'
import { ScrollArea } from '@/components/ui/scroll-area'
import { cn } from '@/shared/ui/cn'
import { activeGpuBackends } from './ofx-commands'
import type { OfxPluginDescriptor, OfxScanReport } from './types'

export interface OfxPluginManagerDialogProps {
  readonly open: boolean
  readonly scanning: boolean
  readonly customDirectories: readonly string[]
  readonly disabledPluginIds: ReadonlySet<string>
  readonly report: OfxScanReport | null
  readonly onAddDirectory: (path: string) => void
  readonly onRemoveDirectory: (path: string) => void
  readonly onTogglePluginEnabled: (pluginId: string, enabled: boolean) => void
  readonly onScanNow: () => void
  readonly onAddEffect?: (plugin: OfxPluginDescriptor) => void
  readonly onClose: () => void
}

/**
 * OpenFX 1.5 Plugin Manager dialog for configuring custom bundle search paths, triggering
 * crash-isolated out-of-process scans, enabling or disabling individual plugins, and inspecting
 * advertised OpenFX 1.5 GPU render properties.
 */
export const OfxPluginManagerDialog = memo(function OfxPluginManagerDialog({
  open,
  scanning,
  customDirectories,
  disabledPluginIds,
  report,
  onAddDirectory,
  onRemoveDirectory,
  onTogglePluginEnabled,
  onScanNow,
  onAddEffect,
  onClose,
}: OfxPluginManagerDialogProps) {
  const { t } = useTranslation()
  const [folderDraft, setFolderDraft] = useState('')
  const [searchQuery, setSearchQuery] = useState('')

  const filteredPlugins = useMemo(() => {
    const plugins = report?.plugins ?? []
    const q = searchQuery.trim().toLowerCase()
    if (!q) return plugins
    return plugins.filter(
      (plugin) =>
        plugin.name.toLowerCase().includes(q) ||
        plugin.id.toLowerCase().includes(q) ||
        plugin.grouping.toLowerCase().includes(q),
    )
  }, [report, searchQuery])

  if (!open) return null

  const submitDirectory = () => {
    const trimmed = folderDraft.trim()
    if (!trimmed) return
    onAddDirectory(trimmed)
    setFolderDraft('')
  }

  return (
    <div
      role="dialog"
      aria-label={t('plugins.manager.title')}
      data-ofx-plugin-manager="true"
      className="flex w-[520px] max-w-full flex-col gap-3 rounded-lg border border-border bg-background p-4 text-xs shadow-xl"
    >
      <div className="flex items-start justify-between gap-2 border-b border-border/60 pb-2">
        <div>
          <h3 className="text-sm font-semibold text-foreground">{t('plugins.manager.title')}</h3>
          <p className="mt-0.5 text-[11px] text-muted-foreground">
            {t('plugins.manager.description')}
          </p>
        </div>
        <button
          type="button"
          aria-label={t('plugins.manager.close')}
          onClick={onClose}
          className="flex h-6 w-6 items-center justify-center rounded text-muted-foreground hover:bg-muted hover:text-foreground"
        >
          <X className="h-3.5 w-3.5" />
        </button>
      </div>

      <div className="flex items-center gap-1.5 rounded border border-emerald-500/30 bg-emerald-950/30 px-2.5 py-1.5 text-[11px] text-emerald-200">
        <ShieldCheck className="h-3.5 w-3.5 shrink-0 text-emerald-400" />
        <span>{t('plugins.manager.isolationNotice')}</span>
      </div>

      <div className="flex flex-col gap-1.5">
        <span className="text-[11px] font-medium text-muted-foreground">
          {t('plugins.manager.directoriesLabel')}
        </span>
        <div className="flex gap-1.5">
          <input
            type="text"
            value={folderDraft}
            onChange={(e) => setFolderDraft(e.currentTarget.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter') submitDirectory()
            }}
            placeholder={t('plugins.manager.addDirectoryPlaceholder')}
            aria-label={t('plugins.manager.addDirectoryPlaceholder')}
            data-ofx-dir-input="true"
            className="h-7 min-w-0 flex-1 rounded border border-input bg-background px-2 text-xs"
          />
          <button
            type="button"
            data-ofx-dir-add="true"
            onClick={submitDirectory}
            className="inline-flex h-7 items-center gap-1 rounded bg-muted px-2 text-[11px] font-medium hover:bg-muted/80"
          >
            <FolderPlus className="h-3.5 w-3.5" />
            {t('plugins.manager.addDirectory')}
          </button>
        </div>
        {customDirectories.length > 0 && (
          <div className="flex flex-col gap-1">
            {customDirectories.map((dir) => (
              <div
                key={dir}
                className="flex items-center justify-between gap-2 rounded bg-muted/30 px-2 py-1 font-mono text-[10px]"
              >
                <span className="min-w-0 flex-1 truncate" title={dir}>
                  {dir}
                </span>
                <button
                  type="button"
                  aria-label={t('plugins.manager.removeDirectory', { path: dir })}
                  onClick={() => onRemoveDirectory(dir)}
                  className="text-muted-foreground hover:text-destructive"
                >
                  <Trash2 className="h-3 w-3" />
                </button>
              </div>
            ))}
          </div>
        )}
      </div>

      <div className="flex items-center justify-between gap-2">
        <div className="relative flex-1">
          <Search className="pointer-events-none absolute left-2 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground" />
          <input
            type="search"
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.currentTarget.value)}
            placeholder={t('plugins.manager.searchPlaceholder')}
            aria-label={t('plugins.manager.searchPlaceholder')}
            data-ofx-search-input="true"
            className="h-7 w-full rounded border border-input bg-background pl-7 pr-2 text-xs"
          />
        </div>
        <button
          type="button"
          disabled={scanning}
          data-ofx-scan-button="true"
          onClick={onScanNow}
          className="inline-flex h-7 shrink-0 items-center gap-1.5 rounded bg-primary px-3 text-[11px] font-medium text-primary-foreground hover:bg-primary/90 disabled:opacity-50"
        >
          <RefreshCw className={cn('h-3.5 w-3.5', scanning && 'animate-spin')} />
          {scanning ? t('plugins.manager.scanning') : t('plugins.manager.scanNow')}
        </button>
      </div>

      {report && (
        <div className="flex items-center justify-between text-[11px] text-muted-foreground">
          <span>
            {t('plugins.manager.summary', {
              count: report.plugins.length,
              ms: Math.round(report.elapsedMs),
            })}
          </span>
          {report.failedPaths.length > 0 && (
            <span className="text-amber-400">
              {t('plugins.manager.failedSummary', { count: report.failedPaths.length })}
            </span>
          )}
        </div>
      )}

      <ScrollArea className="max-h-[240px] rounded border border-border/60 p-1.5">
        {filteredPlugins.length === 0 ? (
          <p className="py-6 text-center text-[11px] text-muted-foreground">
            {t('plugins.manager.emptyResults')}
          </p>
        ) : (
          <div className="flex flex-col gap-1">
            {filteredPlugins.map((plugin) => {
              const enabled = !disabledPluginIds.has(plugin.id)
              const gpuBackends = activeGpuBackends(plugin)
              return (
                <div
                  key={plugin.id}
                  data-ofx-plugin-row={plugin.id}
                  className={cn(
                    'flex items-center justify-between gap-2 rounded px-2 py-1.5 hover:bg-muted/40',
                    !enabled && 'opacity-55',
                  )}
                >
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="truncate font-medium text-foreground">{plugin.name}</span>
                      <span className="rounded bg-muted px-1 py-0.5 font-mono text-[9px] text-muted-foreground">
                        {plugin.grouping}
                      </span>
                      {gpuBackends.length > 0 ? (
                        gpuBackends.map((backend) => (
                          <span
                            key={backend}
                            className="rounded bg-sky-500/20 px-1 py-0.5 font-mono text-[9px] uppercase text-sky-300"
                          >
                            {t(`plugins.gpu.${backend}`)}
                          </span>
                        ))
                      ) : (
                        <span className="rounded bg-muted/60 px-1 py-0.5 font-mono text-[9px] uppercase text-muted-foreground">
                          {t('plugins.gpu.cpuFloat32')}
                        </span>
                      )}
                    </div>
                    <div className="flex items-center gap-2 truncate text-[10px] text-muted-foreground">
                      <span className="truncate">{plugin.id}</span>
                      {plugin.version && <span className="shrink-0 font-mono">v{plugin.version}</span>}
                    </div>
                  </div>
                  <div className="flex shrink-0 items-center gap-1.5">
                    <button
                      type="button"
                      role="switch"
                      aria-checked={enabled}
                      aria-label={
                        enabled
                          ? t('plugins.manager.disablePlugin', { name: plugin.name })
                          : t('plugins.manager.enablePlugin', { name: plugin.name })
                      }
                      data-ofx-plugin-toggle={plugin.id}
                      onClick={() => onTogglePluginEnabled(plugin.id, !enabled)}
                      className={cn(
                        'rounded px-2 py-1 text-[10px] font-semibold transition-colors',
                        enabled
                          ? 'bg-emerald-600/80 text-white hover:bg-emerald-600'
                          : 'bg-muted text-muted-foreground hover:bg-muted/80',
                      )}
                    >
                      {enabled ? t('plugins.manager.enabled') : t('plugins.manager.disabled')}
                    </button>
                    {onAddEffect && enabled && (
                      <button
                        type="button"
                        data-ofx-plugin-add={plugin.id}
                        onClick={() => onAddEffect(plugin)}
                        className="rounded bg-sky-600 px-2 py-1 text-[10px] font-semibold text-white hover:bg-sky-500"
                      >
                        {t('plugins.manager.applyEffect')}
                      </button>
                    )}
                  </div>
                </div>
              )
            })}
          </div>
        )}
      </ScrollArea>
    </div>
  )
})
