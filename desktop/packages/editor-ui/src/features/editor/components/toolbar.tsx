import { memo, useEffect, useMemo, useRef, useState, type ComponentProps } from 'react'
import { useNavigate } from '@tanstack/react-router'
import { useTranslation } from 'react-i18next'
import {
  ArrowLeft,
  BookOpen,
  Bug,
  Captions,
  ChevronDown,
  Download,
  FileInput,
  FolderArchive,
  Grid2x2,
  History,
  Keyboard,
  ListVideo,
  Plug,
  Save,
  Settings,
  Video,
  Wrench,
} from 'lucide-react'
import { toast } from 'sonner'
import { Button } from '@/components/ui/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { Separator } from '@/components/ui/separator'
import { LocalInferenceStatusPill } from './local-inference-status-pill'
import { ProjectDebugPanel } from './project-debug-panel'
import { SettingsDialog } from './settings-dialog'
import { ShortcutsDialog } from './shortcuts-dialog'
import { UnsavedChangesDialog } from './unsaved-changes-dialog'
import { WorkspaceSwitcher } from './workspace-switcher'
import { WhatsNewDialog } from './whats-new-dialog'
import { hasUnseenChangelog } from './whats-new-seen'
import { EDITOR_LAYOUT_CSS_VALUES } from '@/config/editor-layout'
import { formatHotkeyBinding } from '@/config/hotkeys'
import { cn } from '@/shared/ui/cn'
import { storePendingDrafts } from '@/shared/ui/property-controls'
import { LanguageSwitcher } from '@/shared/ui/language-switcher'
import { formatProjectFps } from '@/features/editor/deps/projects'
import { useResolvedHotkeys } from '@/features/editor/deps/settings'
import { useDebugStore } from '@/features/editor/stores/debug-store'
import { useEditorExtensions } from '@/extensions'
import { collectProjectMissingExtensionFiles } from '@/shared/utils/missing-extension-files'
import {
  useCompositionNavigationStore,
  useCompositionsStore,
  useItemsStore,
  useMediaDependencyStore,
  useTimelineSettingsStore,
} from '@/features/editor/deps/timeline-store'
import { useMediaLibraryStore } from '@/features/editor/deps/media-library'
import { formatDuration } from '@/shared/utils/time-utils'
import { CaptionsDialog, captionsBridge, type CaptionsDialogMode } from '@/features/captions'
import { SecondMonitorControl } from '@/features/workspaces'
import { useMulticamStore } from '@/features/multicam'
import type { AeImportReport, WasmPluginDescriptor } from '@/features/plugins'
import { getHostBridge } from '@/studio/desktop/bridge'
import {
  ToolbarFeatureDialogs,
  mapAeReport,
  mapWasmDescriptor,
} from './toolbar-feature-dialogs'

const SAVE_ANIMATION_MIN_MS = 1800

const SaveDirtyIndicator = memo(function SaveDirtyIndicator() {
  const isDirty = useTimelineSettingsStore((state) => state.isDirty)
  return isDirty ? (
    <span className="absolute -right-1 -top-1 h-2 w-2 rounded-full bg-primary" />
  ) : null
})

interface ToolbarProps {
  projectId: string
  project: {
    id: string
    name: string
    width: number
    height: number
    fps: number
  }
  onSave?: () => Promise<void>
  onExport?: () => void
  onExportBundle?: () => void
  onCollectProject?: () => void
  onOpenRenderQueue?: () => void
  renderQueueCount?: number
}

export const Toolbar = memo(function Toolbar({
  projectId,
  project,
  onSave,
  onExport,
  onExportBundle,
  onCollectProject,
  onOpenRenderQueue,
  renderQueueCount = 0,
}: ToolbarProps) {
  const navigate = useNavigate()
  const { t } = useTranslation()
  const hotkeys = useResolvedHotkeys()
  const [showUnsavedDialog, setShowUnsavedDialog] = useState(false)
  const [showShortcutsDialog, setShowShortcutsDialog] = useState(false)
  const [showSettingsDialog, setShowSettingsDialog] = useState(false)
  const [showWhatsNewDialog, setShowWhatsNewDialog] = useState(false)
  const [hasUnseenWhatsNew, setHasUnseenWhatsNew] = useState(false)
  const [captionsDialogMode, setCaptionsDialogMode] = useState<CaptionsDialogMode | null>(null)
  const [interchangeMode, setInterchangeMode] = useState<'export' | 'import' | null>(null)
  const [showOfxManager, setShowOfxManager] = useState(false)
  const [wasmCandidate, setWasmCandidate] = useState<{
    path: string
    plugin: WasmPluginDescriptor
  } | null>(null)
  const [aeReport, setAeReport] = useState<AeImportReport | null>(null)
  const [aeProjectJson, setAeProjectJson] = useState<string | null>(null)
  const hasCaptionFiles = captionsBridge() !== null
  const [isSaveAnimating, setIsSaveAnimating] = useState(false)
  const [saveAnimationKey, setSaveAnimationKey] = useState(0)
  const saveAnimationTimeoutRef = useRef<number | undefined>(undefined)
  const items = useItemsStore((state) => state.items)
  const compositions = useCompositionsStore((state) => state.compositions)
  const activeCompositionId = useCompositionNavigationStore((state) => state.activeCompositionId)
  const stashStack = useCompositionNavigationStore((state) => state.stashStack)
  const mainHolder = useCompositionNavigationStore((state) => state.mainHolder)
  const { missingFilesOf, headerActions } = useEditorExtensions()
  const maxItemEndFrame = useItemsStore((state) => state.maxItemEndFrame)
  const mediaDependencyIds = useMediaDependencyStore((state) => state.mediaIds)
  const brokenMediaIds = useMediaLibraryStore((state) => state.brokenMediaIds)
  const activeComposition = useMemo(
    () =>
      activeCompositionId
        ? compositions.find((comp) => comp.id === activeCompositionId)
        : undefined,
    [activeCompositionId, compositions],
  )
  const displayWidth = activeComposition?.width ?? project?.width
  const displayHeight = activeComposition?.height ?? project?.height
  const displayFps = activeComposition?.fps ?? project?.fps ?? 0
  const projectSummary = useMemo(
    () => {
      const projectMediaIds = new Set(mediaDependencyIds)
      const brokenMediaCount = brokenMediaIds.filter((mediaId) => projectMediaIds.has(mediaId)).length
      const stashedTimelines = mainHolder ? [...stashStack, mainHolder] : stashStack
      const missingExtensionCount = collectProjectMissingExtensionFiles({
        activeItems: items,
        activeCompositionId,
        stashedTimelines,
        compositions,
        missingFilesOf,
      }).files.length
      return {
        durationSeconds: displayFps > 0 ? maxItemEndFrame / displayFps : 0,
        clipCount: items.length,
        mediaCount: mediaDependencyIds.length,
        brokenMediaCount: brokenMediaCount + missingExtensionCount,
      }
    },
    [
      activeCompositionId,
      brokenMediaIds,
      compositions,
      displayFps,
      items,
      mainHolder,
      maxItemEndFrame,
      mediaDependencyIds,
      missingFilesOf,
      stashStack,
    ],
  )

  useEffect(() => {
    setHasUnseenWhatsNew(hasUnseenChangelog())
  }, [])

  useEffect(() => {
    return () => {
      if (saveAnimationTimeoutRef.current !== undefined) {
        window.clearTimeout(saveAnimationTimeoutRef.current)
      }
    }
  }, [])

  const openWhatsNew = () => {
    setHasUnseenWhatsNew(false)
    setShowWhatsNewDialog(true)
  }

  const handlePickWasmPlugin = async () => {
    const host = getHostBridge()
    if (!host?.plugins || !host.files) {
      toast.error(t('interchange.errors.engineUnavailable'))
      return
    }
    const wasmPath = await host.files.pickOpenFile({
      filters: [{ name: 'WebAssembly Plugin', extensions: ['wasm'] }],
    })
    if (!wasmPath) return
    try {
      const descriptor = await host.plugins.validateWasmPlugin(wasmPath, { register: false })
      setWasmCandidate({ path: wasmPath, plugin: mapWasmDescriptor(descriptor) })
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err))
    }
  }

  const handleImportAeBridge = async () => {
    const host = getHostBridge()
    if (!host?.plugins) {
      toast.error(t('interchange.errors.engineUnavailable'))
      return
    }
    const jsonText = await new Promise<string | null>((resolve, reject) => {
      const input = document.createElement('input')
      input.type = 'file'
      input.accept = '.json,application/json'
      input.style.display = 'none'
      let settled = false
      const finish = (value: string | null, err?: unknown) => {
        if (settled) return
        settled = true
        input.remove()
        if (err !== undefined) reject(err)
        else resolve(value)
      }
      input.addEventListener('change', () => {
        const file = input.files?.[0]
        if (!file) {
          finish(null)
          return
        }
        void file.text().then(
          (text) => finish(text),
          (err) => finish(null, err),
        )
      })
      input.addEventListener('cancel', () => finish(null))
      document.body.appendChild(input)
      input.click()
    }).catch((err: unknown) => {
      toast.error(err instanceof Error ? err.message : String(err))
      return null
    })
    if (jsonText === null) return
    try {
      const result = await host.plugins.importAeBridgeJson(jsonText || '{}', project.name)
      setAeProjectJson(result.projectJson ?? null)
      setAeReport(mapAeReport(result.report))
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err))
    }
  }

  const handleOpenUserGuide = () => {
    const docsUrl =
      typeof window !== 'undefined' ? new URL('/docs', window.location.href).toString() : '/docs'
    const host = getHostBridge()
    if (docsUrl.startsWith('https://') && host?.shell?.openExternal) {
      void host.shell.openExternal(docsUrl)
      return
    }
    const opened =
      typeof window !== 'undefined' ? window.open(docsUrl, '_blank', 'noopener,noreferrer') : null
    if (!opened && !host) {
      void navigate({ to: '/docs' })
    }
  }

  const handleBackClick = () => {
    storePendingDrafts()
    if (useTimelineSettingsStore.getState().isDirty) {
      setShowUnsavedDialog(true)
    } else {
      navigate({ to: '/projects' })
    }
  }

  const handleSave = async () => {
    const startedAt = performance.now()
    const finishSaveAnimation = () => {
      const remainingMs = Math.max(0, SAVE_ANIMATION_MIN_MS - (performance.now() - startedAt))

      saveAnimationTimeoutRef.current = window.setTimeout(() => {
        setIsSaveAnimating(false)
        saveAnimationTimeoutRef.current = undefined
      }, remainingMs)
    }

    if (saveAnimationTimeoutRef.current !== undefined) {
      window.clearTimeout(saveAnimationTimeoutRef.current)
    }

    setSaveAnimationKey((key) => key + 1)
    setIsSaveAnimating(true)

    if (onSave) {
      try {
        await onSave()
      } finally {
        finishSaveAnimation()
      }
    } else {
      finishSaveAnimation()
    }
  }

  const saveHotkey = formatHotkeyBinding(hotkeys.SAVE)
  const exportHotkey = formatHotkeyBinding(hotkeys.EXPORT)
  const saveTooltip = saveHotkey ? `${t('toolbar.save')} (${saveHotkey})` : t('toolbar.save')
  const exportTooltip = exportHotkey
    ? `${t('toolbar.export')} (${exportHotkey})`
    : t('toolbar.export')
  const toolsLabel = t('toolbar.tools', { defaultValue: 'Tools' })
  const detailedSpecs = t('toolbar.specsDetailed', {
    width: displayWidth,
    height: displayHeight,
    fps: displayFps > 0 ? formatProjectFps(displayFps) : undefined,
    duration: formatDuration(projectSummary.durationSeconds),
    clips: projectSummary.clipCount,
    media: projectSummary.mediaCount,
    missing: projectSummary.brokenMediaCount,
  })
  const compactSpecs = t('toolbar.specs', {
    width: displayWidth,
    height: displayHeight,
    fps: displayFps > 0 ? formatProjectFps(displayFps) : undefined,
  })
  type ToolbarFeatureDialogsPropsWithAeProject = ComponentProps<typeof ToolbarFeatureDialogs> & {
    aeProjectJson?: string | null
  }
  const featureDialogProps: ToolbarFeatureDialogsPropsWithAeProject = {
    project,
    interchangeMode,
    onCloseInterchange: () => setInterchangeMode(null),
    ofxManagerOpen: showOfxManager,
    onCloseOfxManager: () => setShowOfxManager(false),
    wasmCandidate,
    onCloseWasmCandidate: () => setWasmCandidate(null),
    aeReport,
    aeProjectJson,
    onCloseAeReport: () => {
      setAeReport(null)
      setAeProjectJson(null)
    },
  }

  return (
    <div
      className="panel-header flex flex-shrink-0 items-center gap-1.5 min-[1360px]:gap-2 border-b border-border px-2 min-[1360px]:px-2.5 overflow-hidden"
      style={{ height: EDITOR_LAYOUT_CSS_VALUES.toolbarHeight }}
      role="toolbar"
      aria-label={t('toolbar.ariaLabel')}
    >
      <div className="flex min-w-0 shrink items-center gap-1.5 min-[1360px]:gap-2">
        <Button
          variant="ghost"
          size="icon"
          className="h-7 w-7 shrink-0"
          onClick={handleBackClick}
          data-tooltip={t('toolbar.backToProjects')}
          data-tooltip-side="right"
          aria-label={t('toolbar.backToProjectsAria')}
        >
          <ArrowLeft className="h-3.5 w-3.5" />
        </Button>

        <UnsavedChangesDialog
          open={showUnsavedDialog}
          onOpenChange={setShowUnsavedDialog}
          onSave={handleSave}
          projectName={project?.name}
        />

        <Separator orientation="vertical" className="hidden min-[1360px]:block h-4 shrink-0" />

        <div
          className="flex min-w-[72px] max-w-[140px] min-[1360px]:max-w-[300px] flex-col -space-y-0.5"
          data-testid="toolbar-project-specs"
          data-tooltip={detailedSpecs}
          data-tooltip-side="bottom"
        >
          <h1 className="truncate text-xs font-medium leading-tight">
            {project?.name || t('common.untitledProject')}
          </h1>
          <span className="truncate font-mono tabular-nums text-[10px] leading-tight text-muted-foreground min-[1360px]:hidden">
            {compactSpecs}
          </span>
          <span className="hidden truncate font-mono tabular-nums text-[10px] leading-tight text-muted-foreground min-[1360px]:inline">
            {detailedSpecs}
          </span>
        </div>
      </div>

      <div className="flex flex-1 min-w-0 items-center justify-center gap-1 min-[1360px]:gap-1.5 overflow-x-auto [scrollbar-width:none] [&::-webkit-scrollbar]:hidden">
        <WorkspaceSwitcher />
        <SecondMonitorControl />
      </div>

      <LocalInferenceStatusPill />

      <ShortcutsDialog open={showShortcutsDialog} onOpenChange={setShowShortcutsDialog} />

      <SettingsDialog open={showSettingsDialog} onOpenChange={setShowSettingsDialog} />

      <WhatsNewDialog open={showWhatsNewDialog} onOpenChange={setShowWhatsNewDialog} />

      <CaptionsDialog mode={captionsDialogMode} onClose={() => setCaptionsDialogMode(null)} />

      <ToolbarFeatureDialogs {...featureDialogProps} />

      <div className="flex shrink-0 min-w-0 items-center gap-1">
        {(import.meta.env.DEV || import.meta.env.VITE_SHOW_DEBUG_PANEL === 'true') && (
          <DebugPopover projectId={projectId} />
        )}

        <Separator orientation="vertical" className="hidden min-[1360px]:block h-4" />

        {headerActions && headerActions.length > 0 && (
          <div className="flex min-w-0 max-w-[170px] min-[1360px]:max-w-none items-center gap-1 overflow-hidden [&_button]:max-w-full [&_button]:truncate">
            {headerActions.map((Action, index) => (
              <Action key={index} />
            ))}
          </div>
        )}
        <Button
          variant="outline"
          size="icon"
          className="h-7 w-7"
          onClick={handleOpenUserGuide}
          data-tooltip={t('toolbar.userGuide', { defaultValue: 'User Guide' })}
          data-tooltip-side="bottom"
          aria-label={t('toolbar.userGuide', { defaultValue: 'User Guide' })}
        >
          <BookOpen className="h-3.5 w-3.5" />
        </Button>
        <Button
          variant="outline"
          size="icon"
          className="h-7 w-7 relative"
          onClick={openWhatsNew}
          data-tooltip={t('toolbar.whatsNew')}
          data-tooltip-side="bottom"
          aria-label={t('toolbar.whatsNewAria')}
        >
          <History className="h-3.5 w-3.5" />
          {hasUnseenWhatsNew && (
            <span
              className="absolute top-1 right-1 h-1.5 w-1.5 rounded-full bg-primary"
              aria-hidden="true"
            />
          )}
        </Button>
        <Button
          variant="outline"
          size="icon"
          className="h-7 w-7"
          onClick={() => setShowSettingsDialog(true)}
          data-tooltip={t('toolbar.settings')}
          data-tooltip-side="bottom"
          aria-label={t('toolbar.settings')}
        >
          <Settings className="h-3.5 w-3.5" />
        </Button>
        <Button
          variant="outline"
          size="icon"
          className="h-7 w-7"
          onClick={() => setShowShortcutsDialog(true)}
          data-tooltip={t('toolbar.keyboardShortcuts')}
          data-tooltip-side="bottom"
          aria-label={t('toolbar.keyboardShortcutsAria')}
        >
          <Keyboard className="h-3.5 w-3.5" />
        </Button>
        <LanguageSwitcher size="sm" align="end" side="bottom" />

        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button
              variant="outline"
              size="icon"
              className="h-7 w-7"
              data-testid="toolbar-tools-menu"
              data-tooltip={toolsLabel}
              data-tooltip-side="bottom"
              aria-label={toolsLabel}
            >
              <Wrench className="h-3.5 w-3.5" />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            <DropdownMenuItem
              onClick={() => useMulticamStore.getState().openSyncDialog()}
              className="gap-2"
              data-testid="toolbar-multicam-sync-entry"
            >
              <Grid2x2 className="h-4 w-4" />
              {t('multicam.syncDialog.title')}
            </DropdownMenuItem>
            <DropdownMenuSeparator />
            <DropdownMenuItem
              onClick={() => setShowOfxManager(true)}
              className="gap-2"
              data-testid="toolbar-ofx-plugins-entry"
            >
              <Plug className="h-4 w-4" />
              {t('plugins.manager.title')}
            </DropdownMenuItem>
            <DropdownMenuItem
              onClick={() => {
                void handlePickWasmPlugin()
              }}
              className="gap-2"
              data-testid="toolbar-wasm-install-entry"
            >
              <Plug className="h-4 w-4" />
              {t('wasmAe.installDialog.title')}
            </DropdownMenuItem>
            <DropdownMenuSeparator />
            {hasCaptionFiles && (
              <DropdownMenuItem
                onClick={() => setCaptionsDialogMode('import')}
                className="gap-2"
                data-testid="captions-import-entry"
              >
                <FileInput className="h-4 w-4" />
                {t('toolbar.importCaptions')}
              </DropdownMenuItem>
            )}
            <DropdownMenuItem
              onClick={() => setInterchangeMode('import')}
              className="gap-2"
              data-testid="toolbar-interchange-import-entry"
            >
              <FileInput className="h-4 w-4" />
              {t('interchange.modes.import')}
            </DropdownMenuItem>
            <DropdownMenuItem
              onClick={() => {
                void handleImportAeBridge()
              }}
              className="gap-2"
              data-testid="toolbar-ae-import-entry"
            >
              <FileInput className="h-4 w-4" />
              {t('wasmAe.aeImportDialog.title')}
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>

        <Separator orientation="vertical" className="hidden min-[1360px]:block h-4" />

        {/* Actions */}
        <Button
          variant="outline"
          size="icon"
          className="h-7 w-7 relative"
          onClick={() => {
            void handleSave().catch(() => {
              // runProjectSave already notified the user; keep the toolbar button click settled.
            })
          }}
          data-testid="toolbar-save-btn"
          data-tooltip={saveTooltip}
          data-tooltip-side="bottom"
          aria-label={t('toolbar.saveAria')}
        >
          <div className="relative flex items-center justify-center">
            {isSaveAnimating ? (
              <SaveAnimationIcon key={saveAnimationKey} className="h-4 w-4" />
            ) : (
              <Save className="h-3.5 w-3.5" />
            )}
            <SaveDirtyIndicator />
          </div>
        </Button>

        {onOpenRenderQueue && (
          <Button
            variant="outline"
            size="icon"
            className="h-7 w-7 relative"
            onClick={onOpenRenderQueue}
            data-tooltip={t('toolbar.renderQueue')}
            data-tooltip-side="bottom"
            aria-label={t('toolbar.renderQueueAria')}
          >
            <ListVideo className="h-3.5 w-3.5" />
            {renderQueueCount > 0 && (
              <span className="absolute -right-1 -top-1 flex h-3.5 min-w-3.5 items-center justify-center rounded-full bg-primary px-1 text-[10px] font-medium leading-none text-primary-foreground">
                {renderQueueCount}
              </span>
            )}
          </Button>
        )}

        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button
              size="sm"
              className="h-7 gap-1 min-[1360px]:gap-1.5 px-2 min-[1360px]:px-2.5 text-xs shrink-0"
              data-testid="toolbar-export-menu"
              data-tooltip={exportTooltip}
              data-tooltip-side="bottom"
            >
              <Download className="h-3.5 w-3.5 shrink-0" />
              <span className="max-w-[82px] truncate min-[1360px]:max-w-none">
                {t('toolbar.export')}
              </span>
              <ChevronDown className="h-3 w-3 shrink-0" />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            <DropdownMenuItem onClick={onExport} className="gap-2">
              <Video className="h-4 w-4" />
              <span className="flex-1">{t('toolbar.exportVideo')}</span>
              {exportHotkey && (
                <span className="ml-2 text-xs text-muted-foreground">{exportHotkey}</span>
              )}
            </DropdownMenuItem>
            <DropdownMenuItem onClick={onExportBundle} className="gap-2">
              <FolderArchive className="h-4 w-4" />
              {t('toolbar.downloadProjectZip')}
            </DropdownMenuItem>
            {onCollectProject && (
              <DropdownMenuItem
                onClick={onCollectProject}
                className="gap-2"
                data-testid="toolbar-collect-project-entry"
              >
                <FolderArchive className="h-4 w-4" />
                {t('workspaces.collect.menuAction')}
              </DropdownMenuItem>
            )}
            {hasCaptionFiles && (
              <>
                <DropdownMenuSeparator />
                <DropdownMenuItem
                  onClick={() => setCaptionsDialogMode('export')}
                  className="gap-2"
                  data-testid="captions-export-entry"
                >
                  <Captions className="h-4 w-4" />
                  {t('toolbar.exportCaptions')}
                </DropdownMenuItem>
              </>
            )}
            <DropdownMenuSeparator />
            <DropdownMenuItem
              onClick={() => setInterchangeMode('export')}
              className="gap-2"
              data-testid="toolbar-interchange-export-entry"
            >
              <Download className="h-4 w-4" />
              {t('interchange.modes.export')}
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
    </div>
  )
})

function SaveAnimationIcon({ className }: { className?: string }) {
  return (
    <svg
      className={className}
      version="1.1"
      id="L6"
      xmlns="http://www.w3.org/2000/svg"
      x="0px"
      y="0px"
      viewBox="12 12 76 76"
      enableBackground="new 12 12 76 76"
      xmlSpace="preserve"
      aria-hidden="true"
    >
      <rect fill="none" stroke="currentColor" strokeWidth="4" x="25" y="25" width="50" height="50">
        <animateTransform
          attributeName="transform"
          dur="0.5s"
          from="0 50 50"
          to="180 50 50"
          type="rotate"
          id="strokeBox"
          attributeType="XML"
          begin="rectBox.end"
        />
      </rect>
      <rect x="27" y="27" fill="currentColor" width="46" height="50">
        <animate
          attributeName="height"
          dur="1.3s"
          attributeType="XML"
          from="50"
          to="0"
          id="rectBox"
          fill="freeze"
          begin="0s;strokeBox.end"
        />
      </rect>
    </svg>
  )
}

function DebugPopover({ projectId }: { projectId: string }) {
  const { t } = useTranslation()
  const debugPanelOpen = useDebugStore((s) => s.debugPanelOpen)
  const setDebugPanelOpen = useDebugStore((s) => s.setDebugPanelOpen)

  return (
    <Popover open={debugPanelOpen} onOpenChange={setDebugPanelOpen}>
      <PopoverTrigger asChild>
        <Button
          variant="outline"
          size="icon"
          className={cn(
            'h-7 w-7',
            debugPanelOpen && 'bg-amber-500/20 border-amber-500/50 text-amber-400',
          )}
          data-tooltip={debugPanelOpen ? undefined : t('toolbar.debugPanel')}
          data-tooltip-side="bottom"
          aria-label={t('toolbar.debugPanelAria')}
        >
          <Bug className="h-4 w-4" />
        </Button>
      </PopoverTrigger>
      <PopoverContent
        align="end"
        sideOffset={8}
        className="w-64 p-0 bg-zinc-900 border-zinc-700 text-zinc-100"
      >
        <ProjectDebugPanel projectId={projectId} />
      </PopoverContent>
    </Popover>
  )
}
