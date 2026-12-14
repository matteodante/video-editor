/** A colour-managed project's OpenColorIO pipeline (`metadata.colorManagement`). Engine-owned: set by `setProjectMetadata`. */
export interface ColorManagement {
  /** A built-in config's versioned `ocio://` URI, or the absolute path of a `.ocio` file. */
  readonly config: string
  readonly workingSpace: string
  readonly display: string
  readonly view: string
  readonly hdrView: string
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
  readonly aspectRatioLocked?: boolean | null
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

export type TransitionPropertyValueCommand = number | readonly (number | null)[]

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
  readonly bezierPoints?: readonly [number, number, number, number] | null
  readonly properties?: Readonly<Record<string, TransitionPropertyValueCommand>> | null
}

export interface MoveItemTargetCommand {
  readonly item_id: string
  readonly new_from: number
  readonly new_track_id?: string | null
}

export interface DuplicateItemSpecCommand {
  readonly source_id: string
  readonly new_id: string
  readonly new_from: number
  readonly new_track_id: string
  readonly new_linked_group_id?: string | null
  readonly new_origin_id?: string | null
}

/**
 * Source side of an insert or overwrite edit. Source frames count at `sourceFps`
 * (the composition rate when absent); `sourceOut` is exclusive. A `lottie` clip lasts
 * as long as the marked range and plays the whole animation from its first frame,
 * looping, at `sourceFps`; it needs `sourceDuration` (the animation's frames).
 */
export interface EditSource {
  readonly mediaId: string
  readonly kind: 'video' | 'audio' | 'image' | 'lottie'
  readonly sourceIn?: number | null
  readonly sourceOut?: number | null
  readonly sourceFps?: number | null
  /** Media length in source frames, when known; edits never reach past it. */
  readonly sourceDuration?: number | null
  readonly sourceSize?: readonly [number, number] | null
  /** Whether a `video` source has an audio stream an audio target can use. */
  readonly hasAudio?: boolean
}

/** How a four-point edit resolves source and record ranges of different lengths. */
export type EditFitMode = 'trim' | 'fitToFill'

/** One roll edit point: `leftItemId` ends where `rightItemId` starts. */
export interface RollPair {
  readonly leftItemId: string
  readonly rightItemId: string
}

/** A missing target track that `insertEdit` or `overwriteEdit` creates atomically in one undo step. */
export interface EditNewTrack {
  readonly id: string
  readonly order: number
  readonly visible: boolean
  readonly solo: boolean
  readonly muted: boolean
  readonly volume: number
}

/**
 * Fields shared by `insertEdit` and `overwriteEdit`. Record frames are timeline
 * frames; `record_out` is exclusive. At least three of `source.sourceIn`,
 * `source.sourceOut`, `record_in` and `record_out` must be set.
 */
export interface EditCommandFields {
  readonly composition_id?: string | null
  readonly source: EditSource
  readonly record_in?: number | null
  readonly record_out?: number | null
  readonly fit?: EditFitMode | null
  readonly video_track_id?: string | null
  readonly audio_track_id?: string | null
  readonly video_item_id?: string | null
  readonly audio_item_id?: string | null
  readonly new_tracks?: readonly EditNewTrack[]
  readonly locked_track_ids?: readonly string[]
  /** Id for the right half of each cut item, keyed by the cut item's id. */
  readonly split_ids?: Readonly<Record<string, string>>
  /**
   * Link group of the new video and audio pair. The session keeps links on audio items and
   * composition clips only, so it sets this on the audio item; the video item's `linkedGroupId`
   * stays display data. Needs both targets and a group the timeline does not use yet.
   */
  readonly linked_group_id?: string | null
  readonly split_group_ids?: SplitGroupIds | null
}

/**
 * New link group for the right halves of each linked group a command cuts, keyed by the cut group;
 * the left halves keep the group. A group the map leaves out has unlinked right halves. Without the
 * map, the session names the group `<group>-r` (`-r2`, ...) when it sees two or more right halves
 * of it, and unlinks a lone half. A new group must not already be in use.
 */
export type SplitGroupIds = Readonly<Record<string, string>>

export type CommandPropertyValue =
  | number
  | readonly [number, number]
  | readonly [number, number, number]
  | boolean
  | string

export type EffectParamValue = number | boolean | string

export interface MotionBlurPatch {
  readonly shutterDegrees: number
  readonly smoothSlowMotion?: 'blend' | 'optical-flow' | null
  readonly flowDetail?: 'normal' | 'high' | null
  readonly flowEdges?: 'mix' | 'nearest' | null
}

export type RateStretchRippleModeCommand = 'always' | 'growthOnly' | 'overlapOnly' | 'none'

export interface RateStretchTargetCommand {
  readonly item_id: string
  readonly new_from: number
  readonly new_duration: number
  readonly new_speed: number
  readonly linked_item_ids?: readonly string[] | null
  readonly keep_speed_curve?: boolean
}

export type SpeedEaseName = 'linear' | 'smooth' | 'ease-in' | 'ease-out'

export interface SpeedEaseSliceCommand {
  readonly offset: number
  readonly length: number
  readonly from: number
  readonly to: number
}

export interface SpeedKeyCommand {
  readonly frame: number
  readonly speed: number
  readonly ease?: SpeedEaseName | null
  readonly easeSlice?: SpeedEaseSliceCommand | null
}

/**
 * A span of the clip's source media in seconds (a transcript's word times). `deleteSourceRanges` removes every
 * part of the item, and of the clips linked to it, that plays these spans and closes the gaps on their tracks.
 */
export interface SourceRangeCommand {
  readonly start: number
  readonly end: number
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

export interface SplitCutCommand {
  readonly itemId: string
  readonly frame: number
  readonly newItemId?: string
}

export interface AttachedCaptionCommand {
  readonly captionId: string
  readonly clipId: string
}

export type TimelineEditorCommand =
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
      readonly locked?: boolean | null
      readonly sync_locked?: boolean | null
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
      readonly op: 'setMotionBlur'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly motion_blur?: MotionBlurPatch | null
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
      readonly params: Record<string, EffectParamValue>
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
      readonly value: EffectParamValue
    }
  | {
      readonly op: 'setEffectEnabled'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly effect_id: string
      readonly enabled: boolean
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
  | {
      readonly op: 'deleteComposition'
      readonly id: string
      readonly composition_id?: string | null
    }
  | {
      readonly op: 'updateComposition'
      readonly id: string
      readonly composition_id?: string | null
      readonly fps?: number | null
      readonly duration_in_frames?: number | null
      readonly width?: number | null
      readonly height?: number | null
      readonly background?: readonly [number, number, number] | null
    }
  | {
      readonly op: 'upsertComposition'
      readonly composition_json: string
      readonly composition_id?: string | null
    }
  | {
      readonly op: 'setTimeRemap'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly enabled: boolean
      readonly seconds?: number | null
      readonly frame?: number | null
    }
  | {
      readonly op: 'setProjectMetadata'
      readonly width?: number | null
      readonly height?: number | null
      readonly fps?: number | null
      readonly background?: readonly [number, number, number] | null
      readonly master_bus_db?: number | null
      readonly working_format?: 'float16' | 'float32' | null
      /** The OpenColorIO pipeline; `null` turns colour management off, absent leaves it. */
      readonly color_management?: ColorManagement | null
    }
  | { readonly op: 'setMediaPath'; readonly media_id: string; readonly path: string }
  | { readonly op: 'removeMediaPath'; readonly media_id: string }
  | {
      readonly op: 'setMarkers'
      readonly composition_id?: string | null
      readonly markers: readonly {
        readonly id: string
        readonly frame: number
        readonly label?: string | null
        readonly color?: string | null
      }[]
    }
  | {
      readonly op: 'setTimelineInOut'
      readonly composition_id?: string | null
      readonly in_point?: number | null
      readonly out_point?: number | null
      readonly auto_mark?: 'in' | 'out' | null
    }
  | {
      readonly op: 'setUiMeta'
      readonly composition_id?: string | null
      readonly tracks_json?: string | null
      readonly items_json?: string | null
      readonly composition_json?: string | null
      readonly separated_vector_properties_json?: string | null
    }
  | {
      readonly op: 'deleteSourceRanges'
      readonly composition_id?: string | null
      readonly item_id?: string
      readonly ranges?: readonly SourceRangeCommand[]
      /** Multiple per-clip cut targets executed atomically in a single undo step. */
      readonly cuts?: readonly {
        readonly item_id: string
        readonly ranges: readonly SourceRangeCommand[]
      }[]
      /** Other tracks that keep sync with the cut: each removed span is cut out of them and what follows moves left. */
      readonly ripple_track_ids?: readonly string[]
      /** Tracks that must never be cut or rippled (even if synced or listed in `ripple_track_ids`). */
      readonly locked_track_ids?: readonly string[]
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
  | (EditCommandFields & {
      readonly op: 'insertEdit'
      readonly sync_locked_track_ids?: readonly string[]
    })
  | (EditCommandFields & { readonly op: 'overwriteEdit' })
  | {
      readonly op: 'rippleTrim'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly edge: 'start' | 'end'
      /** Timeline frames the edge moves; positive is later. */
      readonly delta: number
      readonly linked_item_ids?: readonly string[]
      readonly sync_locked_track_ids?: readonly string[]
      readonly locked_track_ids?: readonly string[]
      readonly split_ids?: Readonly<Record<string, string>>
      readonly split_group_ids?: SplitGroupIds | null
      /** Media length in source frames by media id, for items that do not store it. */
      readonly media_durations?: Readonly<Record<string, number>>
    }
  | {
      readonly op: 'rollTrim'
      readonly composition_id?: string | null
      readonly left_item_id: string
      readonly right_item_id: string
      /** Timeline frames the edit point moves; positive is later. */
      readonly delta: number
      readonly linked_edits?: readonly RollPair[]
      readonly locked_track_ids?: readonly string[]
      readonly media_durations?: Readonly<Record<string, number>>
    }
  | {
      readonly op: 'slipTrim'
      readonly composition_id?: string | null
      readonly item_id: string
      /** Source frames of `item_id` the window moves; positive shows later material. */
      readonly delta: number
      readonly linked_item_ids?: readonly string[]
      readonly locked_track_ids?: readonly string[]
      readonly media_durations?: Readonly<Record<string, number>>
    }
  | {
      readonly op: 'slideTrim'
      readonly composition_id?: string | null
      readonly item_id: string
      /** Timeline frames the clip moves; positive is later. */
      readonly delta: number
      readonly linked_item_ids?: readonly string[]
      readonly locked_track_ids?: readonly string[]
      readonly media_durations?: Readonly<Record<string, number>>
      /**
       * `originId` of the slid clips and their neighbours, by item id. A slide between pieces of
       * one origin and take slips the slid clips so the picture runs on across both cuts.
       */
      readonly origin_ids?: Readonly<Record<string, string>>
    }
  | {
      readonly op: 'splitItems'
      readonly composition_id?: string | null
      readonly cuts: readonly SplitCutCommand[]
      readonly locked_track_ids?: readonly string[]
      readonly split_group_ids?: SplitGroupIds | null
    }
  | {
      readonly op: 'edgeTrim'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly edge: 'start' | 'end'
      readonly delta: number
      readonly linked_item_ids?: readonly string[]
      readonly locked_track_ids?: readonly string[]
      readonly break_transition_ids?: readonly string[]
      readonly attached_captions?: readonly AttachedCaptionCommand[]
      readonly media_durations?: Readonly<Record<string, number>>
    }
  | {
      readonly op: 'insertFreezeFrame'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly frame: number
      readonly freeze_duration: number
      readonly freeze_item_id: string
      readonly right_item_id: string
      readonly media_id: string
      readonly source_width?: number | null
      readonly source_height?: number | null
      readonly locked_track_ids?: readonly string[]
    }
  | {
      readonly op: 'joinItems'
      readonly composition_id?: string | null
      readonly groups: readonly (readonly string[])[]
      readonly locked_track_ids?: readonly string[]
    }
  | {
      readonly op: 'rateStretch'
      readonly composition_id?: string | null
      readonly targets: readonly RateStretchTargetCommand[]
      readonly ripple_mode?: RateStretchRippleModeCommand
      readonly locked_track_ids?: readonly string[]
    }
  | {
      readonly op: 'setSpeedCurve'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly keys?: readonly SpeedKeyCommand[] | null
      readonly linked_item_ids?: readonly string[] | null
      readonly locked_track_ids?: readonly string[]
    }
  | {
      readonly op: 'rippleDeleteItems'
      readonly composition_id?: string | null
      readonly item_ids: readonly string[]
      readonly sync_locked_track_ids?: readonly string[]
      readonly locked_track_ids?: readonly string[]
      readonly linked_selection?: boolean
    }
  | {
      readonly op: 'closeGap'
      readonly composition_id?: string | null
      readonly track_id: string
      readonly frame: number
      readonly sync_locked_track_ids?: readonly string[]
      readonly locked_track_ids?: readonly string[]
    }
  | {
      readonly op: 'setTracks'
      readonly composition_id?: string | null
      readonly tracks_json: string
      readonly prune_orphans?: boolean
    }
  | {
      readonly op: 'insertItems'
      readonly composition_id?: string | null
      readonly items_json: string
      readonly repair_transitions?: boolean
    }
  | {
      readonly op: 'patchItems'
      readonly composition_id?: string | null
      readonly patches_json: string
      readonly repair_transitions?: boolean
    }
  | {
      readonly op: 'removeItems'
      readonly composition_id?: string | null
      readonly item_ids: readonly string[]
      readonly repair_transitions?: boolean
    }
  | {
      readonly op: 'moveItems'
      readonly composition_id?: string | null
      readonly moves: readonly MoveItemTargetCommand[]
      readonly repair_transitions?: boolean
    }
  | {
      readonly op: 'duplicateItems'
      readonly composition_id?: string | null
      readonly copies: readonly DuplicateItemSpecCommand[]
      readonly copy_transitions?: boolean
      readonly copy_keyframes?: boolean
    }
  | {
      readonly op: 'updateTransition'
      readonly composition_id?: string | null
      readonly transition_id: string
      readonly duration_in_frames?: number | null
      readonly presentation?: string | null
      readonly direction?: string | null
      readonly timing?: string | null
      readonly alignment?: number | null
      readonly bezier_points?: readonly [number, number, number, number] | null
      readonly properties?: Readonly<Record<string, TransitionPropertyValueCommand>> | null
    }
  | {
      readonly op: 'setItemKeyframes'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly keyframes_json?: string | null
    }
  | {
      readonly op: 'setItemEffects'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly effects_json: string
    }
