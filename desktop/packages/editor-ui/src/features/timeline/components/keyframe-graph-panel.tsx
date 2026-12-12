import {
  memo,
  useState,
  useCallback,
  useMemo,
  useRef,
  useEffect,
  type RefObject,
  type PointerEvent as ReactPointerEvent,
} from 'react'
import { useTranslation } from 'react-i18next'
import { useHotkeys } from 'react-hotkeys-hook'
import { ClipboardCopy, ClipboardPaste, Link2, Unlink2 } from 'lucide-react'
import { KeyframeGraphPanelHeader } from './keyframe-graph-panel-header'
import {
  copyScalarEase,
  copyVectorEase,
  formatEaseSummary,
  pasteEaseToScalarKeyframes,
  pasteEaseToVectorKeyframes,
  type HandleLinkMode,
  type NormalizedEaseCurve,
} from '@/features/keyframes'
import { toast } from 'sonner'
import { cn } from '@/shared/ui/cn'
import { MotionBakeConfirmationDialog } from '@/shared/ui/motion-bake-confirmation-dialog'
import { ErrorBoundary } from '@/components/error-boundary'
import {
  DopesheetEditor,
  PropertyLinkPickWhipOverlay,
  buildBakeMotionPlan,
} from '@/features/timeline/deps/keyframe-editors'
import { usePropertyLinkPickWhip } from '@/features/timeline/hooks/use-property-link-pick-whip'
import { bakeMotionToKeyframes } from '../stores/actions/motion-modifier-actions'
import { updateKeyframes } from '../stores/actions/keyframe-actions'
import { resolveTransform, getSourceDimensions } from '@/features/timeline/deps/composition-runtime'
import { useKeyframesStore } from '../stores/keyframes-store'
import { useKeyframeSelectionStore } from '../stores/keyframe-selection-store'
import { useSessionStore } from '../stores/session-store'
import { useEditorStore } from '@/shared/state/editor'
import { perfMarkRender } from '@/shared/logging/perf-marks'
import {
  MIN_CONTENT_HEIGHT,
  RESIZE_HANDLE_HEIGHT,
  useKeyframeGraphPanelChrome,
} from './use-keyframe-graph-panel-chrome'
import { useKeyframeGraphPanelViewState } from './use-keyframe-graph-panel-view-state'
import { useKeyframeGraphPanelModel } from './use-keyframe-graph-panel-model'
import { useEditTimelineKeyframeGeometry } from './use-edit-timeline-keyframe-geometry'
import { useKeyframeGraphTextMotion } from './use-keyframe-graph-text-motion'
import { useVectorKeyframeEditing } from './use-vector-keyframe-editing'
import { useKeyframeDragCommands } from './use-keyframe-drag-commands'
import { useKeyframeScrubAdd } from './use-keyframe-scrub-add'
import { useKeyframePropertyValues } from './use-keyframe-property-values'
import { buildDopesheetEditorProps } from './build-dopesheet-editor-props'
import type {
  AnimatableProperty,
  DirectLinkableProperty,
  EasingConfig,
  EasingType,
} from '@/types/keyframe'
import { HOTKEY_OPTIONS } from '@/config/hotkeys'
import { useResolvedHotkeys } from '@/features/timeline/deps/settings'
import { getDirectPropertyLinks } from '@/types/keyframe'
import type { KeyframeEditorSurface } from './keyframe-graph-panel-model'

interface KeyframeGraphPanelProps {
  isOpen: boolean
  onToggle?: () => void
  onClose: () => void
  placement?: 'bottom' | 'top' | 'side'
  showCloseButton?: boolean
  splitView?: boolean
  isFocusMode?: boolean
  onFocusModeChange?: (isFocusMode: boolean) => void
  surface?: KeyframeEditorSurface
  initialVisibleGroupIds?: readonly string[]
  propertyColumnWidth?: number
  timelineScrollContainerRef?: RefObject<HTMLDivElement | null>
}

const EASING_OPTIONS: Array<{
  value: EasingType
  labelKey: string
  defaultLabel: string
}> = [
  {
    value: 'hold',
    labelKey: 'timeline.keyframeEditor.easing.hold',
    defaultLabel: 'Hold',
  },
  {
    value: 'linear',
    labelKey: 'timeline.keyframeEditor.easing.linear',
    defaultLabel: 'Linear',
  },
  {
    value: 'ease-in',
    labelKey: 'timeline.keyframeEditor.easing.easeIn',
    defaultLabel: 'Ease In',
  },
  {
    value: 'ease-in-out',
    labelKey: 'timeline.keyframeEditor.easing.easeInOut',
    defaultLabel: 'Ease In/Out',
  },
  {
    value: 'ease-out',
    labelKey: 'timeline.keyframeEditor.easing.easeOut',
    defaultLabel: 'Ease Out',
  },
]

export const KeyframeGraphPanel = memo(function KeyframeGraphPanel({
  isOpen,
  onClose,
  placement = 'bottom',
  showCloseButton = true,
  splitView = false,
  isFocusMode = false,
  onFocusModeChange,
  surface = 'default',
  initialVisibleGroupIds,
  propertyColumnWidth,
  timelineScrollContainerRef,
}: KeyframeGraphPanelProps) {
  perfMarkRender('KeyframeGraphPanel')
  const { t } = useTranslation()
  const easingOptions = useMemo(
    () =>
      EASING_OPTIONS.map((option) => ({
        value: option.value,
        label: t(option.labelKey, { defaultValue: option.defaultLabel }),
      })),
    [t],
  )
  const hotkeys = useResolvedHotkeys()
  const [expressionDockHeight, setExpressionDockHeight] = useState(0)
  const {
    containerRef,
    panelRef,
    containerWidth,
    clampedContentHeight,
    parentHeight,
    panelHeaderHeight,
    isResizing,
    handleResizeStart,
  } = useKeyframeGraphPanelChrome({
    isOpen,
    placement,
    surface,
    minContentHeightOverride:
      expressionDockHeight > 0 ? expressionDockHeight + MIN_CONTENT_HEIGHT : 0,
  })

  const valueScrubCreatedKeyframesRef = useRef(new Map<AnimatableProperty, string>())
  const promotedVectorDragIdsRef = useRef(new Map<string, string>())
  const keyframeEditorScrubbingRef = useRef(false)
  const [isPointerWithinEditor, setIsPointerWithinEditor] = useState(false)
  const [isFocusWithinEditor, setIsFocusWithinEditor] = useState(false)
  const [copiedEaseCurve, setCopiedEaseCurve] = useState<NormalizedEaseCurve | null>(null)
  const [handleLinkMode, setHandleLinkMode] = useState<HandleLinkMode>('locked')

  const _updateKeyframe = useKeyframesStore((s) => s._updateKeyframe)
  const _addKeyframe = useKeyframesStore((s) => s._addKeyframe)
  const _removeKeyframesForProperty = useKeyframesStore((s) => s._removeKeyframesForProperty)
  const setKeyframeEditorShortcutScopeActive = useEditorStore(
    (s) => s.setKeyframeEditorShortcutScopeActive,
  )

  const selectKeyframe = useKeyframeSelectionStore((s) => s.selectKeyframe)
  const selectKeyframes = useKeyframeSelectionStore((s) => s.selectKeyframes)
  const clearKeyframeSelection = useKeyframeSelectionStore((s) => s.clearSelection)
  const keyframeClipboard = useKeyframeSelectionStore((s) => s.clipboard)
  const isKeyframeClipboardCut = useKeyframeSelectionStore((s) => s.isCut)
  const copySelectedKeyframes = useKeyframeSelectionStore((s) => s.copySelectedKeyframes)
  const cutSelectedKeyframes = useKeyframeSelectionStore((s) => s.cutSelectedKeyframes)
  const clearKeyframeClipboard = useKeyframeSelectionStore((s) => s.clearClipboard)

  const {
    canvas,
    selectedProperty,
    setSelectedProperty,
    setEditorMode,
    vectorGraphMode,
    setVectorGraphMode,
    effectiveEditorMode,
  } = useKeyframeGraphPanelViewState({ surface, splitView })

  const {
    selectedItemForEditor,
    selectedItemKeyframes,
    allItemsById,
    maxItemEndFrame,
    allKeyframesByItemId,
    selectedKeyframes,
    currentFrame,
    allAvailableProperties,
    availableProperties,
    effectiveSelectedProperty,
    keyframesByProperty,
    trimmedKeyframeCount,
    handleTrimAnimation,
    selectedKeyframeIds,
    selectedEditorKeyframes,
    selectedEditorEasing,
    relativeFrame,
    transitionBlockedRanges,
    vectorBaseTransform,
    vectorResolvedTransform,
    positionDimensionsSeparated,
    vectorControlRows,
    scaleAxesConstrained,
    getNextVectorAxisValue,
    proceduralPreview,
    canBakeProceduralMotion,
  } = useKeyframeGraphPanelModel({
    surface,
    canvas,
    selectedProperty,
    t,
    keyframeEditorScrubbingRef,
  })

  const {
    drag: propertyLinkDrag,
    begin: beginPropertyLinkDrag,
    remove: removePropertyLink,
  } = usePropertyLinkPickWhip()
  const propertyLinkSourceLabels = useMemo(
    () =>
      Object.fromEntries(
        getDirectPropertyLinks(selectedItemKeyframes ?? undefined).map((link) => {
          const source = allItemsById[link.sourceItemId]
          const sourceLabel = source?.label || source?.type || link.sourceItemId
          return [link.targetProperty, `${sourceLabel} -> ${link.sourceProperty}`]
        }),
      ) as Partial<Record<DirectLinkableProperty, string>>,
    [allItemsById, selectedItemKeyframes],
  )
  const handlePropertyLinkPointerDown = useCallback(
    (event: ReactPointerEvent<HTMLButtonElement>, property: DirectLinkableProperty) => {
      if (!selectedItemForEditor) return
      beginPropertyLinkDrag(event, selectedItemForEditor.id, property)
    },
    [beginPropertyLinkDrag, selectedItemForEditor],
  )
  const handleRemovePropertyLink = useCallback(
    (property: DirectLinkableProperty) => {
      if (!selectedItemForEditor) return
      removePropertyLink(selectedItemForEditor.id, property)
    },
    [removePropertyLink, selectedItemForEditor],
  )

  useEffect(() => {
    if (!isOpen) {
      setIsPointerWithinEditor(false)
      setIsFocusWithinEditor(false)
      setKeyframeEditorShortcutScopeActive(false)
      return
    }

    setKeyframeEditorShortcutScopeActive(isPointerWithinEditor || isFocusWithinEditor)
  }, [isFocusWithinEditor, isOpen, isPointerWithinEditor, setKeyframeEditorShortcutScopeActive])

  useEffect(
    () => () => {
      setKeyframeEditorShortcutScopeActive(false)
    },
    [setKeyframeEditorShortcutScopeActive],
  )

  const {
    editTimelineViewportWidth,
    editTimelineFps,
    editTimelineScrollLeft,
    editTimelinePixelsPerSecond,
    editTimelineFrameViewport,
    editTimelineGlobalFrameToPixels,
    getEditTimelineLivePixelsPerSecond,
    handleEditTimelineEdgeScroll,
  } = useEditTimelineKeyframeGeometry({
    timelineScrollContainerRef,
    surface,
    isOpen,
    maxItemEndFrame,
    selectedItemForEditor,
  })

  const {
    editTextMotionBands,
    handleTextMotionDurationDragStart,
    handleTextMotionDurationCommit,
    handleTextMotionDurationCancel,
    handleTextMotionOffsetDragStart,
    handleTextMotionOffsetCommit,
    handleTextMotionOffsetCancel,
    handleTextMotionBandClick,
  } = useKeyframeGraphTextMotion({ selectedItemForEditor, surface })

  const [bakeDialogOpen, setBakeDialogOpen] = useState(false)

  const handleBakeProceduralMotion = useCallback(() => {
    if (!selectedItemForEditor) return
    const plan = buildBakeMotionPlan({
      items: [selectedItemForEditor],
      keyframesByItemId: useKeyframesStore.getState().keyframesByItemId,
      fps: canvas.fps,
      frameWidth: canvas.width,
      frameHeight: canvas.height,
      resolveBase: (item) => resolveTransform(item, canvas, getSourceDimensions(item)),
    })
    if (plan.length === 0) return
    const baked = bakeMotionToKeyframes(plan)
    setBakeDialogOpen(false)
    toast.success(t('timeline.keyframeEditor.motionBaked', { count: baked }))
  }, [selectedItemForEditor, canvas, t])

  const {
    isVectorFrameBlocked,
    promoteVectorProperty,
    ensureVectorKeyframeForLiveEdit,
    applyVectorKeyframeUpdates,
    handleVectorValueCommit,
    compoundPropertyRows,
    hiddenVectorPropertyRows,
    compoundSecondaryProperties,
    dimensionSeparationByProperty,
    classicAxisConstraints,
    activeVectorRow,
    vectorSpeedGraphContent,
  } = useVectorKeyframeEditing({
    selectedItemForEditor,
    selectedItemKeyframes,
    keyframesByProperty,
    vectorBaseTransform,
    relativeFrame,
    transitionBlockedRanges,
    canvas,
    t,
    surface,
    vectorControlRows,
    effectiveSelectedProperty,
    selectedKeyframeIds,
    positionDimensionsSeparated,
    scaleAxesConstrained,
    getNextVectorAxisValue,
    promotedVectorDragIdsRef,
    selectKeyframe,
    selectKeyframes,
    clearKeyframeSelection,
    vectorGraphMode,
    setVectorGraphMode,
  })

  const {
    handleDragStart,
    handleDragEnd,
    handleDragCancel,
    handleKeyframeMove,
    handleKeyframesMove,
    handleBezierHandleMove,
    handleSegmentEasingChange,
    handleSelectionChange,
    handlePropertyChange,
    handleCopyKeyframes,
    handleCutKeyframes,
    handleSelectedKeyframeEasingChange,
    handlePasteKeyframes,
    handleRemoveKeyframes,
    handleNavigateToKeyframe,
  } = useKeyframeDragCommands({
    selectedItemForEditor,
    selectedItemKeyframes,
    selectedEditorKeyframes,
    keyframesByProperty,
    allAvailableProperties,
    availableProperties,
    transitionBlockedRanges,
    vectorBaseTransform,
    relativeFrame,
    canvas,
    allItemsById,
    allKeyframesByItemId,
    keyframeClipboard,
    isKeyframeClipboardCut,
    t,
    _updateKeyframe,
    ensureVectorKeyframeForLiveEdit,
    applyVectorKeyframeUpdates,
    selectKeyframe,
    selectKeyframes,
    clearKeyframeSelection,
    copySelectedKeyframes,
    cutSelectedKeyframes,
    clearKeyframeClipboard,
    setSelectedProperty,
    promotedVectorDragIdsRef,
    valueScrubCreatedKeyframesRef,
  })

  useHotkeys(
    hotkeys.KEYFRAME_EDITOR_GRAPH,
    (event) => {
      event.preventDefault()
      setEditorMode('graph')
    },
    {
      ...HOTKEY_OPTIONS,
      enabled: isOpen && (isPointerWithinEditor || isFocusWithinEditor),
    },
    [isFocusWithinEditor, isOpen, isPointerWithinEditor],
  )

  useHotkeys(
    hotkeys.KEYFRAME_EDITOR_DOPESHEET,
    (event) => {
      event.preventDefault()
      setEditorMode('dopesheet')
    },
    {
      ...HOTKEY_OPTIONS,
      enabled: isOpen && (isPointerWithinEditor || isFocusWithinEditor),
    },
    [isFocusWithinEditor, isOpen, isPointerWithinEditor],
  )

  useHotkeys(
    hotkeys.KEYFRAME_EDITOR_SPLIT,
    (event) => {
      event.preventDefault()
      setEditorMode('split')
    },
    {
      ...HOTKEY_OPTIONS,
      enabled: isOpen && splitView && (isPointerWithinEditor || isFocusWithinEditor),
    },
    [isFocusWithinEditor, isOpen, isPointerWithinEditor, splitView],
  )

  useHotkeys(
    hotkeys.COPY,
    (event) => {
      event.preventDefault()
      handleCopyKeyframes()
    },
    {
      ...HOTKEY_OPTIONS,
      enabled: isOpen && selectedEditorKeyframes.length > 0,
    },
    [handleCopyKeyframes, isOpen, selectedEditorKeyframes.length],
  )

  useHotkeys(
    hotkeys.CUT,
    (event) => {
      event.preventDefault()
      handleCutKeyframes()
    },
    {
      ...HOTKEY_OPTIONS,
      enabled: isOpen && selectedEditorKeyframes.length > 0,
    },
    [handleCutKeyframes, isOpen, selectedEditorKeyframes.length],
  )

  useHotkeys(
    hotkeys.PASTE,
    (event) => {
      event.preventDefault()
      handlePasteKeyframes()
    },
    {
      ...HOTKEY_OPTIONS,
      enabled: isOpen && !!selectedItemForEditor && !!keyframeClipboard,
    },
    [handlePasteKeyframes, isOpen, keyframeClipboard, selectedItemForEditor],
  )

  useHotkeys(
    hotkeys.EASY_EASE_KEYFRAMES,
    (event) => {
      event.preventDefault()
      handleSelectedKeyframeEasingChange('ease-in-out')
    },
    {
      ...HOTKEY_OPTIONS,
      enabled: isOpen && selectedEditorKeyframes.length > 0,
    },
    [handleSelectedKeyframeEasingChange, isOpen, selectedEditorKeyframes.length],
  )

  const {
    handleScrub,
    handleSkim,
    handleScrubStart,
    handleScrubEnd,
    handleAddKeyframe,
    handleDuplicateKeyframes,
  } = useKeyframeScrubAdd({
    selectedItemForEditor,
    selectedItemKeyframes,
    keyframesByProperty,
    vectorBaseTransform,
    canvas,
    allItemsById,
    allKeyframesByItemId,
    t,
    isVectorFrameBlocked,
    promoteVectorProperty,
    selectKeyframes,
    keyframeEditorScrubbingRef,
  })

  const {
    propertyValues,
    handleSetPropertyExpression,
    handleRemovePropertyExpression,
    handlePropertyValueCommit,
    handlePropertyValuePreview,
    handleResetPropertiesToDefault,
  } = useKeyframePropertyValues({
    selectedItemForEditor,
    selectedItemKeyframes,
    selectedEditorKeyframes,
    keyframesByProperty,
    availableProperties,
    vectorControlRows,
    vectorResolvedTransform,
    vectorBaseTransform,
    relativeFrame,
    canvas,
    surface,
    selectedKeyframes,
    isVectorFrameBlocked,
    ensureVectorKeyframeForLiveEdit,
    getNextVectorAxisValue,
    handleVectorValueCommit,
    selectKeyframe,
    selectKeyframes,
    _updateKeyframe,
    _addKeyframe,
    _removeKeyframesForProperty,
    valueScrubCreatedKeyframesRef,
  })

  const handleCopyEaseCurve = useCallback(() => {
    if (activeVectorRow && vectorGraphMode === 'speed') {
      const targetId =
        [...selectedKeyframeIds].find((id) =>
          activeVectorRow.keyframes.some((kf) => kf.id === id),
        ) ??
        activeVectorRow.currentKeyframeId ??
        activeVectorRow.keyframes[0]?.id
      if (targetId) {
        const curve = copyVectorEase(activeVectorRow.keyframes, targetId, canvas.fps, handleLinkMode)
        if (curve) {
          setCopiedEaseCurve(curve)
          toast.success(
            t('shapes.graph.easeCopied', {
              defaultValue: 'Ease curve copied: {{summary}}',
              summary: formatEaseSummary(curve),
            }),
          )
          return
        }
      }
    }
    const primary = selectedEditorKeyframes[0]
    if (!primary) return
    const curve = copyScalarEase(primary.keyframe, handleLinkMode)
    setCopiedEaseCurve(curve)
    toast.success(
      t('shapes.graph.easeCopied', {
        defaultValue: 'Ease curve copied: {{summary}}',
        summary: formatEaseSummary(curve),
      }),
    )
  }, [
    activeVectorRow,
    canvas.fps,
    handleLinkMode,
    selectedEditorKeyframes,
    selectedKeyframeIds,
    t,
    vectorGraphMode,
  ])

  const handlePasteEaseCurve = useCallback(() => {
    if (!copiedEaseCurve || !selectedItemForEditor) return
    if (activeVectorRow && vectorGraphMode === 'speed') {
      const targetIds = new Set(
        selectedKeyframeIds.size > 0
          ? [...selectedKeyframeIds]
          : activeVectorRow.currentKeyframeId
            ? [activeVectorRow.currentKeyframeId]
            : [],
      )
      const updates = pasteEaseToVectorKeyframes(
        activeVectorRow.keyframes,
        targetIds,
        copiedEaseCurve,
        canvas.fps,
      )
      if (updates.length > 0) {
        useSessionStore.getState().beginTransaction()
        try {
          for (const update of updates) {
            applyVectorKeyframeUpdates(
              {
                itemId: selectedItemForEditor.id,
                property: activeVectorRow.proxyProperty,
                keyframeId: update.keyframeId,
              },
              { temporalEase: update.temporalEase },
              true,
            )
          }
          useSessionStore.getState().commitTransaction({
            type: 'PASTE_EASE_CURVE',
            payload: { itemId: selectedItemForEditor.id, count: updates.length },
          })
        } catch (err) {
          useSessionStore.getState().rollbackTransaction()
          throw err
        }
        toast.success(
          t('shapes.graph.easePasted', {
            defaultValue: 'Ease curve pasted to {{count}} keyframe(s)',
            count: updates.length,
          }),
        )
      }
      return
    }
    if (selectedEditorKeyframes.length === 0) return
    const scalarBatch: Array<{
      itemId: string
      property: AnimatableProperty
      keyframeId: string
      updates: { easing: EasingType; easingConfig?: EasingConfig }
    }> = []
    for (const [prop, kfs] of Object.entries(keyframesByProperty)) {
      if (!kfs?.length) continue
      const updates = pasteEaseToScalarKeyframes(kfs, selectedKeyframeIds, copiedEaseCurve)
      for (const update of updates) {
        scalarBatch.push({
          itemId: selectedItemForEditor.id,
          property: prop as AnimatableProperty,
          keyframeId: update.keyframeId,
          updates: {
            easing: update.easing,
            easingConfig: update.easingConfig,
          },
        })
      }
    }
    if (scalarBatch.length > 0) {
      updateKeyframes(scalarBatch)
      toast.success(
        t('shapes.graph.easePasted', {
          defaultValue: 'Ease curve pasted to {{count}} keyframe(s)',
          count: scalarBatch.length,
        }),
      )
    }
  }, [
    activeVectorRow,
    applyVectorKeyframeUpdates,
    canvas.fps,
    copiedEaseCurve,
    keyframesByProperty,
    selectedEditorKeyframes.length,
    selectedItemForEditor,
    selectedKeyframeIds,
    t,
    vectorGraphMode,
  ])

  const isSidePlacement = placement === 'side'

  const sideContentHeight = Math.max(
    MIN_CONTENT_HEIGHT,
    parentHeight > 0 ? parentHeight - panelHeaderHeight : MIN_CONTENT_HEIGHT,
  )
  const resolvedContentHeight = isSidePlacement ? sideContentHeight : clampedContentHeight

  const panelHeight = isOpen
    ? panelHeaderHeight + RESIZE_HANDLE_HEIGHT + clampedContentHeight
    : panelHeaderHeight

  if (!isOpen) {
    return null
  }

  const resizeHandle = (
    <div
      data-resize-handle
      className={cn(
        'h-1.5 cursor-ns-resize flex items-center justify-center',
        'bg-secondary/30 hover:bg-primary/30 transition-colors',
        isResizing && 'bg-primary/50',
      )}
      onMouseDown={handleResizeStart}
    >
      <div className="w-8 h-0.5 rounded-full bg-muted-foreground/30" />
    </div>
  )

  const dopesheetEditorProps =
    selectedItemForEditor && containerWidth > 0
      ? buildDopesheetEditorProps({
          surface,
          selectedItemForEditor,
          containerWidth,
          resolvedContentHeight,
          maxItemEndFrame,
          canvas,
          currentFrame,
          relativeFrame,
          effectiveEditorMode,
          effectiveSelectedProperty,
          keyframesByProperty,
          selectedItemKeyframes,
          propertyValues,
          selectedKeyframeIds,
          selectedEditorKeyframes,
          selectedEditorEasing,
          easingOptions,
          trimmedKeyframeCount,
          transitionBlockedRanges,
          proceduralPreview,
          canBakeProceduralMotion,
          propertyLinkSourceLabels,
          handlePropertyLinkPointerDown,
          handleRemovePropertyLink,
          handleSetPropertyExpression,
          handleRemovePropertyExpression,
          onExpressionDockHeightChange: setExpressionDockHeight,
          hiddenVectorPropertyRows,
          compoundPropertyRows,
          compoundSecondaryProperties,
          dimensionSeparationByProperty,
          classicAxisConstraints,
          activeVectorRow,
          vectorGraphMode,
          setVectorGraphMode,
          vectorSpeedGraphContent,
          editTextMotionBands,
          handleTextMotionDurationDragStart,
          handleTextMotionDurationCommit,
          handleTextMotionDurationCancel,
          handleTextMotionOffsetDragStart,
          handleTextMotionOffsetCommit,
          handleTextMotionOffsetCancel,
          handleTextMotionBandClick,
          editTimelineFps,
          editTimelineFrameViewport,
          editTimelineGlobalFrameToPixels,
          editTimelineScrollLeft,
          editTimelinePixelsPerSecond,
          editTimelineViewportWidth,
          getEditTimelineLivePixelsPerSecond,
          handleEditTimelineEdgeScroll,
          timelineScrollContainerRef,
          handleTrimAnimation,
          handleKeyframeMove,
          handleKeyframesMove,
          handleBezierHandleMove,
          handleSegmentEasingChange,
          handleSelectionChange,
          handlePropertyChange,
          setSelectedProperty,
          handleScrub,
          handleSkim,
          handleScrubStart,
          handleScrubEnd,
          handleDragStart,
          handleDragEnd,
          handleDragCancel,
          handleAddKeyframe,
          handleDuplicateKeyframes,
          handlePropertyValueCommit,
          handlePropertyValuePreview,
          handleResetPropertiesToDefault,
          handleRemoveKeyframes,
          handleCopyKeyframes,
          handleCutKeyframes,
          handlePasteKeyframes,
          handleSelectedKeyframeEasingChange,
          handleNavigateToKeyframe,
          keyframeClipboard,
          isKeyframeClipboardCut,
          setBakeDialogOpen,
          splitView,
          initialVisibleGroupIds,
          propertyColumnWidth,
          isPointerWithinEditor,
          isFocusWithinEditor,
          hotkeys,
        })
      : null
  return (
    <div
      ref={panelRef}
      data-pick-whip-scroll-area
      tabIndex={-1}
      onPointerEnter={(event) => {
        setIsPointerWithinEditor(true)
        const target = event.currentTarget
        if (!target.contains(document.activeElement)) {
          target.focus({ preventScroll: true })
        }
      }}
      onPointerLeave={() => setIsPointerWithinEditor(false)}
      onFocusCapture={() => setIsFocusWithinEditor(true)}
      onBlurCapture={(event) => {
        const nextFocused = event.relatedTarget as Node | null
        if (event.currentTarget.contains(nextFocused)) {
          return
        }
        setIsFocusWithinEditor(false)
      }}
      onKeyDown={(event) => {
        if (event.key === 'Delete' || event.key === 'Backspace') {
          if (selectedEditorKeyframes.length > 0) {
            event.preventDefault()
            event.stopPropagation()
            handleRemoveKeyframes(selectedEditorKeyframes.map(({ ref }) => ref))
          }
        }
      }}
      className={cn(
        'flex-shrink-0 bg-background overflow-hidden outline-none',
        isSidePlacement
          ? 'flex h-full min-h-0 flex-col border-0'
          : placement === 'top'
            ? 'border-b border-border'
            : 'border-t border-border',
        isOpen ? 'opacity-100' : 'opacity-90',
        !isSidePlacement && !isResizing && 'transition-opacity duration-200',
      )}
      style={isSidePlacement ? undefined : { height: panelHeight }}
    >
      {placement === 'bottom' && resizeHandle}

      <KeyframeGraphPanelHeader
        surface={surface}
        selectedItemForEditor={selectedItemForEditor}
        effectiveEditorMode={effectiveEditorMode}
        splitView={splitView}
        setEditorMode={setEditorMode}
        isFocusMode={isFocusMode}
        onFocusModeChange={onFocusModeChange}
        showCloseButton={showCloseButton}
        onClose={onClose}
      />

      {isOpen && effectiveEditorMode !== 'dopesheet' && selectedItemForEditor && (
        <div
          data-testid="graph-parity-toolbar"
          className="flex h-7 items-center justify-between border-b border-border/60 bg-background/70 px-2 text-[10px]"
        >
          <div className="flex items-center gap-1" role="group" aria-label={t('shapes.graph.graphMode', { defaultValue: 'Graph mode' })}>
            <button
              type="button"
              data-testid="graph-mode-value"
              aria-pressed={vectorGraphMode === 'value'}
              className={cn(
                'rounded px-1.5 py-0.5 text-[10px] transition-colors',
                vectorGraphMode === 'value'
                  ? 'bg-secondary text-foreground font-medium'
                  : 'text-muted-foreground hover:text-foreground',
              )}
              onClick={() => setVectorGraphMode('value')}
            >
              {t('shapes.graph.valueGraph', { defaultValue: 'Value Graph' })}
            </button>
            <button
              type="button"
              data-testid="graph-mode-speed"
              aria-pressed={vectorGraphMode === 'speed'}
              disabled={!activeVectorRow}
              className={cn(
                'rounded px-1.5 py-0.5 text-[10px] transition-colors disabled:opacity-40',
                vectorGraphMode === 'speed'
                  ? 'bg-secondary text-foreground font-medium'
                  : 'text-muted-foreground hover:text-foreground',
              )}
              onClick={() => setVectorGraphMode('speed')}
            >
              {t('shapes.graph.speedGraph', { defaultValue: 'Speed Graph' })}
            </button>
          </div>

          <div className="flex items-center gap-1">
            <button
              type="button"
              data-testid="graph-handle-link-toggle"
              aria-pressed={handleLinkMode === 'broken'}
              className={cn(
                'flex h-5 items-center gap-1 rounded border border-border/60 px-1.5 text-[10px] transition-colors',
                handleLinkMode === 'broken'
                  ? 'border-amber-500/50 bg-amber-500/15 text-amber-300'
                  : 'text-muted-foreground hover:bg-muted hover:text-foreground',
              )}
              onClick={() => setHandleLinkMode((prev) => (prev === 'locked' ? 'broken' : 'locked'))}
            >
              {handleLinkMode === 'locked' ? (
                <Link2 className="h-3 w-3" />
              ) : (
                <Unlink2 className="h-3 w-3" />
              )}
              <span>
                {handleLinkMode === 'locked'
                  ? t('shapes.graph.handlesLocked', { defaultValue: 'Locked' })
                  : t('shapes.graph.handlesBroken', { defaultValue: 'Broken' })}
              </span>
            </button>
            <button
              type="button"
              data-testid="graph-copy-ease-btn"
              disabled={selectedEditorKeyframes.length === 0 && !activeVectorRow}
              className="flex h-5 items-center gap-1 rounded border border-border/60 px-1.5 text-[10px] text-muted-foreground hover:bg-muted hover:text-foreground disabled:opacity-40"
              onClick={handleCopyEaseCurve}
            >
              <ClipboardCopy className="h-3 w-3" />
              <span>{t('shapes.graph.copyEase', { defaultValue: 'Copy Ease' })}</span>
            </button>
            <button
              type="button"
              data-testid="graph-paste-ease-btn"
              disabled={!copiedEaseCurve || (selectedEditorKeyframes.length === 0 && !activeVectorRow)}
              className="flex h-5 items-center gap-1 rounded border border-border/60 px-1.5 text-[10px] text-muted-foreground hover:bg-muted hover:text-foreground disabled:opacity-40"
              onClick={handlePasteEaseCurve}
            >
              <ClipboardPaste className="h-3 w-3" />
              <span>{t('shapes.graph.pasteEase', { defaultValue: 'Paste Ease' })}</span>
            </button>
          </div>
        </div>
      )}

      {/* Keyframe editor content */}
      {isOpen && (
        <div
          ref={containerRef}
          className={cn('min-h-0', surface === 'edit' ? 'p-0' : 'p-2', isSidePlacement && 'flex-1')}
          style={isSidePlacement ? undefined : { height: clampedContentHeight }}
        >
          {dopesheetEditorProps ? (
            <>
              <ErrorBoundary level="component">
                <DopesheetEditor {...dopesheetEditorProps} />
              </ErrorBoundary>
            </>
          ) : (
            <div className="flex items-center justify-center h-full text-muted-foreground text-sm">
              {selectedItemForEditor
                ? t('common.loading')
                : t('timeline.keyframeEditor.selectItem')}
            </div>
          )}
        </div>
      )}

      {placement === 'top' && resizeHandle}
      {propertyLinkDrag ? <PropertyLinkPickWhipOverlay drag={propertyLinkDrag} /> : null}
      <MotionBakeConfirmationDialog
        open={bakeDialogOpen}
        onOpenChange={setBakeDialogOpen}
        onConfirm={handleBakeProceduralMotion}
      />
    </div>
  )
})
