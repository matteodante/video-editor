import { memo, useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { FolderPlus, RefreshCw, Search, ShieldCheck, Trash2, X } from 'lucide-react'
import { ScrollArea } from '@/components/ui/scroll-area'
import { cn } from '@/shared/ui/cn'
import type { AudioPluginFormat, PluginScanSummary, ScannedAudioPlugin } from './types'

const ALL_SCANNER_FORMATS: readonly AudioPluginFormat[] = ['clap', 'vst3', 'audioUnit']

export function isMacOsPlatform(): boolean {
  if (typeof navigator === 'undefined') return false
  return navigator.platform.toLowerCase().includes('mac')
}

export interface PluginScannerDialogProps {
  readonly open: boolean
  readonly scanning: boolean
  readonly customDirectories: readonly string[]
  readonly enabledFormats: readonly AudioPluginFormat[]
  readonly summary: PluginScanSummary | null
  readonly embedded?: boolean
  readonly onToggleFormat: (format: AudioPluginFormat) => void
  readonly onAddDirectory: (path: string) => void
  readonly onRemoveDirectory: (path: string) => void
  readonly onScanNow: () => void
  readonly onSelectPlugin?: (plugin: ScannedAudioPlugin) => void
  readonly onClose: () => void
}

/**
 * Audio Plugin Scanner settings panel allowing users to configure CLAP, VST3, and (on macOS)
 * AudioUnit search directories, trigger out-of-process crash-isolated scanning, and filter
 * discovered plugins.
 */
export const PluginScannerDialog = memo(function PluginScannerDialog({
  open,
  scanning,
  customDirectories,
  enabledFormats,
  summary,
  embedded = false,
  onToggleFormat,
  onAddDirectory,
  onRemoveDirectory,
  onScanNow,
  onSelectPlugin,
  onClose,
}: PluginScannerDialogProps) {
  const { t } = useTranslation()
  const [folderDraft, setFolderDraft] = useState('')
  const [searchQuery, setSearchQuery] = useState('')
  const visibleFormats = useMemo(
    () =>
      isMacOsPlatform()
        ? ALL_SCANNER_FORMATS
        : ALL_SCANNER_FORMATS.filter((fmt) => fmt !== 'audioUnit'),
    [],
  )

  useEffect(() => {
    if (!open || embedded || typeof window === 'undefined') return
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault()
        onClose()
      }
    }
    window.addEventListener('keydown', handleKeyDown)
    return () => window.removeEventListener('keydown', handleKeyDown)
  }, [embedded, onClose, open])

  const filteredPlugins = useMemo(() => {
    const plugins = summary?.plugins ?? []
    const q = searchQuery.trim().toLowerCase()
    return plugins.filter((plugin) => {
      if (!enabledFormats.includes(plugin.format) && plugin.format !== 'builtinTest') {
        return false
      }
      if (!q) return true
      return (
        plugin.name.toLowerCase().includes(q) ||
        plugin.vendor.toLowerCase().includes(q) ||
        plugin.category.toLowerCase().includes(q)
      )
    })
  }, [enabledFormats, searchQuery, summary])

  if (!open) return null

  const submitDirectory = () => {
    const trimmed = folderDraft.trim()
    if (!trimmed) return
    onAddDirectory(trimmed)
    setFolderDraft('')
  }

  return (
    <div
      role={embedded ? undefined : 'dialog'}
      aria-label={embedded ? undefined : t('audioPlugins.scanner.title')}
      data-plugin-scanner-dialog="true"
      className="flex w-[480px] max-w-full flex-col gap-3 rounded-lg border border-border bg-background p-4 text-xs shadow-xl"
    >
      <div className="flex items-start justify-between gap-2 border-b border-border/60 pb-2">
        <div>
          <h3 className="text-sm font-semibold text-foreground">{t('audioPlugins.scanner.title')}</h3>
          <p className="mt-0.5 text-[11px] text-muted-foreground">
            {t('audioPlugins.scanner.description')}
          </p>
        </div>
        <button
          type="button"
          aria-label={t('audioPlugins.scanner.close')}
          onClick={onClose}
          className="flex h-6 w-6 items-center justify-center rounded text-muted-foreground hover:bg-muted hover:text-foreground"
        >
          <X className="h-3.5 w-3.5" />
        </button>
      </div>

      <div className="flex items-center gap-1.5 rounded border border-emerald-500/30 bg-emerald-950/30 px-2.5 py-1.5 text-[11px] text-emerald-200">
        <ShieldCheck className="h-3.5 w-3.5 shrink-0 text-emerald-400" />
        <span>{t('audioPlugins.scanner.isolationHint')}</span>
      </div>

      <div className="flex flex-col gap-1">
        <span className="text-[11px] font-medium text-muted-foreground">
          {t('audioPlugins.scanner.formatsLabel')}
        </span>
        <div className="flex flex-wrap gap-1.5">
          {visibleFormats.map((fmt) => {
            const active = enabledFormats.includes(fmt)
            return (
              <button
                key={fmt}
                type="button"
                aria-pressed={active}
                data-plugin-format-toggle={fmt}
                onClick={() => onToggleFormat(fmt)}
                className={cn(
                  'rounded px-2 py-1 text-[11px] font-semibold transition-colors',
                  active
                    ? 'bg-sky-600 text-white'
                    : 'bg-muted/50 text-muted-foreground hover:bg-muted',
                )}
              >
                {t(`audioPlugins.formats.${fmt}`)}
              </button>
            )
          })}
        </div>
      </div>

      <div className="flex flex-col gap-1.5">
        <span className="text-[11px] font-medium text-muted-foreground">
          {t('audioPlugins.scanner.directoriesLabel')}
        </span>
        <div className="flex gap-1.5">
          <input
            type="text"
            value={folderDraft}
            onChange={(e) => setFolderDraft(e.currentTarget.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter') submitDirectory()
            }}
            placeholder={t('audioPlugins.scanner.addDirectoryPlaceholder')}
            aria-label={t('audioPlugins.scanner.addDirectoryPlaceholder')}
            data-plugin-dir-input="true"
            className="h-7 min-w-0 flex-1 rounded border border-input bg-background px-2 text-xs"
          />
          <button
            type="button"
            data-plugin-dir-add="true"
            onClick={submitDirectory}
            className="inline-flex h-7 items-center gap-1 rounded bg-muted px-2 text-[11px] font-medium hover:bg-muted/80"
          >
            <FolderPlus className="h-3.5 w-3.5" />
            {t('audioPlugins.scanner.addDirectory')}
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
                  aria-label={t('audioPlugins.scanner.removeDirectory', { path: dir })}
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
            placeholder={t('audioPlugins.scanner.searchPlaceholder')}
            aria-label={t('audioPlugins.scanner.searchPlaceholder')}
            data-plugin-search-input="true"
            className="h-7 w-full rounded border border-input bg-background pl-7 pr-2 text-xs"
          />
        </div>
        <button
          type="button"
          disabled={scanning}
          data-plugin-scan-button="true"
          onClick={onScanNow}
          className="inline-flex h-7 shrink-0 items-center gap-1.5 rounded bg-sky-600 px-3 text-[11px] font-semibold text-white hover:bg-sky-500 disabled:opacity-50"
        >
          <RefreshCw className={cn('h-3.5 w-3.5', scanning && 'animate-spin')} />
          {scanning ? t('audioPlugins.scanner.scanning') : t('audioPlugins.scanner.scanNow')}
        </button>
      </div>

      {summary && (
        <div className="flex items-center justify-between text-[11px] text-muted-foreground">
          <span>
            {t('audioPlugins.scanner.summary', {
              count: summary.plugins.length,
              ms: Math.round(summary.elapsedMs),
            })}
          </span>
          {summary.failedPaths.length > 0 && (
            <span className="text-amber-400">
              {t('audioPlugins.scanner.failedSummary', { count: summary.failedPaths.length })}
            </span>
          )}
        </div>
      )}

      <ScrollArea className="max-h-[220px] rounded border border-border/60 p-1.5">
        {filteredPlugins.length === 0 ? (
          <p className="py-6 text-center text-[11px] text-muted-foreground">
            {t('audioPlugins.scanner.emptyResults')}
          </p>
        ) : (
          <div className="flex flex-col gap-1">
            {filteredPlugins.map((plugin) => (
              <div
                key={`${plugin.format}:${plugin.id}`}
                data-scanned-plugin={plugin.id}
                className="flex items-center justify-between gap-2 rounded px-2 py-1.5 hover:bg-muted/40"
              >
                <div className="min-w-0 flex-1">
                  <div className="flex items-center gap-1.5">
                    <span className="truncate font-medium text-foreground">{plugin.name}</span>
                    <span className="rounded bg-muted px-1 py-0.5 font-mono text-[9px] uppercase text-muted-foreground">
                      {t(`audioPlugins.formats.${plugin.format}`)}
                    </span>
                    {plugin.initialLatencySamples > 0 && (
                      <span className="font-mono text-[9px] text-sky-400">
                        {t('audioPlugins.scanner.latencyTag', {
                          samples: plugin.initialLatencySamples,
                        })}
                      </span>
                    )}
                  </div>
                  <div className="flex items-center gap-2 truncate text-[10px] text-muted-foreground">
                    <span className="truncate">{plugin.vendor}</span>
                    {plugin.version && <span className="shrink-0 font-mono">v{plugin.version}</span>}
                  </div>
                </div>
                {onSelectPlugin && (
                  <button
                    type="button"
                    onClick={() => onSelectPlugin(plugin)}
                    className="rounded bg-muted px-2 py-1 text-[10px] font-semibold hover:bg-sky-600 hover:text-white"
                  >
                    {t('audioPlugins.rack.addPlugin')}
                  </button>
                )}
              </div>
            ))}
          </div>
        )}
      </ScrollArea>
    </div>
  )
})
