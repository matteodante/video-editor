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
}

export interface JournalStatus {
  readonly exists: boolean
  readonly recoverable: boolean
  readonly baseRevision: number
  readonly entryCount: number
  readonly ignoredTruncatedTail: boolean
  readonly error?: string | null
}

export interface TransformPatch {
  readonly x?: number | null
  readonly y?: number | null
  readonly width?: number | null
  readonly height?: number | null
  readonly anchorX?: number | null
  readonly anchorY?: number | null
  readonly rotation?: number | null
  readonly flipHorizontal?: boolean | null
  readonly flipVertical?: boolean | null
  readonly opacity?: number | null
  readonly cornerRadius?: number | null
}

export interface CropPatch {
  readonly left?: number | null
  readonly right?: number | null
  readonly top?: number | null
  readonly bottom?: number | null
  readonly softness?: number | null
  readonly refit?: boolean | null
}

export type NewLayerKind =
  | { readonly kind: 'image'; readonly mediaId: string }
  | {
      readonly kind: 'video'
      readonly mediaId: string
      readonly sourceStart?: number
      readonly sourceFps?: number | null
      readonly sourceDuration?: number | null
      readonly speed?: number
      readonly muted?: boolean
    }
  | {
      readonly kind: 'text'
      readonly text: string
      readonly fontSize?: number
      readonly fontFamily?: string
    }
  | { readonly kind: 'null' }
  | { readonly kind: 'adjustment' }
  | {
      readonly kind: 'audio'
      readonly mediaId: string
      readonly sourceStart?: number
      readonly sourceFps?: number | null
      readonly volume?: number
    }
  | {
      readonly kind: 'composition'
      readonly compositionId: string
      readonly width: number
      readonly height: number
    }

export interface NewLayerSpec {
  readonly id: string
  readonly trackId: string
  readonly from: number
  readonly durationInFrames: number
  readonly sourceSize?: readonly [number, number] | null
  readonly isGuide?: boolean | null
  readonly payload: NewLayerKind
}

export interface NewTransitionSpec {
  readonly id: string
  readonly trackId: string
  readonly leftClipId: string
  readonly rightClipId: string
  readonly presentation: string
  readonly durationInFrames: number
  readonly timing?: string | null
  readonly direction?: string | null
  readonly alignment?: number | null
}

export type CommandPropertyValue =
  | number
  | readonly [number, number]
  | readonly [number, number, number]
  | boolean
  | string

export type EditorCommand =
  | {
      readonly op: 'addTrack'
      readonly composition_id?: string | null
      readonly id: string
      readonly order: number
      readonly visible: boolean
      readonly solo: boolean
      readonly muted: boolean
      readonly volume: number
    }
  | { readonly op: 'removeTrack'; readonly composition_id?: string | null; readonly id: string }
  | {
      readonly op: 'updateTrack'
      readonly composition_id?: string | null
      readonly id: string
      readonly order?: number | null
      readonly visible?: boolean | null
      readonly solo?: boolean | null
      readonly muted?: boolean | null
      readonly volume?: number | null
    }
  | { readonly op: 'addLayer'; readonly composition_id?: string | null; readonly spec: NewLayerSpec }
  | { readonly op: 'removeItem'; readonly composition_id?: string | null; readonly item_id: string }
  | {
      readonly op: 'moveItem'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly new_from: number
      readonly new_track_id?: string | null
    }
  | {
      readonly op: 'trimItem'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly new_from: number
      readonly new_duration: number
      readonly source_start_delta: number
    }
  | {
      readonly op: 'splitClip'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly split_frame: number
      readonly new_item_id: string
    }
  | { readonly op: 'rippleDelete'; readonly composition_id?: string | null; readonly item_id: string }
  | {
      readonly op: 'setTransform'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly transform: TransformPatch
    }
  | {
      readonly op: 'setCrop'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly crop?: CropPatch | null
    }
  | {
      readonly op: 'setGuide'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly is_guide: boolean
    }
  | {
      readonly op: 'setBlendMode'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly blend_mode: number
    }
  | {
      readonly op: 'addTransition'
      readonly composition_id?: string | null
      readonly transition: NewTransitionSpec
    }
  | {
      readonly op: 'removeTransition'
      readonly composition_id?: string | null
      readonly transition_id: string
    }
  | {
      readonly op: 'setKeyframe'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly property: string
      readonly frame: number
      readonly value: CommandPropertyValue
      readonly easing: string
    }
  | {
      readonly op: 'removeKeyframe'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly property: string
      readonly frame: number
    }
  | {
      readonly op: 'clearKeyframeLane'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly property: string
    }
  | {
      readonly op: 'setPropertyLink'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly target_property: string
      readonly source_item_id: string
      readonly source_property: string
      readonly enabled: boolean
      readonly offset_frames: number
    }
  | {
      readonly op: 'removePropertyLink'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly target_property: string
    }
  | {
      readonly op: 'setPropertyExpression'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly target_property: string
      readonly source: string
      readonly enabled: boolean
    }
  | {
      readonly op: 'removePropertyExpression'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly target_property: string
    }
  | {
      readonly op: 'addEffect'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly effect_id: string
      readonly kind: string
      readonly params: Record<string, number>
    }
  | {
      readonly op: 'removeEffect'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly effect_id: string
    }
  | {
      readonly op: 'updateEffectParam'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly effect_id: string
      readonly param: string
      readonly value: number
    }
  | {
      readonly op: 'reorderEffects'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly order: readonly string[]
    }
  | {
      readonly op: 'setMaskExpansion'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly expansion: number
    }
  | {
      readonly op: 'setMaskBooleanMode'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly mode: string
    }
  | {
      readonly op: 'addLayerStyle'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly style_id: string
      readonly kind: string
    }
  | {
      readonly op: 'removeLayerStyle'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly style_id: string
    }
  | {
      readonly op: 'createComposition'
      readonly id: string
      readonly fps: number
      readonly duration_in_frames: number
      readonly width: number
      readonly height: number
    }
  | { readonly op: 'deleteComposition'; readonly id: string }
  | {
      readonly op: 'setProjectMetadata'
      readonly width?: number | null
      readonly height?: number | null
      readonly fps?: number | null
      readonly background?: readonly [number, number, number] | null
      readonly master_bus_db?: number | null
      readonly working_format?: 'float16' | 'float32' | null
    }
  | { readonly op: 'setMediaPath'; readonly media_id: string; readonly path: string }
  | { readonly op: 'removeMediaPath'; readonly media_id: string }
  | {
      readonly op: 'applyJsonPatch'
      readonly composition_id?: string | null
      readonly patch_json: string
    }
  | {
      readonly op: 'addAudioBus'
      readonly id: string
      readonly name?: string | null
      readonly volume?: number | null
      readonly output_bus_id?: string | null
    }
  | { readonly op: 'removeAudioBus'; readonly id: string }
  | {
      /** A root track or a submix bus; `output_bus_id: null` routes to the master, absent leaves it. */
      readonly op: 'updateMixerStrip'
      readonly strip_id: string
      readonly name?: string | null
      readonly volume?: number | null
      readonly pan?: number | null
      readonly muted?: boolean | null
      readonly solo?: boolean | null
      readonly output_bus_id?: string | null
    }
  | {
      readonly op: 'setAudioSend'
      readonly strip_id: string
      readonly bus_id: string
      readonly level_db?: number | null
      readonly pre_fader?: boolean | null
    }
  | { readonly op: 'removeAudioSend'; readonly strip_id: string; readonly bus_id: string }
  | {
      /** Replaces a whole lane; frames are root timeline frames, volume in dB, pan from -1 to 1. */
      readonly op: 'setAutomation'
      readonly strip_id: string
      readonly lane: AutomationLaneName
      readonly keyframes: readonly AutomationPointCommand[]
    }
  | {
      /** Writes a touch pass: `[frame, value]` pairs in frame order, thinned, joined to the lane around them. */
      readonly op: 'recordAutomation'
      readonly strip_id: string
      readonly lane: AutomationLaneName
      readonly points: readonly (readonly [number, number])[]
      readonly guard_frames?: number | null
    }
  | {
      readonly op: 'mapClipChannels'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly targets: readonly ChannelTargetCommand[]
    }
  | {
      readonly op: 'deleteSourceRanges'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly ranges: readonly SourceRangeCommand[]
      /** Other tracks that keep sync with the cut: each removed span is cut out of them and what follows moves left. */
      readonly ripple_track_ids?: readonly string[]
    }
  | {
      /** Adds or replaces an Expression Control on a layer; `value` is a number, a point, a `#rrggbb` colour, a boolean or a layer id. */
      readonly op: 'setExpressionControl'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly control_id: string
      readonly name?: string | null
      readonly kind: ExpressionControlKindName
      readonly value: TemplateControlValue
    }
  | {
      readonly op: 'removeExpressionControl'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly control_id: string
    }
  | {
      /** Replaces a composition's promoted template controls. */
      readonly op: 'setCompositionControls'
      readonly composition_id: string
      readonly controls: readonly PromotedControlCommand[]
    }
  | {
      /** Sets one template control's value on a composition layer; `null` shows the template's own. */
      readonly op: 'setCompositionControlOverride'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly control_id: string
      readonly value: TemplateControlValue | null
    }
  | { readonly op: 'importTemplatePackage'; readonly package_json: string }

export type AutomationLaneName = 'volume' | 'pan'

/**
 * A span of the clip's source media in seconds (a transcript's word times). `deleteSourceRanges` removes every
 * part of the item, and of the clips linked to it, that plays these spans and closes the gaps on their tracks.
 */
export interface SourceRangeCommand {
  readonly start: number
  readonly end: number
}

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

export type ExpressionControlKindName =
  | 'slider'
  | 'point'
  | 'point3d'
  | 'angle'
  | 'checkbox'
  | 'color'
  | 'layer'

/** A template or Expression Control value as project JSON writes it. */
export type TemplateControlValue = string | number | boolean | readonly number[]

/**
 * A promoted control: `property` is `text.text`, `text.color`, `shape.fillColor`, `shape.strokeColor`
 * or `control:<kind>:<control id>`; a missing `defaultValue` takes the property's current value.
 */
export interface PromotedControlCommand {
  readonly id: string
  readonly name?: string
  readonly targetItemId: string
  readonly property: string
  readonly defaultValue?: TemplateControlValue
}

export interface AutomationPointCommand {
  readonly frame: number
  readonly value: number
  readonly easing?: string
}

/**
 * One track a multichannel clip plays on: one 0-based source channel (mono) or two (left, right). The
 * first target keeps an audio item in place; a video item mutes its embedded audio and every target
 * becomes a new audio item (`newItemId`, or a generated id). A missing track is created.
 */
export interface ChannelTargetCommand {
  readonly channels: readonly number[]
  readonly trackId: string
  readonly newItemId?: string
}

export interface SessionRecoveredEvent {
  readonly revision: number
  readonly projectJson: string
  readonly undoDepth: number
  readonly redoDepth: number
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
  saveProject(destination: string, uiMetadataJson?: string): Promise<number>
  openWithJournal(
    projectJson: string,
    journalPath: string,
    media?: Record<string, string>,
  ): Promise<number>
  checkJournal(journalPath: string): Promise<JournalStatus>
  recoverJournal(journalPath: string, media?: Record<string, string>): Promise<number>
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
  /** A Motion Graphics Template package of a composition, as `importTemplatePackage` reads it. */
  templatePackage?(compositionId: string, name: string): Promise<string>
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
