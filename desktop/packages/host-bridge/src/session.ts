import type { CameraViewOptions } from './index'
import type {
  AnimatorPropertiesSpec,
  AttachedCaption,
  AudioPluginFormat,
  AudioPluginSlot,
  AutomationPoint,
  Camera3dPatch,
  CameraDofPatch,
  ChannelStripDsp,
  ChannelStripDspPatch,
  ChannelTarget,
  CompressorConfig,
  ControlValue,
  DeEsserConfig,
  DspProcessorKind,
  DuplicateItemSpec,
  Ease,
  EaseSlice,
  EditorCommand,
  EditorCommandOp,
  EDITOR_COMMAND_OPS,
  EqBandType,
  ExtrusionMaterialSpec,
  ExtrusionSettingsSpec,
  GroundPlaneSpawnKind,
  GroundPlaneSpawnSpec,
  Light3dPatch,
  LimiterConfig,
  LoudnessNormalizerConfig,
  MoveItemTarget,
  MulticamAngle,
  MulticamAudioMode,
  MulticamSyncMethod,
  NoiseGateConfig,
  ParametricEqBandConfig,
  ParametricEqConfig,
  PlanarTrackConfig,
  PointTrackBindTarget,
  PointTrackConfig,
  PointTrackSource,
  PromotedControlSpec,
  RateStretchRippleMode,
  RateStretchTarget,
  SolvedCameraKeyframe,
  SpeedKey,
  SplitCut,
  TextAnimatorSpec,
  TextPathSpec,
  TextPathVertexSpec,
  TextSelectorSpec,
  TrackDirection,
  Transform3dPatch,
  TransitionPropertySpec,
  VoiceIsolationConfig,
} from './session-commands.generated'

export * from './session-commands.generated'
export * from './session-errors'

export type AnimatorPropertiesSpecCommand = AnimatorPropertiesSpec
export type AttachedCaptionCommand = AttachedCaption
export type AudioPluginFormatName = AudioPluginFormat
export type AudioPluginSlotCommand = AudioPluginSlot
export type AutomationLaneName = 'volume' | 'pan'
export type AutomationPointCommand = AutomationPoint
export type Camera3dPatchCommand = Camera3dPatch
export type CameraDofPatchCommand = CameraDofPatch
export type ChannelStripDspCommand = ChannelStripDsp
export type ChannelStripDspPatchCommand = ChannelStripDspPatch
export type ChannelTargetCommand = ChannelTarget
export type CompressorConfigCommand = CompressorConfig
export type DeEsserConfigCommand = DeEsserConfig
export type DspProcessorKindName = DspProcessorKind
export type DuplicateItemSpecCommand = DuplicateItemSpec
export type EqBandTypeName = EqBandType
export type ExpressionControlKindName =
  | 'slider'
  | 'point'
  | 'point3d'
  | 'angle'
  | 'checkbox'
  | 'color'
  | 'layer'
export type ExtrusionMaterialSpecCommand = ExtrusionMaterialSpec
export type ExtrusionSettingsSpecCommand = ExtrusionSettingsSpec
export type GroundPlaneSpawnKindCommand = GroundPlaneSpawnKind
export type GroundPlaneSpawnSpecCommand = GroundPlaneSpawnSpec
export type Light3dPatchCommand = Light3dPatch
export type LimiterConfigCommand = LimiterConfig
export type LoudnessNormalizerConfigCommand = LoudnessNormalizerConfig
export type MoveItemTargetCommand = MoveItemTarget
export type MulticamAngleCommand = MulticamAngle
export type MulticamAudioModeCommand = MulticamAudioMode
export type MulticamSyncMethodName = MulticamSyncMethod
export type NoiseGateConfigCommand = NoiseGateConfig
export type ParametricEqBandConfigCommand = ParametricEqBandConfig
export type ParametricEqConfigCommand = ParametricEqConfig
export type PlanarQuad = readonly [
  readonly [number, number],
  readonly [number, number],
  readonly [number, number],
  readonly [number, number],
]
export type PlanarTrackConfigCommand = PlanarTrackConfig
export type PointTrackBindTargetCommand = PointTrackBindTarget
export type PointTrackConfigCommand = PointTrackConfig
export type PointTrackSourceCommand = PointTrackSource
export type PromotedControlCommand = PromotedControlSpec
export type RateStretchRippleModeCommand = RateStretchRippleMode
export type RateStretchTargetCommand = RateStretchTarget
export type SolvedCameraKeyframeCommand = SolvedCameraKeyframe
export type SpeedEaseName = Ease
export type SpeedEaseSliceCommand = EaseSlice
export type SpeedKeyCommand = SpeedKey
export type SplitCutCommand = SplitCut
export type TemplateControlValue = ControlValue
export type TextAnimatorSpecCommand = TextAnimatorSpec
export type TextPathSpecCommand = TextPathSpec
export type TextPathVertexSpecCommand = TextPathVertexSpec
export type TextSelectorSpecCommand = TextSelectorSpec
export type TrackDirectionName = TrackDirection
export type Transform3dPatchCommand = Transform3dPatch
export type TransitionPropertyValueCommand = TransitionPropertySpec
export type VoiceIsolationConfigCommand = VoiceIsolationConfig

export const VIEWPORT_KEYS = [
  'program',
  'source',
  'trim-in',
  'trim-out',
  'multicam',
  'second-monitor',
  'scopes',
] as const

export type ViewportKey = (typeof VIEWPORT_KEYS)[number]

export function isViewportKey(value: string): value is ViewportKey {
  return (VIEWPORT_KEYS as readonly string[]).includes(value)
}

export interface ViewportAttachment {
  readonly viewportKey: ViewportKey
  readonly width: number
  readonly height: number
  readonly ring: number
  readonly pixelFormat: 'bgra' | 'rgbaf16' | string
  readonly surfaceIds: readonly number[]
}

export interface ViewportFrame {
  readonly viewportKey: ViewportKey
  readonly n: number
  readonly tick: number
  readonly revision: number
  readonly request: number
  readonly fromCache?: boolean
  open(): VideoFrame
}

export type ChangeKind =
  | 'tracks'
  | 'items'
  | 'transforms'
  | 'keyframes'
  | 'effects'
  | 'transitions'
  | 'metadata'
  | 'media'
  | 'composition'

export interface SessionDelta {
  readonly revision: number
  readonly command: string
  readonly compositionId: string | null
  readonly changes: readonly ChangeKind[]
  readonly affectedItemIds: readonly string[]
  readonly affectedFrameRanges: readonly (readonly [number, number])[]
  readonly transitionBreakages?: readonly SessionTransitionBreakage[]
  readonly splitOrigins?: readonly (readonly [string, string])[]
  readonly warnings?: readonly string[]
  readonly playbackNeedsReopen?: boolean
}

interface SessionTransitionBreakage {
  readonly transitionId: string
  readonly reason:
    | 'clip_deleted'
    | 'cross_track'
    | 'not_adjacent'
    | 'invalid_type'
    | 'insufficient_handle'
    | 'invalid_duration'
  readonly message: string
  readonly affectedClipIds: readonly string[]
}

export interface JournalStatus {
  readonly exists: boolean
  readonly recoverable: boolean
  readonly baseRevision: number
  readonly entryCount: number
  readonly ignoredTruncatedTail: boolean
  readonly error?: string | null
  readonly divergentBackupPath?: string | null
  readonly divergentBaseRevision?: number | null
  readonly divergentEntryCount?: number | null
}

type AssertExactCommandOps<T extends never> = T
export type _EditorCommandOpsExhaustive = AssertExactCommandOps<
  Exclude<EditorCommandOp, (typeof EDITOR_COMMAND_OPS)[number]>
>

export interface ExpressionDiagnostic {
  readonly message: string
  readonly line: number
  readonly column: number
  readonly start: number
  readonly end: number
}

export type ExpressionReportValue = number | readonly number[] | string | boolean

export interface ExpressionReport {
  readonly pre: ExpressionReportValue
  readonly value: ExpressionReportValue
  readonly error: ExpressionDiagnostic | null
}

export interface CompositionHistoryDepth {
  readonly undoDepth: number
  readonly redoDepth: number
}

export interface SessionRecoveredEvent {
  readonly revision: number
  readonly projectJson: string
  readonly undoDepth: number
  readonly redoDepth: number
  readonly compositionDepths?: Readonly<Record<string, CompositionHistoryDepth>>
  readonly fallback?: boolean
  readonly partialRecovery?: boolean
  readonly recoveryTimedOut?: boolean
  readonly recoveryWarning?: string
  readonly quarantinedJournalPath?: string
}

export interface SessionSnapshot {
  readonly revision: number
  readonly projectJson: string
  readonly undoDepth: number
  readonly redoDepth: number
  readonly compositionDepths?: Readonly<Record<string, CompositionHistoryDepth>>
}

export interface EvaluatedTransformSnapshot {
  readonly x: number
  readonly y: number
  readonly width: number
  readonly height: number
  readonly anchorX: number
  readonly anchorY: number
  readonly rotation: number
  readonly flipHorizontal?: boolean
  readonly flipVertical?: boolean
  readonly opacity: number
  readonly cornerRadius: number
}

export interface EvaluatedItemAtFrame {
  readonly world: EvaluatedTransformSnapshot | null
  readonly local: EvaluatedTransformSnapshot | null
  readonly properties: Readonly<Record<string, ExpressionReportValue>>
}

/** One 3D layer of a frame as the renderer places it (Rust `scene3d_layout::LayerLayout3d`). */
export interface LayerLayout3d {
  readonly id: string
  /** Column-major; takes the space of the layer's own `position` to clip space. */
  readonly viewProj: readonly number[]
  /** Outline in canvas pixels, cut at the near plane; empty when the layer is behind it. */
  readonly outline: readonly (readonly [number, number])[]
  /** Layers with the same number cover each other by depth; between others the later one covers. */
  readonly bin: number
  /** `[a, b, c]`: `a * x + b * y + c` grows as the layer comes closer at that canvas point. */
  readonly nearness: readonly [number, number, number]
  /** Width and height before the scale. */
  readonly size: readonly [number, number]
  readonly position: readonly [number, number, number]
  readonly anchor: readonly [number, number, number]
  /** Percent. */
  readonly scale: readonly [number, number, number]
  readonly rotation: readonly [number, number, number]
  readonly orientation: readonly [number, number, number]
}

export interface SessionBridge {
  applyCommand(
    command: EditorCommand | string,
    baseRevision?: number,
    media?: Record<string, string>,
  ): Promise<SessionDelta>
  undo(compositionId?: string): Promise<SessionDelta>
  redo(compositionId?: string): Promise<SessionDelta>
  revision(): Promise<number>
  projectJson(): Promise<string>
  snapshot?(compositionId?: string): Promise<SessionSnapshot>
  saveProject(
    destination: string,
    uiMetadataJson?: string,
    expectedBaseRevision?: number,
  ): Promise<number>
  openWithJournal(
    projectJson: string,
    journalPath: string,
    media?: Record<string, string>,
  ): Promise<number>
  checkJournal(journalPath: string): Promise<JournalStatus>
  recoverJournal(journalPath: string, media?: Record<string, string>): Promise<number>
  recoverJournalSnapshot?(journalPath: string): Promise<string>
  discardJournal(journalPath: string): Promise<boolean>
  closeSession?(): Promise<void>
  checkExpression?(source: string): Promise<ExpressionDiagnostic | null>
  expressionReport?(
    itemId: string,
    property: string,
    frame: number,
    compositionId?: string | null,
  ): Promise<ExpressionReport | null>
  evaluateItemAtFrame?(
    itemId: string,
    frame: number,
    properties?: readonly string[],
    compositionId?: string | null,
  ): Promise<EvaluatedItemAtFrame | null>
  /** Where the 3D layers of `frame` are on the canvas, from the matrices the renderer uses. */
  scene3dLayout?(
    frame: number,
    view: Pick<CameraViewOptions, 'viewPreset' | 'customOrbit'>,
    compositionId?: string | null,
  ): Promise<LayerLayout3d[]>
  templatePackage?(compositionId: string, name: string): Promise<string>
  setItemExtensionOverlay?(
    compositionId: string | null | undefined,
    itemId: string,
    key: string,
    valueJson: string | null,
  ): Promise<void>
  onDelta(listener: (delta: SessionDelta) => void): () => void
  onRecovered?(listener: (event: SessionRecoveredEvent) => void): () => void
}

export interface ViewportStreamBridge {
  attach(
    viewportKey: ViewportKey,
    width: number,
    height: number,
    ring?: number,
  ): Promise<ViewportAttachment>
  detach(viewportKey: ViewportKey): Promise<boolean>
  list(): Promise<readonly ViewportAttachment[]>
  subscribe(viewportKey: ViewportKey, onFrame: (frame: ViewportFrame) => void): () => void
}
