import { memo, useEffect, useLayoutEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Plus, Spline } from 'lucide-react'
import { ErrorBoundary } from '@/components/error-boundary'
import { Button } from '@/components/ui/button'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSelectionStore } from '@/shared/state/selection'
import {
  getActiveTabId,
  openItemsInMotion,
  repairCompositeCompositionEditorialLeak,
  useCompositionNavigationStore,
  useCompositionsStore,
  useItemsStore,
  useTimelineSettingsStore,
} from '@/features/editor/deps/timeline-store'
import { useEditorStore } from '@/shared/state/editor'
import { PreviewArea } from '../preview-area'
import { KeyframeGraphPanel } from '@/features/editor/deps/timeline-keyframe-ui'
import { CompositingTimeline } from './compositing-timeline'
import { NewCompositionDialog } from './new-composition-dialog'
import { useComposeUiStore } from './compose-ui-store'
import { motionCompositionToOpen } from './motion-entry'

interface MotionWorkspaceProject {
  width: number
  height: number
  fps: number
  backgroundColor?: string
}

function restoreMotionReturnTimeline(): void {
  const nav = useCompositionNavigationStore.getState()
  const override = nav.consumePendingMotionReturnTab()
  const composeUi = useComposeUiStore.getState()
  if (override.captured) {
    composeUi.clearMotionReturnTab()
    nav.switchToSequence(override.tabId)
    return
  }
  if (!composeUi.motionReturnTabCaptured) return
  const returnTabId = composeUi.motionReturnTabId
  composeUi.clearMotionReturnTab()
  nav.switchToSequence(returnTabId)
}

function getMotionReturnTabAtMount(): string | null {
  const navigation = useCompositionNavigationStore.getState()
  const pending = navigation.consumePendingMotionReturnTab()
  if (pending.captured) return pending.tabId
  const activeComposition = navigation.activeCompositionId
    ? useCompositionsStore.getState().compositionById[navigation.activeCompositionId]
    : undefined
  if (activeComposition?.editorKind === 'composite-2d') return null
  return getActiveTabId(navigation.breadcrumbs)
}

export const MotionPreviewArea = memo(function MotionPreviewArea({
  project,
}: {
  project: MotionWorkspaceProject
}) {
  const { t } = useTranslation()
  const [createDialogOpen, setCreateDialogOpen] = useState(false)
  const activeCompositionId = useCompositionNavigationStore((state) => state.activeCompositionId)
  const activeComposition = useCompositionsStore((state) =>
    activeCompositionId ? state.compositionById[activeCompositionId] : undefined,
  )
  const mainHolder = useCompositionNavigationStore((state) => state.mainHolder)
  const timelineItems = useItemsStore((state) => state.items)
  const selectedItemIds = useSelectionStore((state) => state.selectedItemIds)
  const playheadCandidateId = usePlaybackStore((state) => {
    if (timelineItems.length === 0 || selectedItemIds.length > 0) return null
    const f = state.currentFrame
    const visual = timelineItems.find(
      (item) => item.type !== 'audio' && item.from <= f && f < item.from + item.durationInFrames,
    )
    if (visual) return visual.id
    const any = timelineItems.find(
      (item) => item.from <= f && f < item.from + item.durationInFrames,
    )
    return any?.id ?? null
  })
  const isTimelineLoading = useTimelineSettingsStore((state) => state.isTimelineLoading)
  const candidateClips = useMemo(() => {
    if (timelineItems.length === 0) return []
    const selectedSet = new Set(selectedItemIds)
    const selected = timelineItems.filter((item) => selectedSet.has(item.id))
    if (selected.length > 0) return selected
    if (playheadCandidateId) {
      const hit = timelineItems.find((item) => item.id === playheadCandidateId)
      if (hit) return [hit]
    }
    const fallback = timelineItems.find((item) => item.type !== 'audio') ?? timelineItems[0]
    return fallback ? [fallback] : []
  }, [playheadCandidateId, timelineItems, selectedItemIds])
  const candidateClipIds = useMemo(
    () => candidateClips.map((item) => item.id),
    [candidateClips],
  )
  const primaryCandidateLabel = candidateClips[0]?.label || 'Clip'
  const previewProject = useMemo(() => {
    if (
      isTimelineLoading ||
      !mainHolder ||
      activeComposition?.editorKind !== 'composite-2d'
    ) {
      return null
    }
    return {
      width: activeComposition.width,
      height: activeComposition.height,
      fps: activeComposition.fps,
      backgroundColor: activeComposition.backgroundColor,
      durationInFrames: activeComposition.durationInFrames,
    }
  }, [activeComposition, isTimelineLoading, mainHolder])

  if (!previewProject) {
    return (
      <>
        <section
          className="flex min-h-0 min-w-0 flex-1 items-center justify-center bg-video-preview-background p-6"
          role="region"
          aria-label={t('editor.compose.title')}
          data-testid="motion-preview-empty"
        >
          <div className="flex max-w-sm flex-col items-center text-center">
            <div className="mb-3 flex h-10 w-10 items-center justify-center rounded-lg border border-border bg-panel-header text-primary shadow-sm">
              <Spline className="h-5 w-5" />
            </div>
            <h2 className="text-sm font-semibold text-foreground">
              {t('editor.compose.emptyTitle')}
            </h2>
            <p className="mt-1 max-w-xs text-xs leading-5 text-muted-foreground">
              {candidateClips.length > 0
                ? t('editor.compose.emptyWithClipDescription')
                : t('editor.compose.emptyDescription')}
            </p>
            <div className="mt-4 flex flex-wrap items-center justify-center gap-2">
              {candidateClips.length > 0 ? (
                <>
                  <Button
                    type="button"
                    size="sm"
                    className="h-8 max-w-64 gap-1.5 text-xs"
                    data-testid="motion-empty-animate-clip"
                    onClick={() => openItemsInMotion(candidateClipIds)}
                  >
                    <Spline className="h-3.5 w-3.5 shrink-0" />
                    <span className="truncate">
                      {candidateClips.length === 1
                        ? t('editor.compose.animateSelectedClip', { name: primaryCandidateLabel })
                        : t('editor.compose.animateSelectedClips', {
                            count: candidateClips.length,
                          })}
                    </span>
                  </Button>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    className="h-8 gap-1.5 text-xs"
                    onClick={() => setCreateDialogOpen(true)}
                  >
                    <Plus className="h-3.5 w-3.5" />
                    {t('editor.compose.newEmptyComposition')}
                  </Button>
                </>
              ) : (
                <Button
                  type="button"
                  size="sm"
                  className="h-8 gap-1.5 text-xs"
                  onClick={() => setCreateDialogOpen(true)}
                >
                  <Plus className="h-3.5 w-3.5" />
                  {t('editor.compose.newComposition')}
                </Button>
              )}
            </div>
          </div>
        </section>
        <NewCompositionDialog
          open={createDialogOpen}
          onOpenChange={setCreateDialogOpen}
          defaults={project}
        />
      </>
    )
  }

  return (
    <PreviewArea
      project={previewProject}
      durationInFrames={previewProject.durationInFrames}
      preferProjectStoreMetadata={false}
    />
  )
})

export const MotionTimelineDock = memo(function MotionTimelineDock({
  project,
}: {
  project: MotionWorkspaceProject
}) {
  const activeCompositionId = useCompositionNavigationStore((state) => state.activeCompositionId)
  const activeComposition = useCompositionsStore((state) =>
    activeCompositionId ? state.compositionById[activeCompositionId] : undefined,
  )
  const mainHolder = useCompositionNavigationStore((state) => state.mainHolder)
  const isTimelineLoading = useTimelineSettingsStore((state) => state.isTimelineLoading)
  const compositions = useCompositionsStore((state) => state.compositions)
  const motionCompositions = useMemo(
    () => compositions.filter((composition) => composition.editorKind === 'composite-2d'),
    [compositions],
  )
  const lastOpenedCompositionId = useComposeUiStore((state) => state.lastOpenedCompositionId)
  const setLastOpenedCompositionId = useComposeUiStore((state) => state.setLastOpenedCompositionId)
  // The layers have their keyframes in the Motion timeline; cameras and lights have no layer there.
  const isCameraPanelOpen = useSelectionStore(
    (state) =>
      state.editKeyframePanelOpen &&
      (state.selectedSceneObject?.kind === 'camera' || state.selectedSceneObject?.kind === 'light'),
  )

  useLayoutEffect(() => {
    useComposeUiStore.getState().captureMotionReturnTab(getMotionReturnTabAtMount())
    const unsubscribeWorkspace = useEditorStore.subscribe((state, previousState) => {
      if (previousState.workspace === 'motion' && state.workspace !== 'motion') {
        restoreMotionReturnTimeline()
      }
    })
    return () => {
      unsubscribeWorkspace()
      if (useEditorStore.getState().workspace !== 'motion') {
        restoreMotionReturnTimeline()
      }
    }
  }, [])

  useEffect(() => {
    usePlaybackStore.getState().pause()
  }, [])

  useEffect(() => {
    if (activeComposition?.editorKind !== 'composite-2d' || !activeCompositionId) return
    if (mainHolder) {
      const wrapper = mainHolder.items.find((item) => item.compositionId === activeCompositionId)
      repairCompositeCompositionEditorialLeak({
        compositionId: activeCompositionId,
        editorialItemIds: mainHolder.items.map((item) => item.id),
        suggestedDurationInFrames: wrapper
          ? (wrapper.sourceDuration ?? wrapper.durationInFrames)
          : undefined,
      })
    }
    setLastOpenedCompositionId(activeCompositionId)
  }, [activeComposition, activeCompositionId, mainHolder, setLastOpenedCompositionId])

  useEffect(() => {
    if (isTimelineLoading) return
    if (useEditorStore.getState().workspace !== 'motion') return
    if (activeComposition?.editorKind === 'composite-2d' && mainHolder) return
    const target = motionCompositionToOpen({
      motionIds: motionCompositions.map((composition) => composition.id),
      activeCompositionId,
      items: useItemsStore.getState().items,
      selectedItemIds: useSelectionStore.getState().selectedItemIds,
      lastOpenedCompositionId,
    })
    if (!target) return
    const { currentFrame, setCurrentFrame } = usePlaybackStore.getState()
    useCompositionNavigationStore.getState().switchToSequence(target)
    if (target === activeCompositionId) setCurrentFrame(currentFrame)
  }, [
    activeComposition,
    activeCompositionId,
    isTimelineLoading,
    lastOpenedCompositionId,
    mainHolder,
    motionCompositions,
  ])

  if (isTimelineLoading || !mainHolder || activeComposition?.editorKind !== 'composite-2d') {
    return <div className="h-full bg-background" data-testid="motion-timeline-empty" />
  }

  return (
    <ErrorBoundary level="feature">
      <div className="flex h-full flex-col">
        <CompositingTimeline className="min-h-0 flex-1" defaults={project} />
        {isCameraPanelOpen && (
          <KeyframeGraphPanel
            isOpen
            onClose={() => useSelectionStore.getState().setEditKeyframePanelOpen(false)}
          />
        )}
      </div>
    </ErrorBoundary>
  )
})
