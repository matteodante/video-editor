import type { CropSettings, TransformParentBinding, TransformProperties } from './transform'
import type { ItemEffect } from './effects'
import type { LayerStyle } from './layer-style'
import type { MotionAnimationLayer, MotionModifier } from './motion'
import type { BlendMode } from './blend-modes'
import type { AudioEqSettings, AudioRouting } from './audio'
import type { TextStylePresetId } from '@/shared/typography/text-style-preset-ids'
import type { TextMotionSpec } from './text-motion'
import type { TextAnimator, TextPath } from './text-animator'
import type { TextLayoutDrafts, TextSpan, TextStyleFields } from './text'
import type { CompositionControlOverrides } from './composition-controls'
import type { ShadowRemoval, StabilizationSettings } from './extensions-data'
import type { SourceRemainder, SpeedCurve } from '@/studio/speed'
import type { ColorProfileId } from '@/studio/color/types'
import type { ClipLook } from '@/studio/looks/types'
import type { MotionBlurSettings } from '@/studio/motion-blur/types'
import type { MaskMode, MaskVertex, TrackMatte } from './masks'

export interface TimelineItemCornerPin {
  topLeft: [number, number]
  topRight: [number, number]
  bottomRight: [number, number]
  bottomLeft: [number, number]
  referenceWidth?: number
  referenceHeight?: number
}

export interface TimelineTranscriptCaptionCue {
  id: string
  startSeconds: number
  endSeconds: number
  text: string
}

type TimelineTranscriptCaptionStyle = TextStyleFields & {
  transform?: TransformProperties
}

interface TimelineTranscriptCaptions {
  type: 'transcript'
  mediaId: string
  enabled: boolean
  updatedAt: number
  sourceTranscriptUpdatedAt?: number
  timingVersion?: number
  cues: TimelineTranscriptCaptionCue[]
  style?: TimelineTranscriptCaptionStyle
}

export interface AudioDuckingSettings {
  enabled: boolean
  targetGainDb: number
  thresholdDb: number
  attackMs: number
  releaseMs: number
  triggerTrackIds: string[]
}

type BaseTimelineItem = {
  id: string
  /** Shown in the preview and left out of the export. */
  isGuide?: boolean
  /** When false, the clip produces no picture or sound in preview and export. */
  enabled?: boolean
  trackId: string
  from: number
  durationInFrames: number
  label: string
  mediaId?: string
  compositionId?: string
  originId?: string
  linkedGroupId?: string
  trimStart?: number
  trimEnd?: number
  sourceStart?: number
  sourceEnd?: number
  sourceDuration?: number
  sourceFps?: number
  speed?: number
  speedCurve?: SpeedCurve
  sourceFrameOffset?: SourceRemainder
  isReversed?: boolean
  reverseConformSrc?: string
  reverseConformPath?: string
  reverseConformKey?: string
  reverseConformPreviewSrc?: string
  reverseConformPreviewPath?: string
  reverseConformPreviewKey?: string
  reverseConformPreviewUsesProxy?: boolean
  reverseConformPreviewIsSourceLevel?: boolean
  reverseConformPreviewSourceDuration?: number
  reverseConformPreviewFps?: number
  reverseConformStatus?: 'pending' | 'ready' | 'error'
  reverseConformLocalStart?: number
  shadowRemoval?: ShadowRemoval
  transform?: TransformProperties
  transformParent?: TransformParentBinding
  crop?: CropSettings
  volume?: number
  audioFadeIn?: number
  audioFadeOut?: number
  audioFadeInCurve?: number
  audioFadeOutCurve?: number
  audioFadeInCurveX?: number
  audioFadeOutCurveX?: number
  audioPitchSemitones?: number
  audioPitchCents?: number
  audioEqEnabled?: boolean
  audioEqOutputGainDb?: number
  audioEqBand1Enabled?: boolean
  audioEqBand1Type?: import('@/types/audio').AudioEqBand1Type
  audioEqBand1FrequencyHz?: number
  audioEqBand1GainDb?: number
  audioEqBand1Q?: number
  audioEqBand1SlopeDbPerOct?: 6 | 12 | 18 | 24
  audioEqLowCutEnabled?: boolean
  audioEqLowCutFrequencyHz?: number
  audioEqLowCutSlopeDbPerOct?: 6 | 12 | 18 | 24
  audioEqLowEnabled?: boolean
  audioEqLowType?: import('@/types/audio').AudioEqInnerBandType
  audioEqLowGainDb?: number
  audioEqLowFrequencyHz?: number
  audioEqLowQ?: number
  audioEqLowMidEnabled?: boolean
  audioEqLowMidType?: import('@/types/audio').AudioEqInnerBandType
  audioEqLowMidGainDb?: number
  audioEqLowMidFrequencyHz?: number
  audioEqLowMidQ?: number
  audioEqMidGainDb?: number
  audioEqHighMidEnabled?: boolean
  audioEqHighMidType?: import('@/types/audio').AudioEqInnerBandType
  audioEqHighMidGainDb?: number
  audioEqHighMidFrequencyHz?: number
  audioEqHighMidQ?: number
  audioEqHighEnabled?: boolean
  audioEqHighType?: import('@/types/audio').AudioEqInnerBandType
  audioEqHighGainDb?: number
  audioEqHighFrequencyHz?: number
  audioEqHighQ?: number
  audioEqBand6Enabled?: boolean
  audioEqBand6Type?: import('@/types/audio').AudioEqBand6Type
  audioEqBand6FrequencyHz?: number
  audioEqBand6GainDb?: number
  audioEqBand6Q?: number
  audioEqBand6SlopeDbPerOct?: 6 | 12 | 18 | 24
  audioEqHighCutEnabled?: boolean
  audioEqHighCutFrequencyHz?: number
  audioEqHighCutSlopeDbPerOct?: 6 | 12 | 18 | 24
  audioDucking?: AudioDuckingSettings
  fadeIn?: number
  fadeOut?: number
  effects?: ItemEffect[]
  layerStyles?: LayerStyle[]
  motionModifiers?: MotionModifier[]
  motionLayers?: MotionAnimationLayer[]
  blendMode?: BlendMode
  cornerPin?: TimelineItemCornerPin
  transcriptCaptions?: TimelineTranscriptCaptions
}

/** Fields of the visual layers that can take a track matte (a shape only while it is not a mask). */
type TrackMatteFields = {
  trackMatte?: TrackMatte | null
}

export interface GeneratedCaptionSource {
  type: 'transcript' | 'ai-captions' | 'subtitle-import' | 'embedded-subtitles'
  clipId: string
  mediaId: string
  fileName?: string
  format?: 'srt' | 'vtt' | 'ass'
  importedAt?: number
}

export type MediaFit = 'contain' | 'cover' | 'stretch'

export type VideoItem = BaseTimelineItem & TrackMatteFields & {
  type: 'video'
  src: string
  audioSrc?: string
  thumbnailUrl?: string
  offset?: number
  embeddedAudioMuted?: boolean
  /** 0-based source channels the embedded audio plays: one (mono) or two (left, right). */
  audioChannelMap?: number[]
  sourceWidth?: number
  sourceHeight?: number
  fit?: MediaFit
  stabilization?: StabilizationSettings
  inputColor?: ColorProfileId
  look?: ClipLook
  motionBlur?: MotionBlurSettings
}

export type AudioItem = BaseTimelineItem & {
  type: 'audio'
  src: string
  waveformData?: number[]
  offset?: number
  /** 0-based source channels the clip plays: one (mono) or two (left, right). */
  audioChannelMap?: number[]
}

export type { TextLayoutDrafts, TextSingleLayoutDraft, TextSpan } from './text'

export type TextItem = BaseTimelineItem &
  TrackMatteFields &
  TextStyleFields & {
    type: 'text'
    text: string
    textSpans?: TextSpan[]
    spanLayout?: 'stack' | 'inline'
    textLayoutDrafts?: TextLayoutDrafts
    textStylePresetId?: TextStylePresetId
    textStyleScale?: number
    textMotion?: TextMotionSpec
    textAnimators?: TextAnimator[]
    textPath?: TextPath
    textRole?: 'caption'
    captionSource?: GeneratedCaptionSource
    color: string
  }

export type ImageItem = BaseTimelineItem & TrackMatteFields & {
  type: 'image'
  src: string
  thumbnailUrl?: string
  sourceWidth?: number
  sourceHeight?: number
  fit?: MediaFit
}

export type LottieItem = BaseTimelineItem & TrackMatteFields & {
  type: 'lottie'
  src: string
  thumbnailUrl?: string
  sourceWidth?: number
  sourceHeight?: number
  frameRate: number
  totalFrames: number
  loop?: boolean
  reversed?: boolean
  loopMode?: 'loop' | 'pingpong'
  segmentStart?: number
  segmentEnd?: number
  animationId?: string
  themeId?: string
  textOverrides?: Record<string, string>
  colorOverrides?: Record<string, string>
  slotOverrides?: Record<string, number | [number, number]>
}

export type GltfItem = BaseTimelineItem & TrackMatteFields & {
  type: 'gltf'
  mediaId: string
  src?: string
  thumbnailUrl?: string
  scale?: number
  iblIntensity?: number
  castsShadows?: boolean
  receivesShadows?: boolean
  metallicOverride?: number | null
  roughnessOverride?: number | null
  baseColorTint?: [number, number, number, number]
  transform3d?: {
    is3d?: boolean
    collapseTransformations?: boolean
    position?: [number, number, number]
    scale?: [number, number, number]
    anchor?: [number, number, number]
    rotation?: [number, number, number]
    orientation?: [number, number, number]
  }
}

export type ShapeType =
  | 'rectangle'
  | 'circle'
  | 'triangle'
  | 'ellipse'
  | 'star'
  | 'polygon'
  | 'heart'
  | 'path'

export interface ShapeStyleFields {
  fillColor: string
  fillEnabled?: boolean
  fillType?: 'solid' | 'linear'
  gradientStartColor?: string
  gradientEndColor?: string
  gradientAngle?: number
  strokeColor?: string
  strokeWidth?: number
  strokeEnabled?: boolean
  strokeLineCap?: 'butt' | 'round' | 'square'
  strokeLineJoin?: 'miter' | 'round' | 'bevel'
  strokeMiterLimit?: number
  trimPathStart?: number
  trimPathEnd?: number
  trimPathOffset?: number
  taperStartWidth?: number
  taperEndWidth?: number
  taperStartLength?: number
  taperEndLength?: number
}

export type ShapeItem = BaseTimelineItem &
  TrackMatteFields &
  ShapeStyleFields & {
    type: 'shape'
    shapeType: ShapeType
    cornerRadius?: number
    direction?: 'up' | 'down' | 'left' | 'right'
    points?: number
    innerRadius?: number
    pathVertices?: MaskVertex[]
    pathClosed?: boolean
    isMask?: boolean
    maskType?: 'clip' | 'alpha'
    maskFeather?: number
    maskOpacity?: number
    maskInvert?: boolean
    /** Absent means `add`. */
    maskMode?: MaskMode
    /** Composition pixels: positive grows the mask outward, negative shrinks it. Absent means 0. */
    maskExpansion?: number
  }

export type AdjustmentItem = BaseTimelineItem & {
  type: 'adjustment'

  effectOpacity?: number
}

export type ControllerItem = BaseTimelineItem & {
  type: 'controller'
  controllerKind: 'null'
  transform: TransformProperties
}

export type CompositionItem = BaseTimelineItem & TrackMatteFields & {
  type: 'composition'
  compositionId: string
  compositionControlOverrides?: CompositionControlOverrides
  compositionWidth: number
  compositionHeight: number
  /** Seconds of the nested composition's own time; overrides `sourceStart`/`speed` when set. */
  timeRemap?: number
}

export interface SubtitleSegmentCue {
  id: string
  startSeconds: number
  endSeconds: number
  text: string
}

export type SubtitleSegmentItem = BaseTimelineItem &
  TrackMatteFields &
  TextStyleFields & {
    type: 'subtitle'
    sourceLabel?: string
    source: SubtitleSegmentSource
    cues: SubtitleSegmentCue[]
    color: string
  }

export type SubtitleSegmentSource =
  | {
      type: 'transcript'
      mediaId: string
      clipId: string
    }
  | {
      type: 'embedded-subtitles'
      mediaId: string
      clipId: string
      trackNumber: number
      language?: string
      trackName?: string
      codecId?: string
      importedAt: number
    }
  | {
      type: 'subtitle-import'
      fileName: string
      format: 'srt' | 'vtt' | 'ass'
      importedAt: number
    }

export type TimelineItem =
  | VideoItem
  | AudioItem
  | TextItem
  | ImageItem
  | LottieItem
  | GltfItem
  | ShapeItem
  | AdjustmentItem
  | ControllerItem
  | CompositionItem
  | SubtitleSegmentItem

export interface TimelineTrack extends AudioRouting {
  id: string
  name: string
  kind?: 'video' | 'audio'
  height: number
  locked: boolean
  syncLock?: boolean
  visible: boolean
  muted: boolean
  solo: boolean
  volume?: number
  audioEq?: AudioEqSettings
  color?: string
  order: number
  items: TimelineItem[]
  parentTrackId?: string
  isGroup?: boolean
  isCollapsed?: boolean
}

export interface ProjectMarker {
  id: string
  frame: number
  label?: string
  color: string
}
