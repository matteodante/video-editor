import type { ComponentProps, Dispatch, RefObject, SetStateAction } from 'react'
import { DopesheetEditor } from '@/features/timeline/deps/keyframe-editors'
import { getDirectPropertyLinks } from '@/types/keyframe'
import {
  supportsVectorTransform,
  type KeyframeEditorSurface,
  type VectorEditorRow,
} from './keyframe-graph-panel-model'
import type { KeyframeEditorMode } from './use-keyframe-graph-panel-view-state'
import type {
  AnimatableProperty,
  EasingType,
  ItemKeyframes,
  Keyframe,
  KeyframeClipboard,
  KeyframeRef,
} from '@/types/keyframe'
import type { CanvasSettings } from '@/types/transform'
import type { TimelineItem } from '@/types/timeline'

type DopesheetProps = ComponentProps<typeof DopesheetEditor>

const MOTION_INLINE_PROPERTY_GROUP_IDS = ['transform'] as const

interface EditorSurfaceProfile
  extends Pick<
    DopesheetProps,
    | 'clampViewportToContent'
    | 'viewportInteractionEnabled'
    | 'playheadClampToItemBounds'
    | 'scrubClampToItemBounds'
    | 'addKeyframeShortcutEnabled'
    | 'presentation'
    | 'inlinePropertyGroupIds'
  > {}

const SURFACE_PROFILES: Record<KeyframeEditorSurface, EditorSurfaceProfile> = {
  edit: {
    clampViewportToContent: false,
    viewportInteractionEnabled: false,
    playheadClampToItemBounds: false,
    scrubClampToItemBounds: false,
    addKeyframeShortcutEnabled: true,
    presentation: 'classic',
    inlinePropertyGroupIds: undefined,
  },
  default: {
    clampViewportToContent: true,
    viewportInteractionEnabled: true,
    playheadClampToItemBounds: true,
    scrubClampToItemBounds: true,
    addKeyframeShortcutEnabled: false,
    presentation: undefined,
    inlinePropertyGroupIds: undefined,
  },
  motion: {
    clampViewportToContent: true,
    viewportInteractionEnabled: true,
    playheadClampToItemBounds: true,
    scrubClampToItemBounds: true,
    addKeyframeShortcutEnabled: false,
    presentation: undefined,
    inlinePropertyGroupIds: MOTION_INLINE_PROPERTY_GROUP_IDS,
  },
}

export interface DopesheetEditorPropsInput {
  surface: KeyframeEditorSurface
  selectedItemForEditor: TimelineItem
  containerWidth: number
  resolvedContentHeight: number
  maxItemEndFrame: number
  canvas: CanvasSettings
  currentFrame: number
  relativeFrame: number

  effectiveEditorMode: KeyframeEditorMode
  effectiveSelectedProperty: AnimatableProperty | null
  keyframesByProperty: DopesheetProps['keyframesByProperty']
  selectedItemKeyframes: ItemKeyframes | null
  propertyValues: DopesheetProps['propertyValues']
  preExpressionPropertyValues: DopesheetProps['preExpressionPropertyValues']
  selectedKeyframeIds: DopesheetProps['selectedKeyframeIds']
  selectedEditorKeyframes: Array<{ ref: KeyframeRef; keyframe: Keyframe }>
  selectedEditorEasing: EasingType | undefined
  easingOptions: Array<{ value: EasingType; label: string }>
  trimmedKeyframeCount: number
  transitionBlockedRanges: DopesheetProps['transitionBlockedRanges']
  proceduralPreview: DopesheetProps['proceduralPreview']
  canBakeProceduralMotion: boolean

  propertyLinkSourceLabels: DopesheetProps['propertyLinkSourceLabels']
  handlePropertyLinkPointerDown: DopesheetProps['onPropertyLinkPointerDown']
  handleRemovePropertyLink: DopesheetProps['onRemovePropertyLink']
  resolveExpressionReference: DopesheetProps['resolveExpressionReference']
  handleSetPropertyExpression: DopesheetProps['onSetPropertyExpression']
  handleRemovePropertyExpression: DopesheetProps['onRemovePropertyExpression']

  hiddenVectorPropertyRows: DopesheetProps['hiddenPropertyRows']
  compoundPropertyRows: DopesheetProps['compoundPropertyRows']
  compoundSecondaryProperties: DopesheetProps['compoundSecondaryProperties']
  dimensionSeparationByProperty: DopesheetProps['dimensionSeparationByProperty']
  classicAxisConstraints: DopesheetProps['axisConstraintByProperty']
  activeVectorRow: VectorEditorRow | null
  vectorGraphMode: 'value' | 'speed'
  setVectorGraphMode: Dispatch<SetStateAction<'value' | 'speed'>>
  vectorSpeedGraphContent: DopesheetProps['speedGraphContent']

  editTextMotionBands: DopesheetProps['textMotionBands']
  handleTextMotionDurationDragStart: DopesheetProps['onTextMotionDurationDragStart']
  handleTextMotionDurationCommit: DopesheetProps['onTextMotionDurationCommit']
  handleTextMotionDurationCancel: DopesheetProps['onTextMotionDurationCancel']
  handleTextMotionOffsetDragStart: DopesheetProps['onTextMotionOffsetDragStart']
  handleTextMotionOffsetCommit: DopesheetProps['onTextMotionOffsetCommit']
  handleTextMotionOffsetCancel: DopesheetProps['onTextMotionOffsetCancel']
  handleTextMotionBandClick: DopesheetProps['onTextMotionBandClick']

  editTimelineFps: number
  editTimelineFrameViewport: DopesheetProps['frameViewport']
  editTimelineGlobalFrameToPixels: DopesheetProps['globalFrameToPixels']
  editTimelineScrollLeft: DopesheetProps['timelinePanBaseScrollLeft']
  editTimelinePixelsPerSecond: DopesheetProps['timelinePanBasePixelsPerSecond']
  editTimelineViewportWidth: DopesheetProps['linkedTimelineViewportWidth']
  getEditTimelineLivePixelsPerSecond: DopesheetProps['getTimelineLivePixelsPerSecond']
  handleEditTimelineEdgeScroll: DopesheetProps['onRulerEdgeScroll']
  timelineScrollContainerRef: RefObject<HTMLDivElement | null> | undefined

  handleTrimAnimation: DopesheetProps['onTrimAnimation']
  handleKeyframeMove: DopesheetProps['onKeyframeMove']
  handleKeyframesMove: DopesheetProps['onKeyframesMove']
  handleBezierHandleMove: DopesheetProps['onBezierHandleMove']
  handleSegmentEasingChange: DopesheetProps['onSegmentEasingChange']
  handleSelectionChange: DopesheetProps['onSelectionChange']
  handlePropertyChange: DopesheetProps['onPropertyChange']
  setSelectedProperty: Dispatch<SetStateAction<AnimatableProperty | null>>

  handleScrub: DopesheetProps['onScrub']
  handleSkim: DopesheetProps['onSkim']
  handleScrubStart: DopesheetProps['onScrubStart']
  handleScrubEnd: DopesheetProps['onScrubEnd']
  handleDragStart: DopesheetProps['onDragStart']
  handleDragEnd: DopesheetProps['onDragEnd']
  handleDragCancel: DopesheetProps['onDragCancel']
  handleAddKeyframe: DopesheetProps['onAddKeyframe']
  handleDuplicateKeyframes: DopesheetProps['onDuplicateKeyframes']
  handlePropertyValueCommit: DopesheetProps['onPropertyValueCommit']
  handlePropertyValuePreview: DopesheetProps['onPropertyValuePreview']
  handleResetPropertiesToDefault: DopesheetProps['onResetPropertiesToDefault']
  handleRemoveKeyframes: DopesheetProps['onRemoveKeyframes']
  handleCopyKeyframes: DopesheetProps['onCopyKeyframes']
  handleCutKeyframes: DopesheetProps['onCutKeyframes']
  handlePasteKeyframes: DopesheetProps['onPasteKeyframes']
  handleSelectedKeyframeEasingChange: DopesheetProps['onInterpolationChange']
  handleNavigateToKeyframe: DopesheetProps['onNavigateToKeyframe']

  keyframeClipboard: KeyframeClipboard | null
  isKeyframeClipboardCut: boolean
  setBakeDialogOpen: Dispatch<SetStateAction<boolean>>

  splitView: boolean
  initialVisibleGroupIds: readonly string[] | undefined
  propertyColumnWidth: number | undefined
  isPointerWithinEditor: boolean
  isFocusWithinEditor: boolean
  hotkeys: {
    EDIT_KEYFRAME_ADD: string
    KEYFRAME_PREVIOUS: string
    KEYFRAME_NEXT: string
    KEYFRAME_TOGGLE_AUTO: string
    KEYFRAME_FIT: string
  }
}

function buildLinkedTimelineProps({
  surface,
  editTimelineGlobalFrameToPixels,
  timelineScrollContainerRef,
  editTimelineScrollLeft,
  editTimelinePixelsPerSecond,
  editTimelineViewportWidth,
  getEditTimelineLivePixelsPerSecond,
  handleEditTimelineEdgeScroll,
}: Pick<
  DopesheetEditorPropsInput,
  | 'surface'
  | 'editTimelineGlobalFrameToPixels'
  | 'timelineScrollContainerRef'
  | 'editTimelineScrollLeft'
  | 'editTimelinePixelsPerSecond'
  | 'editTimelineViewportWidth'
  | 'getEditTimelineLivePixelsPerSecond'
  | 'handleEditTimelineEdgeScroll'
>): Pick<
  DopesheetProps,
  | 'globalFrameToPixels'
  | 'timelineScrollContainerRef'
  | 'timelinePanBaseScrollLeft'
  | 'timelinePanBasePixelsPerSecond'
  | 'linkedTimelineViewportWidth'
  | 'getTimelineLivePixelsPerSecond'
  | 'onRulerEdgeScroll'
> {
  if (surface !== 'edit') return {}

  return {
    globalFrameToPixels: editTimelineGlobalFrameToPixels,
    timelineScrollContainerRef,
    timelinePanBaseScrollLeft: editTimelineScrollLeft,
    timelinePanBasePixelsPerSecond: editTimelinePixelsPerSecond,
    linkedTimelineViewportWidth: editTimelineViewportWidth,
    getTimelineLivePixelsPerSecond: getEditTimelineLivePixelsPerSecond,
    onRulerEdgeScroll: handleEditTimelineEdgeScroll,
  }
}

function buildDockedSheetProps({
  surface,
  currentFrame,
  selectedItemForEditor,
  maxItemEndFrame,
  editTimelineFps,
  handleTrimAnimation,
  handleSkim,
}: Pick<
  DopesheetEditorPropsInput,
  | 'surface'
  | 'currentFrame'
  | 'selectedItemForEditor'
  | 'maxItemEndFrame'
  | 'editTimelineFps'
  | 'handleTrimAnimation'
  | 'handleSkim'
>): Pick<
  DopesheetProps,
  'playheadFrame' | 'affectedFrameRange' | 'onTrimAnimation' | 'scrubFrameBounds' | 'onSkim'
> {
  if (surface !== 'edit') return {}

  const itemFrom = selectedItemForEditor.from
  const totalFrames = selectedItemForEditor.durationInFrames

  return {
    playheadFrame: currentFrame - itemFrom,
    affectedFrameRange: { fromFrame: 0, toFrame: totalFrames },
    onTrimAnimation: handleTrimAnimation,
    scrubFrameBounds: {
      minFrame: -itemFrom,
      maxFrame: Math.floor(Math.max(maxItemEndFrame / editTimelineFps, 10) * editTimelineFps) -
        itemFrom,
    },
    onSkim: handleSkim,
  }
}

function buildShortcutProps({
  surface,
  splitView,
  hotkeys,
  isPointerWithinEditor,
  isFocusWithinEditor,
}: Pick<
  DopesheetEditorPropsInput,
  'surface' | 'splitView' | 'hotkeys' | 'isPointerWithinEditor' | 'isFocusWithinEditor'
>): Pick<DopesheetProps, 'shortcuts' | 'spacious' | 'shortcutsEnabled'> {
  return {
    shortcuts: {
      addKeyframe: surface === 'edit' ? hotkeys.EDIT_KEYFRAME_ADD : '',
      previousKeyframe: hotkeys.KEYFRAME_PREVIOUS,
      nextKeyframe: hotkeys.KEYFRAME_NEXT,
      toggleAutoKey: hotkeys.KEYFRAME_TOGGLE_AUTO,
      fitKeyframes: hotkeys.KEYFRAME_FIT,
    },
    spacious: splitView || surface === 'motion',
    shortcutsEnabled: isPointerWithinEditor || isFocusWithinEditor,
  }
}

function buildPropertyExpressions(
  itemKeyframes: ItemKeyframes | null,
): DopesheetProps['propertyExpressions'] {
  return itemKeyframes?.expressions?.filter((expression) => expression.type === 'expression')
}

function buildHiddenPropertyRows(
  item: TimelineItem,
  rows: DopesheetProps['hiddenPropertyRows'],
): DopesheetProps['hiddenPropertyRows'] {
  return supportsVectorTransform(item) ? rows : undefined
}

export function buildDopesheetEditorProps({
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
  preExpressionPropertyValues,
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
  resolveExpressionReference,
  handleSetPropertyExpression,
  handleRemovePropertyExpression,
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
}: DopesheetEditorPropsInput): DopesheetProps {
  const itemFrom = selectedItemForEditor.from
  const totalFrames = selectedItemForEditor.durationInFrames
  const editorInset = surface === 'edit' ? 0 : 16
  const editorWidth = Math.max(0, containerWidth - editorInset)
  const editorHeight = Math.max(0, resolvedContentHeight - editorInset)
  const profile = SURFACE_PROFILES[surface]

  return {
    ...profile,
    ...buildLinkedTimelineProps({
      surface,
      editTimelineGlobalFrameToPixels,
      timelineScrollContainerRef,
      editTimelineScrollLeft,
      editTimelinePixelsPerSecond,
      editTimelineViewportWidth,
      getEditTimelineLivePixelsPerSecond,
      handleEditTimelineEdgeScroll,
    }),
    ...buildDockedSheetProps({
      surface,
      currentFrame,
      selectedItemForEditor,
      maxItemEndFrame,
      editTimelineFps,
      handleTrimAnimation,
      handleSkim,
    }),
    ...buildShortcutProps({
      surface,
      splitView,
      hotkeys,
      isPointerWithinEditor,
      isFocusWithinEditor,
    }),

    itemId: selectedItemForEditor.id,
    motionModifiers: selectedItemForEditor.motionModifiers,
    textMotionBands: editTextMotionBands,
    onTextMotionDurationDragStart: handleTextMotionDurationDragStart,
    onTextMotionDurationCommit: handleTextMotionDurationCommit,
    onTextMotionDurationCancel: handleTextMotionDurationCancel,
    onTextMotionOffsetDragStart: handleTextMotionOffsetDragStart,
    onTextMotionOffsetCommit: handleTextMotionOffsetCommit,
    onTextMotionOffsetCancel: handleTextMotionOffsetCancel,
    onTextMotionBandClick: handleTextMotionBandClick,
    hasProceduralMotion: canBakeProceduralMotion,
    frameViewport: editTimelineFrameViewport,
    keyframesByProperty,
    propertyValues,
    preExpressionPropertyValues,
    propertyLinks: getDirectPropertyLinks(selectedItemKeyframes ?? undefined),
    propertyExpressions: buildPropertyExpressions(selectedItemKeyframes),
    propertyLinkSourceLabels,
    onPropertyLinkPointerDown: handlePropertyLinkPointerDown,
    onRemovePropertyLink: handleRemovePropertyLink,
    resolveExpressionReference,
    onSetPropertyExpression: handleSetPropertyExpression,
    onRemovePropertyExpression: handleRemovePropertyExpression,
    hiddenPropertyRows: buildHiddenPropertyRows(
      selectedItemForEditor,
      hiddenVectorPropertyRows,
    ),
    compoundPropertyRows,
    compoundSecondaryProperties,
    dimensionSeparationByProperty,
    axisConstraintByProperty: surface === 'edit' ? classicAxisConstraints : undefined,
    selectedProperty: effectiveSelectedProperty,
    selectedKeyframeIds,
    currentFrame: relativeFrame,
    globalFrame: currentFrame,
    itemFrom,
    totalFrames,
    trimmedKeyframeCount: surface === 'edit' ? trimmedKeyframeCount : 0,
    fps: surface === 'edit' ? editTimelineFps : canvas.fps,
    width: editorWidth,
    height: editorHeight,
    onKeyframeMove: handleKeyframeMove,
    onKeyframesMove: handleKeyframesMove,
    onBezierHandleMove: handleBezierHandleMove,
    onSegmentEasingChange: handleSegmentEasingChange,
    onSelectionChange: handleSelectionChange,
    onPropertyChange: handlePropertyChange,
    onActivePropertyChange: setSelectedProperty,
    onScrub: handleScrub,
    onScrubStart: handleScrubStart,
    onScrubEnd: handleScrubEnd,
    onDragStart: handleDragStart,
    onDragEnd: handleDragEnd,
    onDragCancel: handleDragCancel,
    onAddKeyframe: handleAddKeyframe,
    onDuplicateKeyframes: handleDuplicateKeyframes,
    onPropertyValueCommit: handlePropertyValueCommit,
    onPropertyValuePreview: handlePropertyValuePreview,
    onResetPropertiesToDefault: handleResetPropertiesToDefault,
    onRemoveKeyframes: handleRemoveKeyframes,
    onCopyKeyframes: handleCopyKeyframes,
    onCutKeyframes: handleCutKeyframes,
    onPasteKeyframes: handlePasteKeyframes,
    hasKeyframeClipboard: Boolean(keyframeClipboard?.keyframes.length),
    isKeyframeClipboardCut,
    selectedInterpolation: selectedEditorEasing,
    interpolationOptions: easingOptions,
    onInterpolationChange: handleSelectedKeyframeEasingChange,
    interpolationDisabled: selectedEditorKeyframes.length === 0,
    onNavigateToKeyframe: handleNavigateToKeyframe,
    transitionBlockedRanges,
    proceduralPreview,
    canBakeMotion: canBakeProceduralMotion,
    onBakeMotion: () => setBakeDialogOpen(true),
    visualizationMode: effectiveEditorMode,
    graphMode: vectorGraphMode,
    onGraphModeChange: activeVectorRow ? setVectorGraphMode : undefined,
    speedGraphContent: vectorSpeedGraphContent,
    initialVisibleGroupIds,
    propertyColumnWidth,
  }
}
