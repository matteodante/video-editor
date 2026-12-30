import { useState, useEffect, useLayoutEffect, useRef, useCallback, memo, useMemo, lazy, Suspense } from 'react'
import type { MainPreview } from '@/shared/state/preview-bridge/main-preview'
import {
  useInteractiveCanvasToolActive,
  useMainPreview,
  PreviewSplitHandle,
  usePreviewLayout,
  controlsOnlyStyle,
} from './preview-layout'
import {
  VideoPreview,
  PlaybackControls,
  AlignmentToolbar,
  TimecodeDisplay,
  PreviewZoomControls,
  TrimPreviewOverlay,
  importSourceMonitor,
  importInlineSourcePreview,
  importInlineCompositionPreview,
  importColorScopesMonitor,
} from '@/features/editor/deps/preview'
import { useProjectStore } from '@/features/editor/deps/projects'
import { useSettingsStore } from '@/features/editor/deps/settings'
import { useMaskEditorStore, useItemsStore } from '@/features/editor/deps/preview'
import { useEditorStore } from '@/shared/state/editor'
import { EDITOR_LAYOUT_CSS_VALUES, getEditorLayout } from '@/config/editor-layout'
import { InteractionLockRegion } from './interaction-lock-region'
import { Button } from '@/components/ui/button'
import { ErrorBoundary } from '@/components/error-boundary'
import { useTranslation } from 'react-i18next'
import { usePlaybackStore } from '@/shared/state/playback'
import { ShuttleIndicator } from '@/shared/ui/shuttle-indicator'
import { createLogger } from '@/shared/logging/logger'
import {
  useCompositionNavigationStore,
  useCompositionsStore,
  useSessionStore,
} from '@/features/editor/deps/timeline-store'
import { MulticamGridMonitor, useMulticamStore, type MulticamSequence } from '@/features/multicam'
import { useSelectionStore } from '@/shared/state/selection'
import { ParticleEmitterOverlay } from './particles'
import { useParticleEmitterUiStore } from './properties-sidebar/clip-panel/particles-section'
import { dispatchItemFieldPatch } from './properties-sidebar/clip-panel/item-patch'
import type { EditorCommand } from '@editor/host-bridge'

const logger = createLogger('PreviewArea')

function readExistingItemMetadata(itemId: string): Record<string, unknown> {
  const doc = useSessionStore.getState().lastCommittedDoc
  const activeCompId = useCompositionNavigationStore.getState().activeCompositionId
  const scopeItems = activeCompId
    ? doc?.timeline.compositions?.find((comp) => comp.id === activeCompId)?.items
    : doc?.timeline.items
  const docItem = Array.isArray(scopeItems)
    ? scopeItems.find((entry) => entry && typeof entry === 'object' && entry.id === itemId)
    : undefined
  const storeItem = useItemsStore.getState().itemById[itemId]
  const rawMeta =
    (docItem as { metadata?: unknown } | undefined)?.metadata ??
    (storeItem as { metadata?: unknown } | undefined)?.metadata
  if (rawMeta && typeof rawMeta === 'object' && !Array.isArray(rawMeta)) {
    return rawMeta as Record<string, unknown>
  }
  return {}
}

interface PreviewAreaProps {
  project: {
    width: number
    height: number
    fps: number
    backgroundColor?: string
  }
  durationInFrames?: number
  preferProjectStoreMetadata?: boolean
}

type PreviewChrome = 'edit' | 'color'

const DEFAULT_EMPTY_TIMELINE_SECONDS = 10
const PREVIEW_RESIZE_MIN_UPDATE_MS = 33
const SPLIT_DRAG_MIN_UPDATE_MS = 33
const PREVIEW_SOURCE_SPLIT_DEFAULT_PERCENT = 50

function ProgramShuttleIndicator() {
  const isPlaying = usePlaybackStore((state) => state.isPlaying)
  const playbackRate = usePlaybackStore((state) => state.playbackRate)
  const transportMode = usePlaybackStore((state) => state.transportMode)

  return (
    <ShuttleIndicator
      active={isPlaying && transportMode === 'shuttle'}
      playbackRate={playbackRate}
    />
  )
}
const PREVIEW_SCOPES_SPLIT_DEFAULT_PERCENT = 32
const PREVIEW_SIDE_PANEL_MIN_PERCENT = 22
const PREVIEW_SIDE_PANEL_MAX_PERCENT = 55
const LazySourceMonitor = lazy(() =>
  importSourceMonitor().then((module) => ({ default: module.SourceMonitor })),
)
const LazyInlineSourcePreview = lazy(() =>
  importInlineSourcePreview().then((module) => ({ default: module.InlineSourcePreview })),
)
const LazyInlineCompositionPreview = lazy(() =>
  importInlineCompositionPreview().then((module) => ({
    default: module.InlineCompositionPreview,
  })),
)
const LazyColorScopesMonitor = lazy(() =>
  importColorScopesMonitor().then((module) => ({ default: module.ColorScopesMonitor })),
)

const ProgramPreviewSurface = memo(function ProgramPreviewSurface({
  project,
  containerSize,
  suspendOverlay,
  suppress3dOverlays = false,
  chrome,
  mainPreview,
}: {
  mainPreview?: MainPreview | null
  project: {
    width: number
    height: number
    fps: number
    backgroundColor?: string
  }
  containerSize: {
    width: number
    height: number
  }
  suspendOverlay: boolean
  suppress3dOverlays?: boolean
  chrome: PreviewChrome
}) {
  const mediaSkimPreviewMediaId = useEditorStore((s) => s.mediaSkimPreviewMediaId)
  const mediaSkimPreviewFrame = useEditorStore((s) => s.mediaSkimPreviewFrame)
  const compoundClipSkimPreviewCompositionId = useEditorStore((s) => s.compoundClipSkimPreviewCompositionId)
  const activeCompositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const compoundClipSkimPreviewFrame = useEditorStore((s) => s.compoundClipSkimPreviewFrame)
  const skimPreviewOverlay =
    compoundClipSkimPreviewCompositionId && compoundClipSkimPreviewCompositionId !== activeCompositionId ? (
    <Suspense fallback={null}>
      <LazyInlineCompositionPreview
        compositionId={compoundClipSkimPreviewCompositionId}
        seekFrame={compoundClipSkimPreviewFrame}
        containerSize={containerSize}
      />
    </Suspense>
  ) : mediaSkimPreviewMediaId ? (
    <Suspense fallback={null}>
      <LazyInlineSourcePreview
        mediaId={mediaSkimPreviewMediaId}
        seekFrame={mediaSkimPreviewFrame}
        containerSize={containerSize}
      />
    </Suspense>
  ) : null

  return (
    <ErrorBoundary level="component">
      <div className="relative w-full h-full">
        <VideoPreview
          project={project}
          containerSize={containerSize}
          mainPreview={mainPreview}
          suspendOverlay={suspendOverlay || !!mainPreview}
          suppress3dOverlays={suppress3dOverlays}
          chrome={chrome}
        />
        {!mainPreview && <TrimPreviewOverlay />}
        {!mainPreview && skimPreviewOverlay && (
          <div className="absolute inset-0 z-40 bg-video-preview-background">
            {skimPreviewOverlay}
          </div>
        )}
      </div>
    </ErrorBoundary>
  )
})

export const PreviewArea = memo(function PreviewArea({
  project,
  durationInFrames,
  preferProjectStoreMetadata = true,
}: PreviewAreaProps) {
  const { t } = useTranslation()
  const previewContainerRef = useRef<HTMLDivElement>(null)
  const [containerSize, setContainerSize] = useState({ width: 0, height: 0 })
  const editorDensity = useSettingsStore((s) => s.editorDensity)
  const editorLayout = getEditorLayout(editorDensity)
  const isMaskEditingActive = useMaskEditorStore((s) => s.isEditing)
  const isPenModeActive = useMaskEditorStore((s) => s.penMode)
  const isShapePenModeActive = useMaskEditorStore((s) => s.shapePenMode)
  const editingItemId = useMaskEditorStore((s) => s.editingItemId)
  const selectedVertexIndices = useMaskEditorStore((s) => s.selectedVertexIndices)
  const selectedVertexIndex = useMaskEditorStore((s) => s.selectedVertexIndex)
  const penVertexCount = useMaskEditorStore((s) => s.penVertices.length)
  const previewVertexCount = useMaskEditorStore((s) => s.previewVertices?.length ?? 0)
  const requestFinishPenMode = useMaskEditorStore((s) => s.requestFinishPenMode)
  const requestCancelPenMode = useMaskEditorStore((s) => s.requestCancelPenMode)
  const requestConvertSelectedVertex = useMaskEditorStore((s) => s.requestConvertSelectedVertex)
  const stopMaskEditing = useMaskEditorStore((s) => s.stopEditing)
  const editVertexCount = useItemsStore(
    useCallback(
      (s) => {
        if (!editingItemId) return 0
        const item = s.itemById[editingItemId]
        return item?.type === 'shape' && item.shapeType === 'path'
          ? (item.pathVertices?.length ?? 0)
          : 0
      },
      [editingItemId],
    ),
  )

  const activeCompositionId = useCompositionNavigationStore((s) => s.activeCompositionId)
  const activeComposition = useCompositionsStore((s) =>
    activeCompositionId ? s.compositionById[activeCompositionId] : undefined,
  )
  const projectWidth = useProjectStore((s) => s.currentProject?.metadata.width)
  const projectHeight = useProjectStore((s) => s.currentProject?.metadata.height)
  const projectFps = useProjectStore((s) => s.currentProject?.metadata.fps)
  const projectBgColor = useProjectStore((s) => s.currentProject?.metadata.backgroundColor)

  const width = preferProjectStoreMetadata ? (activeComposition?.width ?? projectWidth ?? project.width) : project.width
  const height = preferProjectStoreMetadata ? (activeComposition?.height ?? projectHeight ?? project.height) : project.height
  const fps = preferProjectStoreMetadata ? (activeComposition?.fps ?? projectFps ?? project.fps) : project.fps
  const backgroundColor = preferProjectStoreMetadata
    ? (activeComposition?.backgroundColor ?? projectBgColor ?? project.backgroundColor ?? '#000000')
    : (project.backgroundColor ?? '#000000')

  const maxItemEndFrame = useItemsStore((s) => s.maxItemEndFrame)
  const totalFrames =
    durationInFrames !== undefined
      ? Math.max(1, Math.round(durationInFrames))
      : maxItemEndFrame > 0
        ? maxItemEndFrame
        : fps * DEFAULT_EMPTY_TIMELINE_SECONDS
  const isPathEditModeActive = isMaskEditingActive && !isPenModeActive
  const canFinishPenPath = isShapePenModeActive && penVertexCount >= 2
  const selectedVertexCount = selectedVertexIndices.length
  const hasSelectedVertex = selectedVertexCount > 0
  const remainingPenPoints = Math.max(0, 2 - penVertexCount)
  const displayedEditVertexCount = previewVertexCount || editVertexCount
  const penModeHint = canFinishPenPath
    ? t('editor.shapeSection.penFinishHint')
    : penVertexCount === 0
      ? t('preview.path.first')
      : t('preview.path.more', { count: remainingPenPoints })
  const editModeHint = t('editor.shapeSection.editPathHint')
  const selectedVertexHint =
    selectedVertexCount === 0
      ? t('preview.path.select')
      : selectedVertexCount === 1 && selectedVertexIndex !== null
        ? t('preview.path.selected', { index: selectedVertexIndex + 1 })
        : t('preview.path.selectedCount', { count: selectedVertexCount })

  const sourcePreviewMediaId = useEditorStore((s) => s.sourcePreviewMediaId)
  const colorScopesOpen = useEditorStore((s) => s.colorScopesOpen)
  const workspace = useEditorStore((s) => s.workspace)
  const effectivePreviewPadding =
    workspace === 'color' ? Math.min(editorLayout.previewPadding, 12) : editorLayout.previewPadding

  useLayoutEffect(() => {
    const element = previewContainerRef.current
    if (!element) return
    let rafId: number | null = null
    let lastUpdateTs = 0

    const updateSize = () => {
      const rect = element.getBoundingClientRect()
      const nextWidth = Math.max(0, Math.floor(rect.width - effectivePreviewPadding))
      const nextHeight = Math.max(0, Math.floor(rect.height - effectivePreviewPadding))

      setContainerSize((prev) => {
        if (prev.width === nextWidth && prev.height === nextHeight) {
          return prev
        }
        return { width: nextWidth, height: nextHeight }
      })
    }

    const scheduleUpdate = () => {
      if (rafId !== null) return
      rafId = requestAnimationFrame(() => {
        const now = performance.now()
        if (now - lastUpdateTs < PREVIEW_RESIZE_MIN_UPDATE_MS) {
          rafId = requestAnimationFrame(() => {
            rafId = null
            lastUpdateTs = performance.now()
            updateSize()
          })
          return
        }
        rafId = null
        lastUpdateTs = now
        updateSize()
      })
    }

    updateSize()

    const resizeObserver = new ResizeObserver(scheduleUpdate)
    resizeObserver.observe(element)

    return () => {
      resizeObserver.disconnect()
      if (rafId !== null) {
        cancelAnimationFrame(rafId)
      }
    }
  }, [effectivePreviewPadding])

  const liveProject = useMemo(
    () => ({ width, height, fps, backgroundColor }),
    [width, height, fps, backgroundColor],
  )

  const multicamItemId = useMulticamStore((s) => s.activeItemId)
  const multicamSequence = useMulticamStore((s) => s.sequence)
  const multicamItem = useItemsStore((s) => (multicamItemId ? s.itemById[multicamItemId] : undefined))
  const itemMulticam = (multicamItem as { metadata?: { multicam?: MulticamSequence } } | undefined)?.metadata?.multicam
  const effectiveMulticamSequence = Array.isArray(itemMulticam?.cuts) ? itemMulticam : multicamSequence
  const multicamLayout = useMulticamStore((s) => s.layout)
  const multicamMonitorOpen = useMulticamStore((s) => s.isMonitorOpen)
  const multicamLiveCutArmed = useMulticamStore((s) => s.liveCutArmed)
  const isMulticamActive = Boolean(multicamMonitorOpen && effectiveMulticamSequence && multicamItemId)
  const multicamViewActiveRef = useRef(false)

  useEffect(() => {
    const setMulticamView =
      typeof window !== 'undefined' ? window.editorHost?.playback?.setMulticamView : undefined
    if (!setMulticamView) return
    if (isMulticamActive) {
      multicamViewActiveRef.current = true
      void setMulticamView({ layout: multicamLayout, enabled: true }).catch((error) => {
        logger.warn('Failed to enable live multicam grid view:', error)
      })
    } else if (multicamViewActiveRef.current) {
      multicamViewActiveRef.current = false
      void setMulticamView(null).catch((error) => {
        logger.warn('Failed to disable live multicam grid view:', error)
      })
    }
  }, [isMulticamActive, multicamLayout])

  useEffect(() => {
    return () => {
      if (!multicamViewActiveRef.current) return
      multicamViewActiveRef.current = false
      const setMulticamView =
        typeof window !== 'undefined' ? window.editorHost?.playback?.setMulticamView : undefined
      if (!setMulticamView) return
      void setMulticamView(null).catch((error) => {
        logger.warn('Failed to reset live multicam grid view on unmount:', error)
      })
    }
  }, [])
  const currentFrame = usePlaybackStore((s) => (isMulticamActive ? s.currentFrame : 0))
  const isPlaying = usePlaybackStore((s) => s.isPlaying)
  const selectedItemId = useSelectionStore((s) => s.selectedItemIds[0] ?? null)
  const activeParticleConfig = useParticleEmitterUiStore((s) =>
    selectedItemId && s.enabledByItemId[selectedItemId] ? s.configsByItemId[selectedItemId] : null,
  )
  const showSourceMonitor = !!sourcePreviewMediaId && workspace !== 'color'
  const scopesPanelOpen = workspace === 'color' && colorScopesOpen

  const [sourceSplitPercent, setSourceSplitPercent] = useState(PREVIEW_SOURCE_SPLIT_DEFAULT_PERCENT)
  const [scopesSplitPercent, setScopesSplitPercent] = useState(PREVIEW_SCOPES_SPLIT_DEFAULT_PERCENT)
  const [isPanelDragging, setIsPanelDragging] = useState(false)

  const splitContainerRef = useRef<HTMLDivElement>(null)
  const isDraggingSourceSplitRef = useRef(false)
  const pendingSourceSplitPercentRef = useRef<number | null>(null)
  const sourceSplitDragRafRef = useRef<number | null>(null)
  const lastSourceSplitDragUpdateTsRef = useRef(0)
  const sourceSplitDragCleanupRef = useRef<(() => void) | null>(null)
  const isDraggingScopesSplitRef = useRef(false)
  const pendingScopesSplitPercentRef = useRef<number | null>(null)
  const scopesSplitDragRafRef = useRef<number | null>(null)
  const lastScopesSplitDragUpdateTsRef = useRef(0)
  const scopesSplitDragCleanupRef = useRef<(() => void) | null>(null)

  const handleCloseSourceMonitor = useCallback(() => {
    useEditorStore.getState().setSourcePreviewMediaId(null)
  }, [])

  const handleCloseColorScopes = useCallback(() => {
    useEditorStore.getState().setColorScopesOpen(false)
  }, [])

  const displayedScopesSplitPercent = scopesPanelOpen
    ? Math.max(
        PREVIEW_SIDE_PANEL_MIN_PERCENT,
        Math.min(PREVIEW_SIDE_PANEL_MAX_PERCENT, scopesSplitPercent),
      )
    : 0

  const availableForSourceProgram = 100 - displayedScopesSplitPercent
  const proportionalSource = (sourceSplitPercent / 100) * availableForSourceProgram
  const displayedSourceSplitPercent = showSourceMonitor
    ? Math.max(
        PREVIEW_SIDE_PANEL_MIN_PERCENT,
        Math.min(availableForSourceProgram - PREVIEW_SIDE_PANEL_MIN_PERCENT, proportionalSource),
      )
    : 0

  const sourceResetPercent = PREVIEW_SOURCE_SPLIT_DEFAULT_PERCENT
  const scopesResetPercent = PREVIEW_SCOPES_SPLIT_DEFAULT_PERCENT

  const handleResetSourceSplit = useCallback(() => {
    setSourceSplitPercent(sourceResetPercent)
  }, [sourceResetPercent])

  const handleResetScopesSplit = useCallback(() => {
    setScopesSplitPercent(scopesResetPercent)
  }, [scopesResetPercent])

  const handleSourceSplitDragStart = useCallback(
    (event: React.MouseEvent<HTMLDivElement>) => {
      event.preventDefault()
      isDraggingSourceSplitRef.current = true
      setIsPanelDragging(true)
      document.body.style.cursor = 'col-resize'
      document.body.style.userSelect = 'none'

      const handleMouseMove = (mouseEvent: MouseEvent) => {
        if (!isDraggingSourceSplitRef.current || !splitContainerRef.current) return
        const rect = splitContainerRef.current.getBoundingClientRect()
        const absPercent = ((mouseEvent.clientX - rect.left) / rect.width) * 100
        const available = 100 - (scopesPanelOpen ? displayedScopesSplitPercent : 0)
        pendingSourceSplitPercentRef.current =
          available > 0 ? Math.max(0, Math.min(100, (absPercent / available) * 100)) : 50

        if (sourceSplitDragRafRef.current !== null) return
        sourceSplitDragRafRef.current = requestAnimationFrame(() => {
          sourceSplitDragRafRef.current = null
          const now = performance.now()
          if (now - lastSourceSplitDragUpdateTsRef.current < SPLIT_DRAG_MIN_UPDATE_MS) {
            return
          }
          lastSourceSplitDragUpdateTsRef.current = now
          const pendingPercent = pendingSourceSplitPercentRef.current
          if (pendingPercent !== null) {
            setSourceSplitPercent(pendingPercent)
          }
        })
      }

      const cleanup = () => {
        const pendingPercent = pendingSourceSplitPercentRef.current
        if (pendingPercent !== null) {
          setSourceSplitPercent(pendingPercent)
        }
        if (sourceSplitDragRafRef.current !== null) {
          cancelAnimationFrame(sourceSplitDragRafRef.current)
          sourceSplitDragRafRef.current = null
        }
        isDraggingSourceSplitRef.current = false
        pendingSourceSplitPercentRef.current = null
        setIsPanelDragging(false)
        document.body.style.cursor = ''
        document.body.style.userSelect = ''
        document.removeEventListener('mousemove', handleMouseMove)
        document.removeEventListener('mouseup', handleMouseUp)
        sourceSplitDragCleanupRef.current = null
      }

      const handleMouseUp = () => {
        cleanup()
      }

      sourceSplitDragCleanupRef.current = cleanup
      document.addEventListener('mousemove', handleMouseMove)
      document.addEventListener('mouseup', handleMouseUp)
    },
    [scopesPanelOpen, displayedScopesSplitPercent],
  )

  const handleScopesSplitDragStart = useCallback((event: React.MouseEvent<HTMLDivElement>) => {
    event.preventDefault()
    isDraggingScopesSplitRef.current = true
    setIsPanelDragging(true)
    document.body.style.cursor = 'col-resize'
    document.body.style.userSelect = 'none'

    const handleMouseMove = (mouseEvent: MouseEvent) => {
      if (!isDraggingScopesSplitRef.current || !splitContainerRef.current) return
      const rect = splitContainerRef.current.getBoundingClientRect()
      pendingScopesSplitPercentRef.current = ((rect.right - mouseEvent.clientX) / rect.width) * 100

      if (scopesSplitDragRafRef.current !== null) return
      scopesSplitDragRafRef.current = requestAnimationFrame(() => {
        scopesSplitDragRafRef.current = null
        const now = performance.now()
        if (now - lastScopesSplitDragUpdateTsRef.current < SPLIT_DRAG_MIN_UPDATE_MS) {
          return
        }
        lastScopesSplitDragUpdateTsRef.current = now
        const pendingPercent = pendingScopesSplitPercentRef.current
        if (pendingPercent !== null) {
          setScopesSplitPercent(
            Math.max(
              PREVIEW_SIDE_PANEL_MIN_PERCENT,
              Math.min(PREVIEW_SIDE_PANEL_MAX_PERCENT, pendingPercent),
            ),
          )
        }
      })
    }

    const cleanup = () => {
      const pendingPercent = pendingScopesSplitPercentRef.current
      if (pendingPercent !== null) {
        setScopesSplitPercent(
          Math.max(
            PREVIEW_SIDE_PANEL_MIN_PERCENT,
            Math.min(PREVIEW_SIDE_PANEL_MAX_PERCENT, pendingPercent),
          ),
        )
      }
      if (scopesSplitDragRafRef.current !== null) {
        cancelAnimationFrame(scopesSplitDragRafRef.current)
        scopesSplitDragRafRef.current = null
      }
      isDraggingScopesSplitRef.current = false
      pendingScopesSplitPercentRef.current = null
      setIsPanelDragging(false)
      document.body.style.cursor = ''
      document.body.style.userSelect = ''
      document.removeEventListener('mousemove', handleMouseMove)
      document.removeEventListener('mouseup', handleMouseUp)
      scopesSplitDragCleanupRef.current = null
    }

    const handleMouseUp = () => {
      cleanup()
    }

    scopesSplitDragCleanupRef.current = cleanup
    document.addEventListener('mousemove', handleMouseMove)
    document.addEventListener('mouseup', handleMouseUp)
  }, [])

  useEffect(() => {
    return () => {
      sourceSplitDragCleanupRef.current?.()
      scopesSplitDragCleanupRef.current?.()
    }
  }, [])

  const { hideProgram } = usePreviewLayout()
  const interactiveCanvasToolActive = useInteractiveCanvasToolActive()
  const { mainPreview, finalBanner, pinButton } = useMainPreview(
    activeCompositionId,
    projectFps,
    interactiveCanvasToolActive || isMulticamActive,
  )
  const hasSidePanels = !hideProgram && (showSourceMonitor || scopesPanelOpen)
  const previewChrome: PreviewChrome = workspace === 'color' ? 'color' : 'edit'
  const programPanelPercent = Math.max(
    0,
    100 - displayedSourceSplitPercent - displayedScopesSplitPercent,
  )

  return (
    <div
      ref={splitContainerRef}
      className={hideProgram ? 'flex flex-1 min-h-0 min-w-0 flex-col relative' : 'flex-1 flex min-h-0 min-w-0 relative'}
      data-preview-hidden={hideProgram}
      role="region"
      aria-label="Preview area"
    >
      {showSourceMonitor && sourcePreviewMediaId && (
        <>
          <InteractionLockRegion
            locked={isMaskEditingActive}
            className={hideProgram ? 'order-first flex-1' : 'h-full'}
            overlayClassName="rounded-none"
            style={hideProgram ? undefined : { width: `${displayedSourceSplitPercent}%` }}
          >
            <div className="flex h-full flex-col min-w-0">
              <Suspense fallback={null}>
                <LazySourceMonitor
                  key={sourcePreviewMediaId}
                  mediaId={sourcePreviewMediaId}
                  onClose={handleCloseSourceMonitor}
                />
              </Suspense>
            </div>
          </InteractionLockRegion>
          <InteractionLockRegion locked={isMaskEditingActive} className={hideProgram ? 'hidden' : undefined} overlayClassName="rounded-none">
            <PreviewSplitHandle
              onMouseDown={handleSourceSplitDragStart}
              onReset={handleResetSourceSplit}
              showReset={Math.abs(displayedSourceSplitPercent - sourceResetPercent) > 0.5}
              resetLabel="Reset source monitor width"
              resetTooltip="Reset Source Monitor Width"
            />
          </InteractionLockRegion>
        </>
      )}

      <div
        className={`flex flex-col min-w-0 min-h-0 ${hasSidePanels ? '' : 'flex-1'}`}
        style={hideProgram ? controlsOnlyStyle : hasSidePanels ? { width: `${programPanelPercent}%` } : undefined}
        role="region"
        aria-label="Program monitor"
      >
        {hasSidePanels && (
          <div
            className="border-b border-border flex items-center px-3 flex-shrink-0"
            style={{ height: EDITOR_LAYOUT_CSS_VALUES.previewSplitHeaderHeight }}
          >
            <span className="text-xs text-muted-foreground">{t('preview.stage.videoPreview')}</span>
          </div>
        )}

        <div className="flex-1 flex flex-col min-w-0 min-h-0">
          {/* The program surface owns playback and feeds the second monitor. Keep it
              mounted and measurable even when only the transport is visible here. */}
          <div
            ref={previewContainerRef}
            inert={hideProgram}
            className={hideProgram
              ? 'invisible pointer-events-none absolute left-0 top-0 h-screen w-screen overflow-hidden'
              : 'flex-1 min-h-0 relative overflow-hidden'}
            aria-label={t('preview.stage.videoPreview')}
          >
            {multicamMonitorOpen && effectiveMulticamSequence && multicamItemId ? (
              <div className="relative h-full w-full" data-testid="preview-multicam-grid-host">
                <MulticamGridMonitor
                  itemId={multicamItemId}
                  compositionId={activeCompositionId ?? undefined}
                  sequence={effectiveMulticamSequence}
                  layout={multicamLayout}
                  currentFrame={currentFrame}
                  clipFrom={multicamItem?.from ?? 0}
                  clipDurationFrames={multicamItem?.durationInFrames}
                  isPlaying={isPlaying}
                  liveCutArmed={multicamLiveCutArmed}
                  onClose={() => useMulticamStore.getState().closeMonitor()}
                  onLayoutChange={(nextLayout) => useMulticamStore.getState().setLayout(nextLayout)}
                  onSwitchAngle={(cmd) => {
                    if (typeof cmd.rollCutIndex === 'number') useMulticamStore.getState().rollCutLocal(cmd.rollCutIndex, cmd.timelineFrame)
                    else if (typeof cmd.angleIndex === 'number') useMulticamStore.getState().recordCutLocal(cmd.timelineFrame, cmd.angleIndex)
                    const typed: EditorCommand = {
                      op: 'switchMulticamAngle',
                      composition_id: cmd.compositionId,
                      item_id: cmd.itemId,
                      timeline_frame: cmd.timelineFrame,
                      angle_index: cmd.angleIndex,
                      roll_cut_index: cmd.rollCutIndex,
                      audio_mode: cmd.audioMode,
                    }
                    void useSessionStore.getState().dispatchCommand(typed, { type: 'SWITCH_MULTICAM_ANGLE' })
                  }}
                  onAudioModeChange={(cmd) => {
                    if (cmd.audioMode) useMulticamStore.getState().setAudioMode(cmd.audioMode)
                    const typed: EditorCommand = {
                      op: 'switchMulticamAngle',
                      composition_id: cmd.compositionId,
                      item_id: cmd.itemId,
                      timeline_frame: cmd.timelineFrame,
                      angle_index: cmd.angleIndex,
                      audio_mode: cmd.audioMode,
                    }
                    void useSessionStore.getState().dispatchCommand(typed, { type: 'SET_MULTICAM_AUDIO_MODE' })
                  }}
                  onFlatten={(cmd) => {
                    const typed: EditorCommand = {
                      op: 'flattenMulticam',
                      composition_id: cmd.compositionId,
                      item_id: cmd.itemId,
                      video_track_id: cmd.videoTrackId,
                      audio_track_id: cmd.audioTrackId,
                    }
                    void useSessionStore.getState().dispatchCommand(typed, { type: 'FLATTEN_MULTICAM' })
                    useMulticamStore.getState().closeMonitor()
                  }}
                >
                  <ProgramPreviewSurface
                    project={liveProject}
                    containerSize={containerSize}
                    suspendOverlay={isPanelDragging}
                    suppress3dOverlays={true}
                    chrome={previewChrome}
                  />
                </MulticamGridMonitor>
              </div>
            ) : (
              <ProgramPreviewSurface
                project={liveProject}
                containerSize={containerSize}
                suspendOverlay={isPanelDragging}
                mainPreview={mainPreview}
                suppress3dOverlays={!!mainPreview}
                chrome={previewChrome}
              />
            )}
            {finalBanner}
            {!mainPreview && selectedItemId && activeParticleConfig && containerSize.width > 0 && containerSize.height > 0 && (
              <div
                className="pointer-events-none absolute inset-0 z-10"
                data-testid="preview-particle-emitter-overlay-host"
              >
                <ParticleEmitterOverlay
                  viewportSize={[containerSize.width, containerSize.height]}
                  canvasSize={[liveProject.width, liveProject.height]}
                  config={activeParticleConfig}
                  onChange={(next) => {
                    useParticleEmitterUiStore.getState().setConfig(selectedItemId, next)
                    const existingMetadata = readExistingItemMetadata(selectedItemId)
                    const storeItem = useItemsStore.getState().itemById[selectedItemId] ?? null
                    void dispatchItemFieldPatch(
                      selectedItemId,
                      { metadata: { ...existingMetadata, particleSystem: next } },
                      { type: 'UPDATE_PARTICLE_SYSTEM', payload: { id: selectedItemId } },
                      storeItem,
                    )
                  }}
                />
              </div>
            )}
          </div>

          {isPenModeActive ? (
            <div
              className="@container border-t border-border panel-header flex items-center px-3 flex-shrink-0 gap-3 overflow-hidden"
              style={{
                height: `calc(1.75rem + ${EDITOR_LAYOUT_CSS_VALUES.previewControlsHeight})`,
              }}
              role="toolbar"
              aria-label={t('editor.mediaSidebar.pen')}
            >
              <div className="flex min-w-0 flex-1 items-center gap-3">
                <div className="flex items-center gap-2 flex-shrink-0">
                  <span className="text-[10px] font-semibold uppercase tracking-[0.18em] text-cyan-500">
                    {t('editor.mediaSidebar.pen')}
                  </span>
                  <span className="rounded-full bg-cyan-500/10 px-2 py-0.5 text-[10px] font-medium text-cyan-600">
                    {t('editor.preview.pointCount', { count: penVertexCount })}
                  </span>
                </div>
                <span className="min-w-0 truncate text-xs text-muted-foreground">
                  {penModeHint}
                </span>
              </div>
              <div className="flex flex-shrink-0 items-center gap-2">
                <span className="hidden text-[11px] text-muted-foreground @min-[960px]:inline">
                  {t('preview.path.backspace')}
                </span>
                <Button
                  type="button"
                  size="sm"
                  className="h-8 px-3 text-[11px]"
                  disabled={!canFinishPenPath}
                  onClick={requestFinishPenMode}
                >
                  {t('editor.shapeSection.finishOpenPath')}
                </Button>
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  className="h-8 px-3 text-[11px]"
                  onClick={requestCancelPenMode}
                >
                  {t('common.cancel')}
                </Button>
              </div>
            </div>
          ) : isPathEditModeActive ? (
            <div
              className="@container border-t border-border panel-header flex items-center px-3 flex-shrink-0 gap-3 overflow-hidden"
              style={{
                height: `calc(1.75rem + ${EDITOR_LAYOUT_CSS_VALUES.previewControlsHeight})`,
              }}
              role="toolbar"
              aria-label={t('editor.shapeSection.editPath')}
            >
              <div className="flex min-w-0 flex-1 items-center gap-3">
                <div className="flex min-w-0 items-center gap-2 @min-[640px]:shrink-0">
                  <span className="truncate text-[10px] font-semibold uppercase tracking-[0.18em] text-cyan-500">
                    {t('editor.shapeSection.editPath')}
                  </span>
                  <span className="shrink-0 rounded-full bg-cyan-500/10 px-2 py-0.5 text-[10px] font-medium text-cyan-600">
                    {t('editor.preview.pointCount', { count: displayedEditVertexCount })}
                  </span>
                </div>
                <span className="hidden min-w-0 truncate text-xs text-muted-foreground @min-[640px]:block">
                  {editModeHint}
                </span>
                <span className="hidden min-w-0 truncate text-[11px] text-muted-foreground @min-[960px]:block">
                  {t('editor.preview.maskEditHint')}
                </span>
                <span className="hidden min-w-0 truncate text-[11px] text-muted-foreground @min-[1200px]:block">
                  {selectedVertexHint}
                </span>
              </div>
              <div className="flex shrink-0 items-center gap-2">
                <Button
                  type="button"
                  size="sm"
                  variant={hasSelectedVertex ? 'secondary' : 'outline'}
                  className="h-8 px-3 text-[11px]"
                  disabled={!hasSelectedVertex}
                  onClick={() => requestConvertSelectedVertex('corner')}
                >
                  {t('editor.preview.maskCorner')}
                </Button>
                <Button
                  type="button"
                  size="sm"
                  variant={hasSelectedVertex ? 'secondary' : 'outline'}
                  className="h-8 px-3 text-[11px]"
                  disabled={!hasSelectedVertex}
                  onClick={() => requestConvertSelectedVertex('bezier')}
                >
                  {t('editor.preview.maskBezier')}
                </Button>
                <Button
                  type="button"
                  size="sm"
                  className="h-8 px-3 text-[11px]"
                  onClick={stopMaskEditing}
                >
                  {t('common.done')}
                </Button>
              </div>
            </div>
          ) : (
            <InteractionLockRegion locked={false} overlayClassName="rounded-none">
              <div className="flex flex-col flex-shrink-0">
                {previewChrome === 'edit' && !hideProgram && !mainPreview && (
                  <div className="border-t border-border panel-header flex h-7 items-center justify-center overflow-hidden px-3">
                    <div className="flex items-center gap-0">
                      <AlignmentToolbar projectSize={{ width, height }} />
                    </div>
                  </div>
                )}

                {/* Playback controls row */}
                <div
                  className="@container border-t border-border panel-header flex items-center justify-between gap-2 px-2.5 overflow-hidden"
                  style={{ height: EDITOR_LAYOUT_CSS_VALUES.previewControlsHeight }}
                >
                  <div className="flex min-w-0 shrink items-center gap-1.5 overflow-hidden">
                    <TimecodeDisplay fps={fps} totalFrames={totalFrames} />
                    <ProgramShuttleIndicator />
                  </div>

                  <div className="flex shrink-0 items-center gap-1.5">
                    <PlaybackControls totalFrames={totalFrames} fps={fps} />
                  </div>

                  <div className="flex shrink-0 items-center">
                    {pinButton}
                    {!hideProgram && <PreviewZoomControls />}
                  </div>
                </div>
              </div>
            </InteractionLockRegion>
          )}
        </div>
      </div>

      {scopesPanelOpen && (
        <>
          <InteractionLockRegion locked={isMaskEditingActive} className={hideProgram ? 'hidden' : undefined} overlayClassName="rounded-none">
            <PreviewSplitHandle
              onMouseDown={handleScopesSplitDragStart}
              onReset={handleResetScopesSplit}
              showReset={Math.abs(displayedScopesSplitPercent - scopesResetPercent) > 0.5}
              resetLabel={t('editor.preview.resetScopesWidth')}
              resetTooltip={t('editor.preview.resetScopesWidth')}
            />
          </InteractionLockRegion>
          <InteractionLockRegion
            locked={isMaskEditingActive}
            className={hideProgram ? 'order-first flex-1' : 'h-full'}
            overlayClassName="rounded-none"
            style={hideProgram ? undefined : { width: `${displayedScopesSplitPercent}%` }}
          >
            <div className="flex h-full flex-col min-w-0">
              <Suspense fallback={null}>
                <LazyColorScopesMonitor onClose={handleCloseColorScopes} />
              </Suspense>
            </div>
          </InteractionLockRegion>
        </>
      )}
    </div>
  )
})
