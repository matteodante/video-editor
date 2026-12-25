import type { ItemKeyframes } from './keyframe'
import type { AudioBus, AudioEqSettings, AudioRouting } from './audio'
import type { Transition } from './transition'
import type { CropSettings } from './transform'
import type { TextStylePresetId } from '@/shared/typography/text-style-preset-ids'
import type { TextLayoutDrafts, TextSpan, TextStyleFields } from './text'
import type { TextMotionSpec } from './text-motion'
import type { MaskMode, MaskVertex, TrackMatte } from './masks'
import type { MediaFit, ShapeStyleFields } from './timeline'
import type { CompositionControlOverrides, CompositionControlSchema } from './composition-controls'
import type { Subclip } from '@/studio/subclips/model'
import type { ProjectSchemaVersion } from '@/shared/projects/migrations/types'

export type CompositionEditorKind = 'sequence' | 'composite-2d'

export interface Project {
  id: string
  name: string
  description: string
  createdAt: number
  updatedAt: number
  duration: number
  schemaVersion?: ProjectSchemaVersion
  revision?: number
  thumbnailId?: string
  thumbnail?: string
  metadata: ProjectResolution
  timeline?: ProjectTimeline
  rootFolderPath?: string
  rootFolderName?: string
  media?: Record<string, string>
}

export interface ProjectTimeline {
  masterBusDb?: number
  /** Submix buses, in any order; a route that would loop falls back to the master, with a warning. */
  audioBuses?: AudioBus[]
  tracks: Array<AudioRouting & {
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
    parentTrackId?: string
    isGroup?: boolean
    isCollapsed?: boolean
  }>
  busAudioEq?: AudioEqSettings
  items: Array<
    Partial<ShapeStyleFields> & {
      id: string
      trackId: string
      from: number
      durationInFrames: number
      label: string
      mediaId?: string
      originId?: string
      linkedGroupId?: string
      type:
        | 'video'
        | 'audio'
        | 'text'
        | 'image'
        | 'shape'
        | 'composition'
        | 'adjustment'
        | 'controller'
      src?: string
      thumbnailUrl?: string
      offset?: number
      waveformData?: number[]
      sourceStart?: number
      sourceEnd?: number
      sourceDuration?: number
      sourceFps?: number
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
      text?: string
      textRole?: 'caption'
      captionSource?: {
        type: 'transcript' | 'ai-captions' | 'subtitle-import' | 'embedded-subtitles'
        clipId: string
        mediaId: string
        fileName?: string
        format?: 'srt' | 'vtt' | 'ass'
        importedAt?: number
      }
      textStylePresetId?: TextStylePresetId
      textStyleScale?: number
      textSpans?: TextSpan[]
      textLayoutDrafts?: TextLayoutDrafts
      textMotion?: TextMotionSpec
      shapeType?:
        | 'rectangle'
        | 'circle'
        | 'triangle'
        | 'ellipse'
        | 'star'
        | 'polygon'
        | 'heart'
        | 'path'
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
      maskMode?: MaskMode
      maskExpansion?: number
      trackMatte?: TrackMatte | null
      speed?: number
      compositionId?: string
      compositionWidth?: number
      compositionHeight?: number
      compositionControlOverrides?: CompositionControlOverrides
      sourceWidth?: number
      sourceHeight?: number
      fit?: MediaFit
      transform?: {
        x?: number
        y?: number
        width?: number
        height?: number
        anchorX?: number
        anchorY?: number
        rotation?: number
        flipHorizontal?: boolean
        flipVertical?: boolean
        opacity?: number
        cornerRadius?: number
        aspectRatioLocked?: boolean
      }
      transformParent?: import('./transform').TransformParentBinding
      controllerKind?: 'null'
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
      /** 0-based source channels the clip plays: one (mono) or two (left, right). */
      audioChannelMap?: number[]
      audioEqOutputGainDb?: number
      audioEqBand1Enabled?: boolean
      audioEqBand1Type?: import('./audio').AudioEqBand1Type
      audioEqBand1FrequencyHz?: number
      audioEqBand1GainDb?: number
      audioEqBand1Q?: number
      audioEqBand1SlopeDbPerOct?: 6 | 12 | 18 | 24
      audioEqLowCutEnabled?: boolean
      audioEqLowCutFrequencyHz?: number
      audioEqLowCutSlopeDbPerOct?: 6 | 12 | 18 | 24
      audioEqLowEnabled?: boolean
      audioEqLowType?: import('./audio').AudioEqInnerBandType
      audioEqLowGainDb?: number
      audioEqLowFrequencyHz?: number
      audioEqLowQ?: number
      audioEqLowMidEnabled?: boolean
      audioEqLowMidType?: import('./audio').AudioEqInnerBandType
      audioEqLowMidGainDb?: number
      audioEqLowMidFrequencyHz?: number
      audioEqLowMidQ?: number
      audioEqMidGainDb?: number
      audioEqHighMidEnabled?: boolean
      audioEqHighMidType?: import('./audio').AudioEqInnerBandType
      audioEqHighMidGainDb?: number
      audioEqHighMidFrequencyHz?: number
      audioEqHighMidQ?: number
      audioEqHighEnabled?: boolean
      audioEqHighType?: import('./audio').AudioEqInnerBandType
      audioEqHighGainDb?: number
      audioEqHighFrequencyHz?: number
      audioEqHighQ?: number
      audioEqBand6Enabled?: boolean
      audioEqBand6Type?: import('./audio').AudioEqBand6Type
      audioEqBand6FrequencyHz?: number
      audioEqBand6GainDb?: number
      audioEqBand6Q?: number
      audioEqBand6SlopeDbPerOct?: 6 | 12 | 18 | 24
      audioEqHighCutEnabled?: boolean
      audioEqHighCutFrequencyHz?: number
      audioEqHighCutSlopeDbPerOct?: 6 | 12 | 18 | 24
      fadeIn?: number
      fadeOut?: number
    } & TextStyleFields
  >
  currentFrame?: number
  zoomLevel?: number
  scrollPosition?: number
  inPoint?: number
  outPoint?: number
  markers?: Array<{
    id: string
    frame: number
    label?: string
    color: string
  }>
  subclips?: Subclip[]
  sourceMarks?: Record<string, { in: number | null; out: number | null }>
  transitions?: Transition[]
  topLevelSequenceIds?: string[]
  compositions?: Array<{
    id: string
    name: string
    editorKind?: CompositionEditorKind
    items: ProjectTimeline['items']
    tracks: ProjectTimeline['tracks']
    transitions?: ProjectTimeline['transitions']
    keyframes?: ProjectTimeline['keyframes']
    fps: number
    width: number
    height: number
    durationInFrames: number
    backgroundColor?: string
    compositionControls?: CompositionControlSchema
    busAudioEq?: AudioEqSettings
    markers?: ProjectTimeline['markers']
    inPoint?: number
    outPoint?: number
  }>
  keyframes?: ItemKeyframes[]
}

/** Precision of the engine's intermediate pictures; absent means `float16`. Engine-owned: set by `setProjectMetadata`. */
export type WorkingFormat = 'float16' | 'float32'

/** A colour-managed project's OpenColorIO pipeline; absent means not colour managed. Engine-owned: set by `setProjectMetadata`. */
export interface ColorManagement {
  config: string
  workingSpace: string
  display: string
  view: string
  hdrView: string
}

export interface ProjectResolution {
  width: number
  height: number
  fps: number
  backgroundColor?: string
  workingFormat?: WorkingFormat
  colorManagement?: ColorManagement
}
