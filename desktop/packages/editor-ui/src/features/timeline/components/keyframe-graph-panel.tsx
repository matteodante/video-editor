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
import { GraphEaseToolbar } from './graph-ease-toolbar'
import { KeyframeGraphPanelHeader } from './keyframe-graph-panel-header'
import {
  KeyframeKeyActions,
  KeyframeKeyMenu,
  type KeyframeKeyCommands,
} from './keyframe-key-actions'
import { clipOf } from './keyframe-owner'
import type { HandleLinkMode, NormalizedEaseCurve } from '@/features/keyframes'
import { toast } from 'sonner'
import { cn } from '@/shared/ui/cn'
import { isTextField } from '@/shared/utils/text-field'
import { MotionBakeConfirmationDialog } from '@/shared/ui/motion-bake-confirmation-dialog'
import { ErrorBoundary } from '@/components/error-boundary'
import {
  DopesheetEditor,
  PropertyLinkPickWhipOverlay,
  buildBakeMotionPlan,
} from '@/features/timeline/deps/keyframe-editors'
import { usePropertyLinkPickWhip } from '@/features/timeline/hooks/use-property-link-pick-whip'
import { removeKeyframes } from '../stores/actions/keyframe-actions'
import { bakeMotionToKeyframes } from '../stores/actions/motion-modifier-actions'
import { resolveTransform, getSourceDimensions } from '@/features/timeline/deps/composition-runtime'
import { useKeyframesStore } from '../stores/keyframes-store'
import { useKeyframeSelectionStore } from '../stores/keyframe-selection-store'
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
import type { AnimatableProperty, DirectLinkableProperty, EasingType } from '@/types/keyframe'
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
  const keyframeClipboard = useKeyframeSelectionStore((s) => s.pendingCut ?? s.clipboard)
  const isKeyframeClipboardCut = useKeyframeSelectionStore((s) => s.isCut)
  const copySelectedKeyframes = useKeyframeSelectionStore((s) => s.copySelectedKeyframes)
  const cutSelectedKeyframes = useKeyframeSelectionStore((s) => s.cutSelectedKeyframes)

  const {
    canvas,
    selectedProperty,
    setSelectedProperty,
    setEditorMode,
    vectorGraphMode,
    setVectorGraphMode,
    effectiveEditorMode,
  } = useKeyframeGraphPanelViewState({ surface, splitView })
  // The graph has its own time axis: in Edit it is the editor of the other workspaces.
  const editorSurface =
    surface === 'edit' && effectiveEditorMode === 'graph' ? 'default' : surface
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
    surface: editorSurface,
    minContentHeightOverride:
      expressionDockHeight > 0 ? expressionDockHeight + MIN_CONTENT_HEIGHT : 0,
  })

  const {
    owners,
    owner,
    actionRefs,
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
    evaluated,
    vectorBaseTransform,
    vectorResolvedTransform,
    positionDimensionsSeparated,
    vectorControlRows,
    scaleAxesConstrained,
    getNextVectorAxisValue,
    proceduralPreview,
    canBakeProceduralMotion,
  } = useKeyframeGraphPanelModel({
    surface: editorSurface,
    canvas,
    selectedProperty,
    t,
    keyframeEditorScrubbingRef,
  })

  const clip = clipOf(owner)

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
      if (!owner) return
      beginPropertyLinkDrag(event, owner.id, property)
    },
    [beginPropertyLinkDrag, owner],
  )
  const handleRemovePropertyLink = useCallback(
    (property: DirectLinkableProperty) => {
      if (!owner) return
      removePropertyLink(owner.id, property)
    },
    [removePropertyLink, owner],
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
    surface: editorSurface,
    isOpen,
    maxItemEndFrame,
    owner,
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
  } = useKeyframeGraphTextMotion({ clip, surface: editorSurface })

  const [bakeDialogOpen, setBakeDialogOpen] = useState(false)

  const handleBakeProceduralMotion = useCallback(() => {
    if (!clip) return
    const plan = buildBakeMotionPlan({
      items: [clip],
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
  }, [clip, canvas, t])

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
    owner,
    selectedItemKeyframes,
    keyframesByProperty,
    vectorBaseTransform,
    relativeFrame,
    transitionBlockedRanges,
    canvas,
    t,
    surface: editorSurface,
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
    handlePasteKeyframesAtOffset,
    handleRemoveKeyframes,
    handleNavigateToKeyframe,
  } = useKeyframeDragCommands({
    owners,
    owner,
    actionRefs,
    selectedItemKeyframes,
    selectedEditorKeyframes,
    keyframesByProperty,
    allAvailableProperties,
    transitionBlockedRanges,
    vectorBaseTransform,
    currentFrame,
    canvas,
    t,
    _updateKeyframe,
    ensureVectorKeyframeForLiveEdit,
    selectKeyframe,
    selectKeyframes,
    clearKeyframeSelection,
    copySelectedKeyframes,
    cutSelectedKeyframes,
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
      enabled: isOpen && !!owner && !!keyframeClipboard,
    },
    [handlePasteKeyframes, isOpen, keyframeClipboard, owner],
  )

  useHotkeys(
    hotkeys.EASY_EASE_KEYFRAMES,
    (event) => {
      event.preventDefault()
      handleSelectedKeyframeEasingChange('ease-in-out')
    },
    {
      ...HOTKEY_OPTIONS,
      enabled: isOpen && actionRefs.length > 0,
    },
    [actionRefs.length, handleSelectedKeyframeEasingChange, isOpen],
  )

  const {
    handleScrub,
    handleSkim,
    handleScrubStart,
    handleScrubEnd,
    handleAddKeyframe,
    handleDuplicateKeyframes,
  } = useKeyframeScrubAdd({
    owner,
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
    owner,
    selectedItemKeyframes,
    evaluated,
    selectedEditorKeyframes,
    keyframesByProperty,
    availableProperties,
    vectorControlRows,
    vectorResolvedTransform,
    vectorBaseTransform,
    relativeFrame,
    canvas,
    surface: editorSurface,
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

  const keyCommands: KeyframeKeyCommands = {
    refs: actionRefs,
    easingOptions,
    hasClipboard: Boolean(keyframeClipboard?.keyframes.length),
    isClipboardCut: isKeyframeClipboardCut,
    onEasingChange: handleSelectedKeyframeEasingChange,
    onCopy: handleCopyKeyframes,
    onCut: handleCutKeyframes,
    onPaste: handlePasteKeyframes,
  }

  const dopesheetEditorProps =
    owner && containerWidth > 0
      ? buildDopesheetEditorProps({
          surface: editorSurface,
          owner,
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
        // In a field these keys erase what is typed.
        if (isTextField(event.target)) return
        if (event.key === 'Delete' || event.key === 'Backspace') {
          if (actionRefs.length > 0) {
            event.preventDefault()
            event.stopPropagation()
            removeKeyframes(actionRefs)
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
        owner={owner}
        otherClipCount={Math.max(0, owners.length - 1)}
        effectiveEditorMode={effectiveEditorMode}
        splitView={splitView}
        setEditorMode={setEditorMode}
        isFocusMode={isFocusMode}
        onFocusModeChange={onFocusModeChange}
        showCloseButton={showCloseButton}
        onClose={onClose}
      >
        {editorSurface === 'edit' && owner && (
          <KeyframeKeyActions
            {...keyCommands}
            onCurveChange={handleSegmentEasingChange}
            onCurveDragStart={handleDragStart}
            onCurveDragEnd={handleDragEnd}
          />
        )}
      </KeyframeGraphPanelHeader>

      {effectiveEditorMode !== 'dopesheet' && owner && (
        <GraphEaseToolbar
          ownerId={owner.id}
          fps={canvas.fps}
          graphMode={vectorGraphMode}
          onGraphModeChange={setVectorGraphMode}
          handleLinkMode={handleLinkMode}
          onHandleLinkModeChange={setHandleLinkMode}
          copiedCurve={copiedEaseCurve}
          onCopyCurve={setCopiedEaseCurve}
          activeVectorRow={activeVectorRow}
          actionRefs={actionRefs}
          selectedEditorKeyframes={selectedEditorKeyframes}
          selectedKeyframeIds={selectedKeyframeIds}
          applyVectorKeyframeUpdates={applyVectorKeyframeUpdates}
        />
      )}

      {/* Keyframe editor content */}
      {isOpen && (
        <div
          ref={containerRef}
          className={cn(
            'min-h-0',
            editorSurface === 'edit' ? 'p-0' : 'p-2',
            isSidePlacement && 'flex-1',
          )}
          style={isSidePlacement ? undefined : { height: clampedContentHeight }}
        >
          {dopesheetEditorProps ? (
            <ErrorBoundary level="component">
              <KeyframeKeyMenu {...keyCommands} onPasteAtOffset={handlePasteKeyframesAtOffset}>
                <DopesheetEditor {...dopesheetEditorProps} />
              </KeyframeKeyMenu>
            </ErrorBoundary>
          ) : (
            <div className="flex items-center justify-center h-full text-muted-foreground text-sm">
              {owner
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
