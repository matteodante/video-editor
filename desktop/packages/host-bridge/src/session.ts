import type { AudioEditorCommand } from './session-audio'
import type { TimelineEditorCommand } from './session-timeline'
import type { VfxScene3dEditorCommand } from './session-vfx-3d'

export * from './session-audio'
export * from './session-errors'
export * from './session-timeline'
export * from './session-vfx-3d'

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
  /**
   * The transitions an editorial command removed because their clips can no longer hold them,
   * with the editor's message for each. Absent when it removed none, and on undo.
   */
  readonly transitionBreakages?: readonly SessionTransitionBreakage[]
  /**
   * `(sourceItemId, createdItemId)` pairs created by split / freeze / sync-lock cut commands
   * so UI projections inherit display-only metadata automatically.
   */
  readonly splitOrigins?: readonly (readonly [string, string])[]
}

/** A transition an editorial command removed (`TransitionBreakage` in `editor-core`). */
export interface SessionTransitionBreakage {
  readonly transitionId: string
  readonly reason:
    | 'clip_deleted'
    | 'cross_track'
    | 'not_adjacent'
    | 'invalid_type'
    | 'insufficient_handle'
    | 'invalid_duration'
  readonly message: string
  /** The deleted clips for `clip_deleted`, else both clips of the transition. */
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

export type EditorCommand =
  | TimelineEditorCommand
  | AudioEditorCommand
  | VfxScene3dEditorCommand
  | {
      readonly op: 'batch'
      readonly composition_id?: string | null
      readonly cross_scope?: boolean
      readonly commands: readonly EditorCommand[]
    }

export type EditorCommandOp = EditorCommand['op']

export const EDITOR_COMMAND_OPS = [
  'addTrack',
  'removeTrack',
  'updateTrack',
  'addLayer',
  'removeItem',
  'moveItem',
  'trimItem',
  'splitClip',
  'rippleDelete',
  'setTransform',
  'setCrop',
  'setGuide',
  'setBlendMode',
  'setMotionBlur',
  'addTransition',
  'removeTransition',
  'setKeyframe',
  'removeKeyframe',
  'clearKeyframeLane',
  'setPropertyLink',
  'removePropertyLink',
  'setPropertyExpression',
  'removePropertyExpression',
  'addEffect',
  'removeEffect',
  'updateEffectParam',
  'setEffectEnabled',
  'reorderEffects',
  'setMaskExpansion',
  'setMaskBooleanMode',
  'addLayerStyle',
  'removeLayerStyle',
  'createComposition',
  'deleteComposition',
  'setTimeRemap',
  'setProjectMetadata',
  'setMediaPath',
  'removeMediaPath',
  'setMarkers',
  'setTimelineInOut',
  'setUiMeta',
  'addAudioBus',
  'removeAudioBus',
  'updateMixerStrip',
  'setAudioSend',
  'removeAudioSend',
  'setAutomation',
  'recordAutomation',
  'mapClipChannels',
  'setStripDsp',
  'updateStripDsp',
  'bypassStripDsp',
  'reorderStripDsp',
  'normalizeStripLoudness',
  'addAudioPlugin',
  'removeAudioPlugin',
  'bypassAudioPlugin',
  'setAudioPluginParam',
  'reorderAudioPlugins',
  'deleteSourceRanges',
  'setExpressionControl',
  'removeExpressionControl',
  'setCompositionControls',
  'setCompositionControlOverride',
  'importTemplatePackage',
  'insertEdit',
  'overwriteEdit',
  'rippleTrim',
  'rollTrim',
  'slipTrim',
  'slideTrim',
  'splitItems',
  'edgeTrim',
  'applyPointTrack',
  'applyPlanarTrack',
  'applyMaskTrack',
  'addTextAnimator',
  'removeTextAnimator',
  'setTextAnimators',
  'setTextPath',
  'setLayer3d',
  'setTransform3d',
  'addCamera',
  'updateCamera',
  'addNull3d',
  'addLight3d',
  'updateLight3d',
  'removeLight3d',
  'setExtrusion',
  'addGltfModel',
  'applyCameraSolve',
  'createMulticamSequence',
  'switchMulticamAngle',
  'flattenMulticam',
  'batch',
  'insertFreezeFrame',
  'joinItems',
  'rateStretch',
  'setSpeedCurve',
  'rippleDeleteItems',
  'closeGap',
  'setTracks',
  'insertItems',
  'patchItems',
  'removeItems',
  'moveItems',
  'duplicateItems',
  'updateTransition',
  'updateComposition',
  'upsertComposition',
  'setAudioBusState',
  'setItemKeyframes',
  'setItemEffects',
] as const satisfies readonly EditorCommandOp[]

type AssertExactCommandOps<T extends never> = T
export type _EditorCommandOpsExhaustive = AssertExactCommandOps<
  Exclude<EditorCommandOp, (typeof EDITOR_COMMAND_OPS)[number]>
>

/** Where an expression went wrong: 1-based line and column, and the UTF-16 range `[start, end)` of the source. */
export interface ExpressionDiagnostic {
  readonly message: string
  readonly line: number
  readonly column: number
  readonly start: number
  readonly end: number
}

/** A property value as the session reports it: a number, a point or colour list, a string or a boolean. */
export type ExpressionReportValue = number | readonly number[] | string | boolean

export interface ExpressionReport {
  readonly pre: ExpressionReportValue
  readonly value: ExpressionReportValue
  readonly error: ExpressionDiagnostic | null
}

export interface SessionRecoveredEvent {
  readonly revision: number
  readonly projectJson: string
  readonly undoDepth: number
  readonly redoDepth: number
}

export interface SessionSnapshot {
  readonly revision: number
  readonly projectJson: string
  readonly undoDepth: number
  readonly redoDepth: number
}

/** Resolved transform evaluated by the Rust Session (keyframes + links + expressions + parent chains). */
export interface EvaluatedTransformSnapshot {
  readonly x: number
  readonly y: number
  readonly width: number
  readonly height: number
  readonly anchorX: number
  readonly anchorY: number
  readonly rotation: number
  readonly opacity: number
  readonly cornerRadius: number
}

/** Authoritative Rust Session evaluation of one item at a composition frame. */
export interface EvaluatedItemAtFrame {
  readonly world: EvaluatedTransformSnapshot | null
  readonly local: EvaluatedTransformSnapshot | null
  readonly properties: Readonly<Record<string, ExpressionReportValue>>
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
  /** Canonical project JSON, revision and undo/redo depths for resync after a transport timeout or restart. */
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
  /** Replays a journal file into canonical schema 2.1 project JSON without mutating the live session. */
  recoverJournalSnapshot?(journalPath: string): Promise<string>
  discardJournal(journalPath: string): Promise<boolean>
  closeSession?(): Promise<void>
  /** Compiles an After Effects expression without applying it: its syntax error, or `null`. */
  checkExpression?(source: string): Promise<ExpressionDiagnostic | null>
  /**
   * What the expression on `property` of `itemId` gives at `frame` (the composition's own frames): the
   * value before and after it and the error that made it fall back. `null` when the property has no
   * expression. Expressions are evaluated only here, in the Rust session.
   */
  expressionReport?(
    itemId: string,
    property: string,
    frame: number,
    compositionId?: string | null,
  ): Promise<ExpressionReport | null>
  /**
   * Authoritative Rust Session evaluation of `itemId` at `frame` (the composition's own frames),
   * returning post-expression world/local transforms and any requested evaluated properties.
   */
  evaluateItemAtFrame?(
    itemId: string,
    frame: number,
    properties?: readonly string[],
    compositionId?: string | null,
  ): Promise<EvaluatedItemAtFrame | null>
  /** A Motion Graphics Template package of a composition, as `importTemplatePackage` reads it. */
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
