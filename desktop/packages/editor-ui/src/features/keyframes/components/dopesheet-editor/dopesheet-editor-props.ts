import type { PointerEvent as ReactPointerEvent, ReactNode, RefObject } from 'react'
import type {
  AnimatableProperty,
  BezierControlPoints,
  DirectLinkableProperty,
  DirectPropertyLink,
  EasingType,
  Keyframe,
  KeyframeRef,
  PropertyExpression,
} from '@/types/keyframe'
import type { MotionModifier } from '@/types/motion'
import type { TextMotionSlot } from '@/types/text-motion'
import type { TextMotionTimelineBand } from '@/shared/timeline/text-motion-timeline'
import type { BlockedFrameRange } from '../../utils/transition-region'
import type { ExpressionValue } from '@/features/keyframes/utils/property-expression'
import type { ProceduralPreviewInput } from '@/features/keyframes/utils/procedural-preview'
import type { CompoundPropertyInputConfig } from './compound-property-inputs'
import type { DopesheetDimensionSeparationControl } from './dopesheet-group-options-menu'
import type { SegmentEasingChange } from './segment-easing-popover'
import type { Viewport } from './dopesheet-types'

export interface DopesheetEditorProps {
  frameViewport?: Viewport
  onFrameViewportChange?: (viewport: Viewport) => void
  clampViewportToContent?: boolean
  viewportInteractionEnabled?: boolean
  itemId: string
  keyframesByProperty: Partial<Record<AnimatableProperty, Keyframe[]>>
  selectedProperty?: AnimatableProperty | null
  selectedKeyframeIds?: Set<string>
  currentFrame?: number
  playheadFrame?: number
  playheadClampToItemBounds?: boolean
  globalFrame?: number | null
  itemFrom?: number
  totalFrames?: number
  affectedFrameRange?: { fromFrame: number; toFrame: number }
  trimmedKeyframeCount?: number
  onTrimAnimation?: () => void
  fps?: number
  width?: number
  height?: number
  onKeyframeMove?: (ref: KeyframeRef, newFrame: number, newValue: number) => void
  onKeyframesMove?: (
    entries: Array<{ ref: KeyframeRef; newFrame: number; newValue: number }>,
  ) => void
  onBezierHandleMove?: (ref: KeyframeRef, bezier: BezierControlPoints) => void
  onSegmentEasingChange?: SegmentEasingChange
  onSelectionChange?: (
    keyframeIds: Set<string>,
    options?: { preserveExternalSelection?: boolean },
  ) => void
  additionalSnapFrames?: readonly number[]
  onSelectionFrameDelta?: (deltaFrames: number, phase: 'preview' | 'commit' | 'cancel') => boolean
  onPropertyChange?: (property: AnimatableProperty | null) => void
  onCurveVisibilityChange?: (property: AnimatableProperty, visible: boolean) => void
  onActivePropertyChange?: (property: AnimatableProperty) => void
  onScrub?: (frame: number) => void
  onSkim?: (frame: number | null) => void
  globalFrameToPixels?: (globalFrame: number) => number
  timelineScrollContainerRef?: RefObject<HTMLDivElement | null>
  timelinePanBaseScrollLeft?: number
  timelinePanBasePixelsPerSecond?: number
  linkedTimelineViewportWidth?: number
  getTimelineLivePixelsPerSecond?: () => number
  onRulerEdgeScroll?: (deltaPixels: number) => number
  scrubClampToItemBounds?: boolean
  scrubFrameBounds?: { minFrame: number; maxFrame: number }
  onScrubStart?: () => void
  onScrubEnd?: () => void
  onDragStart?: () => void
  onDragEnd?: () => void
  onDragCancel?: () => void
  onAddKeyframe?: (property: AnimatableProperty, frame: number) => void
  onDuplicateKeyframes?: (
    entries: Array<{ ref: KeyframeRef; frame: number; value: number }>,
  ) => void
  propertyValues?: Partial<Record<AnimatableProperty, number>>
  hiddenPropertyRows?: readonly AnimatableProperty[]
  compoundPropertyRows?: Partial<Record<AnimatableProperty, CompoundPropertyInputConfig>>
  compoundSecondaryProperties?: Partial<Record<AnimatableProperty, AnimatableProperty>>
  dimensionSeparationByProperty?: Partial<
    Record<AnimatableProperty, DopesheetDimensionSeparationControl>
  >
  onPropertyValueCommit?: (
    property: AnimatableProperty,
    value: number,
    options?: { allowCreate?: boolean },
  ) => void
  onPropertyValuePreview?: (property: AnimatableProperty, value: number) => void
  propertyLinks?: readonly DirectPropertyLink[]
  propertyLinkSourceLabels?: Partial<Record<DirectLinkableProperty, string>>
  onPropertyLinkPointerDown?: (
    event: ReactPointerEvent<HTMLButtonElement>,
    property: DirectLinkableProperty,
  ) => void
  onRemovePropertyLink?: (property: DirectLinkableProperty) => void
  linkedTransformExpressions?: readonly DirectPropertyLink[]
  linkedTransformSourceLabels?: Partial<Record<DirectLinkableProperty, string>>
  onLinkedTransformPointerDown?: (
    event: ReactPointerEvent<HTMLButtonElement>,
    property: DirectLinkableProperty,
  ) => void
  onRemoveLinkedTransform?: (property: DirectLinkableProperty) => void
  propertyExpressions?: readonly PropertyExpression[]
  preExpressionPropertyValues?: Partial<Record<AnimatableProperty, number>>
  resolveExpressionReference?: (
    itemId: string,
    property: DirectLinkableProperty,
  ) => ExpressionValue | null
  onSetPropertyExpression?: (
    property: DirectLinkableProperty,
    source: string,
    enabled: boolean,
  ) => void
  onRemovePropertyExpression?: (property: DirectLinkableProperty) => void
  onExpressionDockHeightChange?: (height: number) => void
  onLaneContentHeightChange?: (height: number) => void
  initialExpandedGroups?: Readonly<Record<string, boolean>>
  onExpandedGroupsChange?: (expandedGroups: Record<string, boolean>) => void
  onResetPropertiesToDefault?: (properties: AnimatableProperty[]) => void
  onRemoveKeyframes?: (refs: KeyframeRef[]) => void
  onCopyKeyframes?: () => void
  onCutKeyframes?: () => void
  onPasteKeyframes?: () => void
  hasKeyframeClipboard?: boolean
  isKeyframeClipboardCut?: boolean
  selectedInterpolation?: EasingType
  interpolationOptions?: ReadonlyArray<{ value: EasingType; label: string }>
  onInterpolationChange?: (easing: EasingType) => void
  interpolationDisabled?: boolean
  onNavigateToKeyframe?: (frame: number) => void
  transitionBlockedRanges?: BlockedFrameRange[]
  proceduralPreview?: ProceduralPreviewInput
  motionModifiers?: MotionModifier[]
  textMotionBands?: readonly TextMotionTimelineBand[]
  onTextMotionDurationDragStart?: () => void
  onTextMotionDurationCommit?: (slot: TextMotionSlot, durationFrames: number) => void
  onTextMotionDurationCancel?: () => void
  onTextMotionOffsetDragStart?: () => void
  onTextMotionOffsetCommit?: (slot: TextMotionSlot, offsetFrames: number) => void
  onTextMotionOffsetCancel?: () => void
  onTextMotionBandClick?: (slot: TextMotionSlot) => void
  hasProceduralMotion?: boolean
  canBakeMotion?: boolean
  onBakeMotion?: () => void
  disabled?: boolean
  visualizationMode?: 'dopesheet' | 'graph' | 'split'
  graphMode?: 'value' | 'speed'
  onGraphModeChange?: (mode: 'value' | 'speed') => void
  speedGraphContent?: ReactNode
  spacious?: boolean
  inlinePropertyGroupIds?: readonly string[]
  propertyLabels?: Partial<Record<AnimatableProperty, string>>
  axisConstraintByProperty?: Partial<
    Record<
      AnimatableProperty,
      {
        label: string
        constrained: boolean
        onChange: (constrained: boolean) => void
      }
    >
  >
  presentation?: 'editor' | 'classic' | 'lanes'
  propertyColumnWidth?: number
  timelineGridDivisions?: number
  singleCurveMode?: boolean
  selectedCurveVisibleExternally?: boolean
  propertyFilter?: 'all' | 'keyframed'
  proceduralFrameOffset?: number
  proceduralDurationInFrames?: number
  initialVisibleGroupIds?: readonly string[]
  showPlayhead?: boolean
  shortcutsEnabled?: boolean
  addKeyframeShortcutEnabled?: boolean
  shortcuts?: {
    addKeyframe: string
    previousKeyframe: string
    nextKeyframe: string
    toggleAutoKey: string
    fitKeyframes: string
  }
  className?: string
}
