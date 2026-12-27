import { useEffect, useState, useRef, useCallback, useMemo, memo, lazy, Suspense } from 'react'
import { useRouter } from '@tanstack/react-router'
import { useTranslation } from 'react-i18next'
import { createLogger, createOperationId } from '@/shared/logging/logger'
import { i18n } from '@/i18n'
import type { ProjectResolution } from '@/types/project'
import type { ImperativePanelHandle } from 'react-resizable-panels'
import { ResizablePanelGroup, ResizablePanel, ResizableHandle } from '@/components/ui/resizable'
import { ErrorBoundary } from '@/components/error-boundary'
import { Toolbar } from './toolbar'
import { MediaSidebar } from './media-sidebar'
import { TranscriptionPromptHost } from '@/features/editor/deps/transcription-prompt-host'
import { PropertiesSidebar } from './properties-sidebar'
import { PreviewArea } from './preview-area'
import { MotionPreviewArea, MotionTimelineDock } from './compose-workspace/compose-layout'
import { InteractionLockRegion } from './interaction-lock-region'
import { AudioMeterPanel } from './audio-meter-panel'
import {
  importTimeline,
  importBentoLayoutDialog,
  importFillerRemovalDialog,
  importReverseConformDialog,
  importSilenceRemovalDialog,
  useBentoLayoutDialogStore,
  useFillerRemovalDialogStore,
  useReverseConformDialogStore,
  useSilenceRemovalDialogStore,
} from '@/features/editor/deps/timeline-ui'
import { toast } from 'sonner'
import { isRevisionConflictError } from '@editor/host-bridge'
import { WorkspaceNotOwnedError } from '@/studio/agent/workspace-owner'
import { hydrateProjectLooksAfterLoad } from '@/studio/looks/store'
import { useEditorHotkeys } from '@/features/editor/hooks/use-editor-hotkeys'
import { AutoSaveController } from './auto-save-controller'
import {
  useTimelineShortcuts,
  useTransitionBreakageNotifications,
} from '@/features/editor/deps/timeline-hooks'
import { initTransitionChainSubscription } from '@/features/editor/deps/timeline-subscriptions'
import {
  TimelineSaveAbortedError,
  TimelineSessionUnsettledError,
  TimelineTransactionActiveError,
  loadTimeline,
  saveTimeline,
  toggleSnap,
  useCompositionNavigationStore,
  useCompositionsStore,
  useSessionStore,
  useTimelineSettingsStore,
} from '@/features/editor/deps/timeline-store'
import {
  importBundleExportDialog,
  importCollectProjectDialog,
} from '@/features/editor/deps/project-bundle'
import { useMediaLibraryStore, importProxyService } from '@/features/editor/deps/media-library'
import {
  importFilmstripCache,
  importGifFrameCache,
  importWaveformCache,
} from '@/features/editor/deps/timeline-cache'
import { useSettingsStore } from '@/features/editor/deps/settings'
import { useMaskEditorStore } from '@/features/editor/deps/preview'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSelectionStore } from '@/shared/state/selection'
import { useEditorStore } from '@/shared/state/editor'
import { clearPreviewAudioCache } from '@/features/editor/deps/composition-runtime'
import { useProjectStore } from '@/features/editor/deps/projects'
import {
  importExportDialog,
  importExportsDialog,
  useRenderQueueStore,
} from '@/features/editor/deps/export-contract'
import { getEditorLayout, getEditorLayoutCssVars } from '@/config/editor-layout'
import { EDITOR_WORKSPACE_TIMELINE_SIZE, type EditorWorkspaceId } from '@/config/editor-workspaces'
import {
  createProjectUpgradeBackup,
  formatProjectUpgradeBackupName,
} from '@/features/editor/deps/projects'
import { useClearKeyframesDialogStore } from '@/shared/state/clear-keyframes-dialog'
import { useTtsGenerateDialogStore } from '@/shared/state/tts-generate-dialog'
import { useProjectMediaMatchDialogStore } from '@/shared/state/project-media-match-dialog'
import { rememberLastEditorProjectId } from '@/shared/projects/last-editor-project'
import {
  importEmbeddedSubtitleTrackPickerHost,
  importSubtitleScanProgressDialog,
  useEmbeddedSubtitlePickerStore,
  useSubtitleScanProgressStore,
} from '@/features/editor/deps/media-library'
import { IoDragReadout } from '@/shared/timeline/io-range'
import { SessionRecoveryDialog } from './session-recovery-dialog'
import { SessionRefusalNotice } from './session-refusal-notice'
import { ExternalProjectConflictNotice } from './external-project-conflict-notice'
import {
  useExternalProjectSync,
  useExternalProjectSyncStore,
} from '../services/external-project-sync'
import { importAudioMixerHost, useMixerStore } from '@/features/editor/deps/audio-mixer'
import { useWorkspacesStore } from '@/features/workspaces'
const logger = createLogger('Editor')
const LazyTimeline = lazy(() => importTimeline().then(({ Timeline }) => ({ default: Timeline })))
const LazyColorGradingDock = lazy(() =>
  import('./color-grading-dock').then(({ ColorGradingDock }) => ({ default: ColorGradingDock })),
)
const LazyColorTimelineNavigator = lazy(() =>
  import('./color-timeline-navigator').then(({ ColorTimelineNavigator }) => ({
    default: ColorTimelineNavigator,
  })),
)
const EDITOR_PROJECT_ROUTE_ID = '/editor/$projectId'
let editorSessionGeneration = 0

function workspaceTimelineSizeStorageKey(workspace: EditorWorkspaceId): string {
  return `editor:workspaceTimelineSize:${workspace}`
}

function loadWorkspaceTimelineSize(workspace: EditorWorkspaceId): number | null {
  try {
    const raw = localStorage.getItem(workspaceTimelineSizeStorageKey(workspace))
    if (raw === null) return null
    const parsed = Number(raw)
    return Number.isFinite(parsed) ? parsed : null
  } catch {
    return null
  }
}

function saveWorkspaceTimelineSize(workspace: EditorWorkspaceId, size: number): void {
  try {
    localStorage.setItem(workspaceTimelineSizeStorageKey(workspace), String(size))
  } catch {
    /* noop */
  }
}
const LazyExportDialog = lazy(() =>
  importExportDialog().then((module) => ({
    default: module.ExportDialog,
  })),
)
const LazyBundleExportDialog = lazy(() =>
  importBundleExportDialog().then((module) => ({
    default: module.BundleExportDialog,
  })),
)
const LazyCollectProjectDialog = lazy(() =>
  importCollectProjectDialog().then((module) => ({
    default: module.CollectProjectDialog,
  })),
)
const LazyExportsDialog = lazy(() =>
  importExportsDialog().then((module) => ({
    default: module.ExportsDialog,
  })),
)
const LazyClearKeyframesDialog = lazy(() =>
  import('@/features/editor/components/clear-keyframes-dialog').then((module) => ({
    default: module.ClearKeyframesDialog,
  })),
)
const LazyTtsGenerateDialog = lazy(() =>
  import('@/features/editor/components/tts-generate-dialog').then((module) => ({
    default: module.TtsGenerateDialog,
  })),
)
const LazyProjectMediaMatchDialog = lazy(() =>
  import('@/features/editor/components/project-media-match-dialog').then((module) => ({
    default: module.ProjectMediaMatchDialog,
  })),
)
const LazyEmbeddedSubtitleTrackPickerHost = lazy(() =>
  importEmbeddedSubtitleTrackPickerHost().then((module) => ({
    default: module.EmbeddedSubtitleTrackPickerHost,
  })),
)
const LazySubtitleScanProgressDialog = lazy(() =>
  importSubtitleScanProgressDialog().then((module) => ({
    default: module.SubtitleScanProgressDialog,
  })),
)
const LazyBentoLayoutDialog = lazy(() =>
  importBentoLayoutDialog().then((module) => ({
    default: module.BentoLayoutDialog,
  })),
)
const LazyReverseConformDialog = lazy(() =>
  importReverseConformDialog().then((module) => ({
    default: module.ReverseConformDialog,
  })),
)
const LazySilenceRemovalDialog = lazy(() =>
  importSilenceRemovalDialog().then((module) => ({
    default: module.SilenceRemovalDialog,
  })),
)
const LazyFillerRemovalDialog = lazy(() =>
  importFillerRemovalDialog().then((module) => ({
    default: module.FillerRemovalDialog,
  })),
)
const LazyAudioMixerHost = lazy(() =>
  importAudioMixerHost().then((module) => ({
    default: module.AudioMixerHost,
  })),
)
function preloadExportDialog() {
  return importExportDialog()
}

function preloadBundleExportDialog() {
  return importBundleExportDialog()
}

interface EditorProps {
  projectId: string
  project: {
    id: string
    name: string
    width: number
    height: number
    fps: number
    backgroundColor?: string
    workingFormat?: ProjectResolution['workingFormat']
    colorManagement?: ProjectResolution['colorManagement']
  }
  migration: {
    storedSchemaVersion: number | '2.1'
    currentSchemaVersion: number | '2.1'
    requiresUpgrade: boolean
  }
}

const startedUpgradeBackups = new Map<string, Promise<void>>()

export const Editor = memo(function Editor({ projectId, project, migration }: EditorProps) {
  const { t } = useTranslation()
  const [upgradeApproved, setUpgradeApproved] = useState(!migration.requiresUpgrade)
  const backupName = formatProjectUpgradeBackupName(
    project.name,
    migration.storedSchemaVersion,
    migration.currentSchemaVersion,
  )

  const currentProjectIdRef = useRef(projectId)
  currentProjectIdRef.current = projectId

  useEffect(() => {
    setUpgradeApproved(!migration.requiresUpgrade)
  }, [migration.requiresUpgrade, projectId])

  useEffect(() => {
    if (!migration.requiresUpgrade || upgradeApproved) return

    const jobProjectId = projectId
    let job = startedUpgradeBackups.get(jobProjectId)
    if (!job) {
      job = (async () => {
        const opId = createOperationId()
        const event = logger.startEvent('project.upgradeBackup', opId)
        event.merge({
          projectId: jobProjectId,
          fromVersion: migration.storedSchemaVersion,
          toVersion: migration.currentSchemaVersion,
        })
        try {
          const backup = await createProjectUpgradeBackup(jobProjectId, {
            fromVersion: migration.storedSchemaVersion,
            toVersion: migration.currentSchemaVersion,
            backupName,
          })
          event.success({ status: 'created', backupName: backup.name })
          toast.success(t('editor.editor.backupCreated'), { description: backup.name })
        } catch (error) {
          event.failure(error, { status: 'failed' })
          toast.error(t('editor.editor.backupFailed'), {
            description: error instanceof Error ? error.message : t('editor.editor.tryAgain'),
          })
        }
      })()
      startedUpgradeBackups.set(jobProjectId, job)
    }

    let active = true
    void job.then(() => {
      if (active && currentProjectIdRef.current === jobProjectId) {
        setUpgradeApproved(true)
      }
    })
    return () => {
      active = false
    }
  }, [
    migration.requiresUpgrade,
    migration.storedSchemaVersion,
    migration.currentSchemaVersion,
    upgradeApproved,
    projectId,
    backupName,
    t,
  ])

  if (!upgradeApproved) {
    return (
      <div className="min-h-screen bg-background flex items-center justify-center">
        <div className="text-sm text-muted-foreground">
          {t('editor.editor.upgrading', { defaultValue: 'Upgrading project…' })}
        </div>
      </div>
    )
  }

  return <LoadedEditor projectId={projectId} project={project} migration={migration} />
})

const EditorDialogHost = memo(function EditorDialogHost({ projectId }: { projectId: string }) {
  const clearKeyframesDialogOpen = useClearKeyframesDialogStore((s) => s.isOpen)
  const ttsGenerateDialogOpen = useTtsGenerateDialogStore((s) => s.isOpen)
  const projectMediaMatchDialogOpen = useProjectMediaMatchDialogStore(
    (s) => s.isOpen && s.projectId === projectId,
  )
  const embeddedSubtitlePickerOpen = useEmbeddedSubtitlePickerStore((s) => s.media !== null)
  const subtitleScanProgressOpen = useSubtitleScanProgressStore((s) => s.open)

  return (
    <>
      {clearKeyframesDialogOpen && (
        <Suspense fallback={null}>
          <LazyClearKeyframesDialog />
        </Suspense>
      )}
      {projectMediaMatchDialogOpen && (
        <Suspense fallback={null}>
          <LazyProjectMediaMatchDialog projectId={projectId} />
        </Suspense>
      )}
      {ttsGenerateDialogOpen && (
        <Suspense fallback={null}>
          <LazyTtsGenerateDialog />
        </Suspense>
      )}
      {embeddedSubtitlePickerOpen && (
        <Suspense fallback={null}>
          <LazyEmbeddedSubtitleTrackPickerHost />
        </Suspense>
      )}
      {subtitleScanProgressOpen && (
        <Suspense fallback={null}>
          <LazySubtitleScanProgressDialog />
        </Suspense>
      )}
    </>
  )
})

const TimelineDialogHost = memo(function TimelineDialogHost({
  audioMixerDockedInShell,
}: {
  audioMixerDockedInShell: boolean
}) {
  const bentoLayoutOpen = useBentoLayoutDialogStore((s) => s.isOpen)
  const reverseConformOpen = useReverseConformDialogStore((s) => s.request !== null)
  const silenceRemovalOpen = useSilenceRemovalDialogStore((s) => s.isOpen)
  const fillerRemovalOpen = useFillerRemovalDialogStore((s) => s.isOpen)
  const audioMixerOpen = useMixerStore((s) => s.panelOpen || s.channelMapItemId !== null)

  return (
    <>
      {bentoLayoutOpen && (
        <Suspense fallback={null}>
          <LazyBentoLayoutDialog />
        </Suspense>
      )}
      {reverseConformOpen && (
        <Suspense fallback={null}>
          <LazyReverseConformDialog />
        </Suspense>
      )}
      {silenceRemovalOpen && (
        <Suspense fallback={null}>
          <LazySilenceRemovalDialog />
        </Suspense>
      )}
      {fillerRemovalOpen && (
        <Suspense fallback={null}>
          <LazyFillerRemovalDialog />
        </Suspense>
      )}
      {audioMixerOpen && !audioMixerDockedInShell && (
        <Suspense fallback={null}>
          <LazyAudioMixerHost />
        </Suspense>
      )}
    </>
  )
})

export async function runProjectSave(
  projectId: string,
  options?: { fromAutoSave?: boolean },
  save: (id: string) => Promise<void> = saveTimeline,
): Promise<void> {
  const fromAutoSave = options?.fromAutoSave === true
  try {
    await save(projectId)
    logger.debug('Project saved successfully')
    toast.success(i18n.t('editor.editor.projectSaved'))
  } catch (error) {
    if (error instanceof TimelineSaveAbortedError) {
      logger.debug('Project save aborted because active project changed or closed', { projectId })
      throw error
    }
    if (error instanceof TimelineTransactionActiveError) {
      if (!fromAutoSave) {
        toast.error(error.message)
      }
      throw error
    }
    if (isRevisionConflictError(error)) {
      const expected = error.expected ?? useSessionStore.getState().revision
      const actual = error.actual ?? expected + 1
      useExternalProjectSyncStore
        .getState()
        .reportSaveRevisionConflict(projectId, actual, expected)
      if (!fromAutoSave) {
        toast.error(i18n.t('editor.externalSync.saveConflict'))
      }
      throw error
    }
    logger.error('Failed to save project:', error)
    if (!fromAutoSave) {
      toast.error(
        error instanceof TimelineSessionUnsettledError
          ? error.message
          : i18n.t('editor.editor.projectSaveFailed'),
      )
    }
    throw error
  }
}

export function createSerializedProjectSaver(
  projectId: string,
  runSave: (id: string, options?: { fromAutoSave?: boolean }) => Promise<void> = runProjectSave,
  isDirty: () => boolean = () => useTimelineSettingsStore.getState().isDirty,
  isProjectActive: () => boolean = () => useProjectStore.getState().currentProject?.id === projectId,
): (options?: { fromAutoSave?: boolean; skipIfClean?: boolean }) => Promise<void> {
  let inFlight: Promise<void> | null = null

  return async (options?: { fromAutoSave?: boolean; skipIfClean?: boolean }): Promise<void> => {
    if (!isProjectActive()) {
      throw new TimelineSaveAbortedError(projectId)
    }

    while (inFlight) {
      let priorError: unknown = null
      try {
        await inFlight
      } catch (error) {
        priorError = error
      }
      if (priorError instanceof TimelineSaveAbortedError || !isProjectActive()) {
        throw priorError instanceof TimelineSaveAbortedError
          ? priorError
          : new TimelineSaveAbortedError(projectId)
      }
      if (options?.fromAutoSave) {
        return
      }
      if (priorError === null && !isDirty()) {
        return
      }
    }

    if (!isProjectActive()) throw new TimelineSaveAbortedError(projectId)
    if (options?.skipIfClean && !isDirty()) return

    const promise = runSave(projectId, options)
    inFlight = promise
    try {
      await promise
    } finally {
      if (inFlight === promise) {
        inFlight = null
      }
    }
  }
}

const TimelineShortcutsController = memo(function TimelineShortcutsController() {
  useTimelineShortcuts()
  return null
})

const LoadedEditor = memo(function LoadedEditor({
  projectId,
  project,
  migration,
}: EditorProps) {
  const { t } = useTranslation()
  const router = useRouter()
  const [exportDialogOpen, setExportDialogOpen] = useState(false)
  const [bundleExportDialogOpen, setBundleExportDialogOpen] = useState(false)
  const [collectDialogOpen, setCollectDialogOpen] = useState(false)
  const [renderQueueOpen, setRenderQueueOpen] = useState(false)
  const renderQueueActiveCount = useRenderQueueStore(
    (s) => s.jobs.filter((j) => j.status === 'queued' || j.status === 'rendering').length,
  )
  const [bundleFileHandle, setBundleFileHandle] = useState<FileSystemFileHandle | undefined>()
  const editorDensity = useSettingsStore((s) => s.editorDensity)
  const snapEnabledPreference = useSettingsStore((s) => s.snapEnabled)
  const editorLayout = getEditorLayout(editorDensity)
  const editorLayoutCssVars = getEditorLayoutCssVars(editorLayout)
  const syncSidebarLayout = useEditorStore((s) => s.syncSidebarLayout)
  const propertiesFullColumn = useEditorStore((s) => s.propertiesFullColumn)
  const mediaFullColumn = useEditorStore((s) => s.mediaFullColumn)
  const workspace = useEditorStore((s) => s.workspace)
  const activeWorkspaceId = useWorkspacesStore((s) => s.activeWorkspaceId)
  const builtinLayouts = useWorkspacesStore((s) => s.builtinLayouts)
  const customWorkspaces = useWorkspacesStore((s) => s.customWorkspaces)
  const activeDockLayout =
    customWorkspaces.find((w) => w.id === activeWorkspaceId)?.layout ??
    builtinLayouts[activeWorkspaceId as keyof typeof builtinLayouts] ??
    builtinLayouts.edit
  const timelineVisible = !activeDockLayout.hiddenPanels.includes('timeline')
  const audioMixerVisible = !activeDockLayout.hiddenPanels.includes('audio-mixer')
  const mediaPanelVisible = !activeDockLayout.hiddenPanels.includes('media')
  const isMaskEditingActive = useMaskEditorStore((s) => s.isEditing)
  const hasRefreshedMigrationStateRef = useRef(false)
  const timelinePanelRef = useRef<ImperativePanelHandle>(null)
  const previousWorkspaceRef = useRef(workspace)
  const previousAudioMixerVisibleRef = useRef<boolean | null>(null)

  useEffect(() => {
    useWorkspacesStore.getState().hydrateFromStorage()
  }, [])

  useEffect(() => {
    return useEditorStore.subscribe((state, prev) => {
      if (
        state.sidebarWidth === prev.sidebarWidth &&
        state.rightSidebarWidth === prev.rightSidebarWidth
      ) {
        return
      }
      const ws = useWorkspacesStore.getState()
      const currentSizes = ws.getActiveLayout().sizes
      if (
        currentSizes.leftWidth !== state.sidebarWidth ||
        currentSizes.rightWidth !== state.rightSidebarWidth
      ) {
        ws.setZoneSizes({
          leftWidth: state.sidebarWidth,
          rightWidth: state.rightSidebarWidth,
        })
      }
    })
  }, [])

  useEffect(() => {
    if (previousAudioMixerVisibleRef.current === audioMixerVisible) return
    previousAudioMixerVisibleRef.current = audioMixerVisible
    useMixerStore.getState().setPanelOpen(audioMixerVisible)
  }, [audioMixerVisible])

  const performSave = useMemo(() => createSerializedProjectSaver(projectId), [projectId])

  useEffect(() => {
    hasRefreshedMigrationStateRef.current = false
  }, [projectId])

  useEffect(() => {
    rememberLastEditorProjectId(projectId)
  }, [projectId])

  useEffect(() => {
    let unsubscribe: (() => void) | undefined
    const id = requestIdleCallback(() => {
      unsubscribe = initTransitionChainSubscription()
    })
    return () => {
      cancelIdleCallback(id)
      unsubscribe?.()
    }
  }, [])

  useEffect(() => {
    const id = requestIdleCallback(() => {
      void preloadExportDialog().catch(() => {})
      void preloadBundleExportDialog().catch(() => {})
    })
    return () => cancelIdleCallback(id)
  }, [])

  useEffect(() => {
    const id = requestIdleCallback(() => {
      void import('@/features/editor/deps/effects-contract')
        .then((module) => module.prewarmEffectPreviews())
        .catch(() => {})
    })
    return () => cancelIdleCallback(id)
  }, [])

  useEffect(() => {
    const { setCurrentProject: setMediaProject, loadMediaItems } = useMediaLibraryStore.getState()
    const { setCurrentProject } = useProjectStore.getState()
    const playbackStore = usePlaybackStore.getState()

    playbackStore.setPreviewFrame(null)

    setMediaProject(projectId)
    void loadMediaItems().catch((error) => {
      logger.error('Failed to load media library:', error)
    })

    setCurrentProject({
      id: project.id,
      name: project.name,
      description: '',
      duration: 0,
      schemaVersion: migration.currentSchemaVersion,
      metadata: {
        width: project.width,
        height: project.height,
        fps: project.fps,
        backgroundColor: project.backgroundColor,
        // Engine-owned, but the session opens from this metadata: a saved project keeps them.
        ...(project.workingFormat ? { workingFormat: project.workingFormat } : {}),
        ...(project.colorManagement ? { colorManagement: project.colorManagement } : {}),
      },
      createdAt: Date.now(),
      updatedAt: Date.now(),
    })

    let cancelled = false
    const sessionGeneration = ++editorSessionGeneration
    let resolvedCacheDispose: (() => void) | null = null

    const loadRuntimeCachesForDispose = Promise.all([
      importFilmstripCache(),
      importWaveformCache(),
      importGifFrameCache(),
      importProxyService(),
      import('@/features/timeline/services/reverse-conform-service'),
      import('@/features/timeline/components/clip-filmstrip/filmstrip-image-cache'),
      import('@/features/timeline/components/clip-filmstrip'),
    ]).then(
      ([
        { filmstripCache },
        { waveformCache },
        { gifFrameCache },
        { proxyService },
        { reverseConformService },
        { clearDecodedFilmstripImages },
        { clearCoverFrameCache },
      ]) => {
        const disposeAll = () => {
          void filmstripCache.dispose()
          waveformCache.dispose()
          gifFrameCache.dispose()
          proxyService.dispose()
          reverseConformService.dispose()
          clearDecodedFilmstripImages()
          clearCoverFrameCache()
        }
        resolvedCacheDispose = disposeAll
        return disposeAll
      },
    )
    void loadRuntimeCachesForDispose.catch(() => {})

    void (async () => {
      try {
        await loadTimeline(projectId, { allowProjectUpgrade: migration.requiresUpgrade })
        if (!cancelled) void hydrateProjectLooksAfterLoad(projectId, () => cancelled)

        if (cancelled || !migration.requiresUpgrade || hasRefreshedMigrationStateRef.current) {
          return
        }

        hasRefreshedMigrationStateRef.current = true

        await router.invalidate({
          filter: (match) =>
            match.routeId === EDITOR_PROJECT_ROUTE_ID && match.params.projectId === projectId,
        })
      } catch (error) {
        logger.error('Failed to load timeline:', error)
        if (error instanceof WorkspaceNotOwnedError) {
          toast.error(i18n.t('editor.editor.readOnlyUpgrade'), { duration: Infinity })
        }
      }
    })()

    return () => {
      cancelled = true
      useSessionStore.getState().resetSession()
      const cleanupSelectionStore = useSelectionStore.getState()
      cleanupSelectionStore.clearSelection()
      cleanupSelectionStore.setEditKeyframePanelOpen(false)
      const cleanupPlaybackStore = usePlaybackStore.getState()
      cleanupPlaybackStore.setPreviewFrame(null)
      useMediaLibraryStore.getState().setCurrentProject(null)
      useProjectStore.getState().setCurrentProject(null)
      cleanupPlaybackStore.pause()
      clearPreviewAudioCache()
      if (resolvedCacheDispose) {
        resolvedCacheDispose()
      } else {
        void loadRuntimeCachesForDispose
          .then((disposeAll) => {
            if (editorSessionGeneration === sessionGeneration) {
              disposeAll()
            }
          })
          .catch(() => {})
      }
    }
  }, [
    migration.currentSchemaVersion,
    migration.requiresUpgrade,
    project.backgroundColor,
    project.fps,
    project.height,
    project.id,
    project.name,
    project.width,
    projectId,
    router,
  ])

  useEffect(() => {
    syncSidebarLayout(editorLayout)
  }, [editorLayout, syncSidebarLayout])

  useEffect(() => {
    const previousWorkspace = previousWorkspaceRef.current
    if (previousWorkspace === workspace) return
    previousWorkspaceRef.current = workspace

    usePlaybackStore.getState().setPreviewFrame(null)
    if (workspace === 'audio') {
      useMixerStore.getState().setPanelOpen(true)
    } else if (previousWorkspace === 'audio') {
      useMixerStore.getState().setPanelOpen(false)
    }

    const timelinePanel = timelinePanelRef.current
    if (!timelinePanel) return

    saveWorkspaceTimelineSize(previousWorkspace, timelinePanel.getSize())

    const targetSize =
      loadWorkspaceTimelineSize(workspace) ??
      EDITOR_WORKSPACE_TIMELINE_SIZE[workspace] ??
      editorLayout.timelineDefaultSize
    timelinePanel.resize(
      Math.min(editorLayout.timelineMaxSize, Math.max(editorLayout.timelineMinSize, targetSize)),
    )
  }, [workspace, editorLayout])

  useEffect(() => {
    const { snapEnabled } = useTimelineSettingsStore.getState()
    if (snapEnabled !== snapEnabledPreference) {
      toggleSnap()
    }
  }, [snapEnabledPreference])

  useEffect(() => {
    if (!isMaskEditingActive) return
    const activeElement = document.activeElement
    if (activeElement instanceof HTMLElement) {
      activeElement.blur()
    }
  }, [isMaskEditingActive])

  const handleSave = useCallback(() => performSave(), [performSave])
  const handleAutoSave = useCallback(() => performSave({ fromAutoSave: true }), [performSave])
  const handleBeforeBackup = useCallback(async () => {
    try { await performSave({ fromAutoSave: true, skipIfClean: true }) } catch (error) {
      if (error instanceof TimelineSaveAbortedError) throw error
      logger.warn('Pre-backup save skipped; backing up persisted project:', error)
    }
  }, [performSave])

  const handleExport = useCallback(() => {
    usePlaybackStore.getState().pause()
    void preloadExportDialog()
    setExportDialogOpen(true)
  }, [])

  const handleOpenRenderQueue = useCallback(() => {
    void importExportsDialog()
    setRenderQueueOpen(true)
  }, [])

  const handleExportBundle = useCallback(async () => {
    void preloadBundleExportDialog()

    if (typeof window.showSaveFilePicker === 'function') {
      const safeName = project.name
        .replace(/[<>:"/\\|?*]/g, '_')
        .replace(/\s+/g, '_')
        .substring(0, 100)
      try {
        const handle = await window.showSaveFilePicker({
          suggestedName: `${safeName}.freecut.zip`,
          types: [
            {
              description: i18n.t('editor.editor.projectBundle'),
              accept: { 'application/zip': ['.freecut.zip'] },
            },
          ],
        })
        setBundleFileHandle(handle)
      } catch {
        return
      }
    } else {
      setBundleFileHandle(undefined)
    }

    setBundleExportDialogOpen(true)
  }, [project.name])

  const handleCollectProject = useCallback(() => {
    void importCollectProjectDialog()
    setCollectDialogOpen(true)
  }, [])

  useEditorHotkeys({
    onSave: handleSave,
    onExport: handleExport,
  })

  useExternalProjectSync(projectId)
  useTransitionBreakageNotifications()

  const timelineDuration = 30
  const isColorWorkspace = workspace === 'color'
  const isMotionWorkspace = workspace === 'motion'
  const isAudioWorkspace = workspace === 'audio'
  const hidesDefaultSidebars = isColorWorkspace
  const activeCompositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const mainHolder = useCompositionNavigationStore((s) => s.mainHolder)
  const isTimelineLoading = useTimelineSettingsStore((s) => s.isTimelineLoading)
  const activeComposition = useCompositionsStore((s) =>
    activeCompositionId ? s.compositionById[activeCompositionId] : undefined,
  )
  const hasActiveMotionComposition =
    !isTimelineLoading && Boolean(mainHolder) && activeComposition?.editorKind === 'composite-2d'
  const showBottomTimeline = timelineVisible && (!isMotionWorkspace || hasActiveMotionComposition)
  const mixerPanelOpen = useMixerStore((s) => s.panelOpen)
  const isAudioMixerDocked = isAudioWorkspace && mixerPanelOpen

  return (
    <div
      className="h-screen bg-background flex flex-col overflow-hidden"
      style={editorLayoutCssVars as import('react').CSSProperties}
      role="application"
      aria-label={t('editor.editor.appLabel')}
    >
      <AutoSaveController projectId={projectId} onSave={handleAutoSave} />
      <TimelineShortcutsController />

      {/* Top Toolbar */}
      <InteractionLockRegion locked={isMaskEditingActive}>
        <Toolbar
          projectId={projectId}
          project={project}
          onSave={handleSave}
          onExport={handleExport}
          onExportBundle={handleExportBundle}
          onCollectProject={handleCollectProject}
          onOpenRenderQueue={handleOpenRenderQueue}
          renderQueueCount={renderQueueActiveCount}
        />
      </InteractionLockRegion>

      <SessionRefusalNotice />
      <ExternalProjectConflictNotice projectId={projectId} />

      {/* Main Layout: Full-height sidebar + vertical split */}
      <div className="flex-1 flex overflow-hidden">
        {/* Left Sidebar - Media Library (full column mode) */}
        {mediaFullColumn && (!hidesDefaultSidebars || mediaPanelVisible) && (
          <InteractionLockRegion locked={isMaskEditingActive}>
            <ErrorBoundary level="feature">
              <MediaSidebar />
            </ErrorBoundary>
          </InteractionLockRegion>
        )}

        {/* Right side: Preview/Properties + Timeline */}
        {isColorWorkspace ? (
          <div className="flex min-w-0 flex-1 flex-col overflow-hidden">
            <div
              className="flex min-h-0 flex-1 flex-col overflow-hidden"
              style={{ '--editor-preview-padding': '8px' } as import('react').CSSProperties}
            >
              <ErrorBoundary level="feature">
                <PreviewArea project={project} />
              </ErrorBoundary>
            </div>
            {timelineVisible && (
              <Suspense fallback={null}>
                <LazyColorTimelineNavigator />
              </Suspense>
            )}
            <InteractionLockRegion
              locked={isMaskEditingActive}
              className="h-[35%] min-h-[228px] max-h-[38vh] shrink-0"
            >
              <ErrorBoundary level="feature">
                <Suspense fallback={null}>
                  <LazyColorGradingDock />
                </Suspense>
              </ErrorBoundary>
            </InteractionLockRegion>
          </div>
        ) : (
          <ResizablePanelGroup
            key={showBottomTimeline ? 'with-timeline' : 'without-timeline'}
            direction="vertical"
            className="flex-1 min-w-0"
            autoSaveId={showBottomTimeline ? 'editor:timeline-layout' : undefined}
          >
            {/* Top - Preview + Properties (inline mode) */}
            <ResizablePanel
              defaultSize={showBottomTimeline ? 100 - editorLayout.timelineDefaultSize : 100}
              minSize={showBottomTimeline ? 100 - editorLayout.timelineMaxSize : 100}
              maxSize={showBottomTimeline ? 100 - editorLayout.timelineMinSize : 100}
            >
              <div className="h-full flex overflow-hidden relative">
                {/* Left Sidebar - Media Library (inline with preview) */}
                {!mediaFullColumn && (
                  <InteractionLockRegion locked={isMaskEditingActive}>
                    <ErrorBoundary level="feature">
                      <MediaSidebar />
                    </ErrorBoundary>
                  </InteractionLockRegion>
                )}

                {/* Center - Preview (with docked Audio Mixer alongside when in Audio workspace) */}
                {isMotionWorkspace ? (
                  <ErrorBoundary level="feature">
                    <MotionPreviewArea project={project} />
                  </ErrorBoundary>
                ) : isAudioMixerDocked ? (
                  <ResizablePanelGroup
                    direction="horizontal"
                    className="min-w-0 flex-1"
                    autoSaveId="editor:audio-workspace-split"
                  >
                    <ResizablePanel defaultSize={48} minSize={28}>
                      <div className="h-full flex overflow-hidden">
                        <ErrorBoundary level="feature">
                          <PreviewArea project={project} />
                        </ErrorBoundary>
                      </div>
                    </ResizablePanel>
                    <ResizableHandle
                      withHandle
                      className={isMaskEditingActive ? 'pointer-events-none opacity-60' : undefined}
                    />
                    <ResizablePanel defaultSize={52} minSize={28}>
                      <InteractionLockRegion locked={isMaskEditingActive} className="h-full">
                        <div
                          className="h-full min-h-0 w-full flex flex-col overflow-hidden border-l border-border bg-background"
                          data-testid="audio-workspace-mixer-dock"
                        >
                          <ErrorBoundary level="feature">
                            <Suspense fallback={null}>
                              <LazyAudioMixerHost />
                            </Suspense>
                          </ErrorBoundary>
                        </div>
                      </InteractionLockRegion>
                    </ResizablePanel>
                  </ResizablePanelGroup>
                ) : (
                  <ErrorBoundary level="feature">
                    <PreviewArea project={project} />
                  </ErrorBoundary>
                )}

                {/* Right Sidebar - Properties (inline with preview) */}
                {!propertiesFullColumn && (
                  <InteractionLockRegion locked={isMaskEditingActive}>
                    <ErrorBoundary level="feature">
                      <PropertiesSidebar />
                    </ErrorBoundary>
                  </InteractionLockRegion>
                )}
              </div>
            </ResizablePanel>

            {showBottomTimeline && (
              <>
                <ResizableHandle
                  withHandle
                  className={isMaskEditingActive ? 'pointer-events-none opacity-60' : undefined}
                />

                {/* Bottom - Timeline */}
                <ResizablePanel
                  ref={timelinePanelRef}
                  defaultSize={editorLayout.timelineDefaultSize}
                  minSize={editorLayout.timelineMinSize}
                  maxSize={editorLayout.timelineMaxSize}
                >
                  <InteractionLockRegion locked={isMaskEditingActive} className="h-full">
                    <ErrorBoundary level="feature">
                      <div className="h-full flex overflow-hidden">
                        <div className="min-w-0 flex-1">
                          {isMotionWorkspace ? (
                            <MotionTimelineDock project={project} />
                          ) : (
                            <Suspense fallback={null}>
                              <LazyTimeline duration={timelineDuration} />
                            </Suspense>
                          )}
                        </div>
                        <AudioMeterPanel />
                      </div>
                    </ErrorBoundary>
                  </InteractionLockRegion>
                </ResizablePanel>
              </>
            )}
          </ResizablePanelGroup>
        )}

        {/* Keep MotionTimelineDock lifecycle effects mounted without occupying layout height when no Motion composition is active */}
        {isMotionWorkspace && !hasActiveMotionComposition && (
          <div className="hidden" aria-hidden="true">
            <MotionTimelineDock project={project} />
          </div>
        )}

        {/* Right Sidebar - Properties (full column mode) */}
        {propertiesFullColumn && !hidesDefaultSidebars && (
          <InteractionLockRegion locked={isMaskEditingActive}>
            <ErrorBoundary level="feature">
              <PropertiesSidebar />
            </ErrorBoundary>
          </InteractionLockRegion>
        )}
      </div>

      <Suspense fallback={null}>
        {/* Export Dialog */}
        {exportDialogOpen && (
          <LazyExportDialog
            open={exportDialogOpen}
            onClose={() => setExportDialogOpen(false)}
            onOpenRenderQueue={handleOpenRenderQueue}
          />
        )}

        {/* Exports + render queue dialog */}
        {renderQueueOpen && (
          <LazyExportsDialog
            open={renderQueueOpen}
            onClose={() => setRenderQueueOpen(false)}
            projectId={projectId}
          />
        )}

        {/* Bundle Export Dialog */}
        {bundleExportDialogOpen && (
          <LazyBundleExportDialog
            open={bundleExportDialogOpen}
            onClose={() => {
              setBundleExportDialogOpen(false)
              setBundleFileHandle(undefined)
            }}
            projectId={projectId}
            onBeforeExport={handleBeforeBackup}
            fileHandle={bundleFileHandle}
          />
        )}

        {/* Collect Project Files Dialog */}
        {collectDialogOpen && (
          <LazyCollectProjectDialog
            open={collectDialogOpen}
            onClose={() => setCollectDialogOpen(false)}
            projectId={projectId}
            onBeforeCollect={handleBeforeBackup}
          />
        )}
      </Suspense>

      {/* The render queue (restore, persist, drain) is mounted at the app root (src/routes/__root.tsx). */}

      <EditorDialogHost projectId={projectId} />
      <TimelineDialogHost audioMixerDockedInShell={isAudioMixerDocked} />
      <TranscriptionPromptHost />
      <SessionRecoveryDialog />

      {/* Single global cursor-readout for IO (in/out) drags across all surfaces. */}
      <IoDragReadout />
    </div>
  )
})
