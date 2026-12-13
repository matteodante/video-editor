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

/** A colour-managed project's OpenColorIO pipeline (`metadata.colorManagement`). Engine-owned: set by `setProjectMetadata`. */
export interface ColorManagement {
  /** A built-in config's versioned `ocio://` URI, or the absolute path of a `.ocio` file. */
  readonly config: string
  readonly workingSpace: string
  readonly display: string
  readonly view: string
  readonly hdrView: string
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
      readonly op: 'setAudioBusState'
      readonly composition_id?: string | null
      readonly master_bus_db?: number | null
      readonly bus_audio_eq_json?: string | null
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
      readonly op: 'setStripDsp'
      readonly strip_id: string
      readonly dsp: ChannelStripDspCommand
    }
  | {
      readonly op: 'updateStripDsp'
      readonly strip_id: string
      readonly patch: ChannelStripDspPatchCommand
    }
  | {
      readonly op: 'bypassStripDsp'
      readonly strip_id: string
      readonly bypass: boolean
      readonly processor?: DspProcessorKindName | null
    }
  | {
      readonly op: 'reorderStripDsp'
      readonly strip_id: string
      readonly order: readonly DspProcessorKindName[]
    }
  | {
      readonly op: 'normalizeStripLoudness'
      readonly strip_id: string
      readonly target_lufs: number
      readonly measured_lufs: number
      readonly true_peak_limit_dbtp?: number | null
      readonly measured_true_peak_dbtp?: number | null
    }
  | {
      readonly op: 'addAudioPlugin'
      readonly strip_id: string
      readonly slot: AudioPluginSlotCommand
      readonly index?: number | null
    }
  | {
      readonly op: 'removeAudioPlugin'
      readonly strip_id: string
      readonly slot_id: string
    }
  | {
      readonly op: 'bypassAudioPlugin'
      readonly strip_id: string
      readonly slot_id: string
      readonly bypassed: boolean
    }
  | {
      readonly op: 'setAudioPluginParam'
      readonly strip_id: string
      readonly slot_id: string
      readonly param_id: number
      readonly value: number
    }
  | {
      readonly op: 'reorderAudioPlugins'
      readonly strip_id: string
      readonly order: readonly string[]
    }
  | {
      readonly op: 'applyPointTrack'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly target: PointTrackBindTargetCommand
      readonly track: PointTrackSourceCommand
      readonly timeline_frames?: boolean
    }
  | {
      readonly op: 'applyPlanarTrack'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly curve: PlanarTrackCurve
      readonly rect_origin?: readonly [number, number] | null
      readonly rect_size?: readonly [number, number] | null
      readonly timeline_frames?: boolean
    }
  | {
      readonly op: 'applyMaskTrack'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly curve: MaskTrackCurve
      readonly timeline_frames?: boolean
    }
  | {
      readonly op: 'addTextAnimator'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly animator_id: string
      readonly name: string
    }
  | {
      readonly op: 'removeTextAnimator'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly animator_id: string
    }
  | {
      readonly op: 'setTextAnimators'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly animators: readonly TextAnimatorSpecCommand[]
    }
  | {
      readonly op: 'setTextPath'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly path?: TextPathSpecCommand | null
    }
  | {
      readonly op: 'setLayer3d'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly is_3d: boolean
      readonly collapse_transformations?: boolean | null
    }
  | {
      readonly op: 'setTransform3d'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly patch: Transform3dPatchCommand
    }
  | {
      readonly op: 'addCamera'
      readonly composition_id?: string | null
      readonly id: string
      readonly name?: string | null
      readonly track_id?: string | null
      readonly from?: number
      readonly duration_in_frames: number
      readonly mode?: string | null
      readonly position?: readonly [number, number, number] | null
      readonly point_of_interest?: readonly [number, number, number] | null
      readonly focal_length_mm?: number | null
      readonly dof?: CameraDofPatchCommand | null
    }
  | {
      readonly op: 'updateCamera'
      readonly composition_id?: string | null
      readonly camera_id: string
      readonly patch: Camera3dPatchCommand
    }
  | {
      readonly op: 'addNull3d'
      readonly composition_id?: string | null
      readonly id: string
      readonly track_id: string
      readonly from?: number
      readonly duration_in_frames: number
      readonly position?: readonly [number, number, number] | null
      readonly rotation?: readonly [number, number, number] | null
      readonly scale?: readonly [number, number, number] | null
    }
  | {
      readonly op: 'addLight3d'
      readonly composition_id?: string | null
      readonly id: string
      readonly name?: string | null
      readonly track_id?: string | null
      readonly from?: number
      readonly duration_in_frames: number
      readonly kind?: string | null
      readonly patch?: Light3dPatchCommand | null
    }
  | {
      readonly op: 'updateLight3d'
      readonly composition_id?: string | null
      readonly light_id: string
      readonly patch: Light3dPatchCommand
    }
  | {
      readonly op: 'removeLight3d'
      readonly composition_id?: string | null
      readonly light_id: string
    }
  | {
      readonly op: 'setExtrusion'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly extrusion?: ExtrusionSettingsSpecCommand | null
    }
  | {
      readonly op: 'addGltfModel'
      readonly composition_id?: string | null
      readonly id: string
      readonly track_id: string
      readonly from?: number
      readonly duration_in_frames: number
      readonly media_id: string
      readonly scale?: number | null
      readonly ibl_intensity?: number | null
      readonly casts_shadows?: boolean | null
      readonly receives_shadows?: boolean | null
      readonly position?: readonly [number, number, number] | null
      readonly rotation?: readonly [number, number, number] | null
    }
  | {
      readonly op: 'applyCameraSolve'
      readonly composition_id?: string | null
      readonly camera_id: string
      readonly camera_name?: string | null
      readonly track_id?: string | null
      readonly from?: number
      readonly duration_in_frames: number
      readonly focal_length_mm: number
      readonly film_size_mm?: number | null
      readonly zoom_px?: number | null
      readonly keyframes: readonly SolvedCameraKeyframeCommand[]
      readonly spawn_target?: GroundPlaneSpawnSpecCommand | null
      readonly timeline_frames?: boolean
    }
  | {
      readonly op: 'createMulticamSequence'
      readonly composition_id?: string | null
      readonly sequence_id: string
      readonly item_id: string
      readonly track_id: string
      readonly name?: string
      readonly from: number
      readonly duration_in_frames: number
      readonly angles: readonly MulticamAngleCommand[]
      readonly audio_mode?: MulticamAudioModeCommand
      readonly sync_method?: MulticamSyncMethodName
      readonly active_angle?: number
      readonly replace_item_ids?: readonly string[]
    }
  | {
      readonly op: 'switchMulticamAngle'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly timeline_frame: number
      readonly angle_index?: number | null
      readonly roll_cut_index?: number | null
      readonly audio_mode?: MulticamAudioModeCommand | null
    }
  | {
      readonly op: 'flattenMulticam'
      readonly composition_id?: string | null
      readonly item_id: string
      readonly video_track_id?: string | null
      readonly audio_track_id?: string | null
      readonly id_prefix?: string | null
    }
  | {
      readonly op: 'batch'
      readonly composition_id?: string | null
      readonly cross_scope?: boolean
      readonly commands: readonly EditorCommand[]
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
      readonly op: 'upsertItems'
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
  'applyJsonPatch',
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
  'upsertItems',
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

export type EqBandTypeName = 'low-shelf' | 'peaking' | 'high-shelf' | 'high-pass' | 'low-pass' | 'notch'

export type DspProcessorKindName =
  | 'voiceIsolation'
  | 'noiseGate'
  | 'deEsser'
  | 'parametricEq'
  | 'compressor'
  | 'loudnessNormalizer'
  | 'limiter'

export interface VoiceIsolationConfigCommand {
  readonly enabled?: boolean
  readonly amount?: number
}

export interface ParametricEqBandConfigCommand {
  readonly enabled?: boolean
  readonly kind?: EqBandTypeName
  readonly freqHz?: number
  readonly gainDb?: number
  readonly q?: number
}

export interface ParametricEqConfigCommand {
  readonly enabled?: boolean
  readonly outputGainDb?: number
  readonly bands?: readonly ParametricEqBandConfigCommand[]
}

export interface CompressorConfigCommand {
  readonly enabled?: boolean
  readonly thresholdDb?: number
  readonly ratio?: number
  readonly attackMs?: number
  readonly releaseMs?: number
  readonly kneeDb?: number
  readonly makeupGainDb?: number
  readonly sidechainStripId?: string | null
}

export interface LimiterConfigCommand {
  readonly enabled?: boolean
  readonly ceilingDbtp?: number
  readonly releaseMs?: number
  readonly lookaheadMs?: number
}

export interface NoiseGateConfigCommand {
  readonly enabled?: boolean
  readonly thresholdDb?: number
  readonly rangeDb?: number
  readonly attackMs?: number
  readonly holdMs?: number
  readonly releaseMs?: number
  readonly hysteresisDb?: number
}

export interface DeEsserConfigCommand {
  readonly enabled?: boolean
  readonly frequencyHz?: number
  readonly q?: number
  readonly thresholdDb?: number
  readonly maxReductionDb?: number
  readonly attackMs?: number
  readonly releaseMs?: number
}

export interface LoudnessNormalizerConfigCommand {
  readonly enabled?: boolean
  readonly targetLufs?: number
  readonly truePeakLimitDbtp?: number
  readonly measuredLufs?: number | null
  readonly measuredTruePeakDbtp?: number | null
}

export interface ChannelStripDspCommand {
  readonly bypass?: boolean
  readonly order?: readonly DspProcessorKindName[]
  readonly voiceIsolation?: VoiceIsolationConfigCommand
  readonly parametricEq?: ParametricEqConfigCommand
  readonly compressor?: CompressorConfigCommand
  readonly limiter?: LimiterConfigCommand
  readonly noiseGate?: NoiseGateConfigCommand
  readonly deEsser?: DeEsserConfigCommand
  readonly loudnessNormalizer?: LoudnessNormalizerConfigCommand
}

export interface ChannelStripDspPatchCommand {
  readonly bypass?: boolean
  readonly order?: readonly DspProcessorKindName[]
  readonly voiceIsolation?: VoiceIsolationConfigCommand
  readonly parametricEq?: ParametricEqConfigCommand
  readonly compressor?: CompressorConfigCommand
  readonly limiter?: LimiterConfigCommand
  readonly noiseGate?: NoiseGateConfigCommand
  readonly deEsser?: DeEsserConfigCommand
  readonly loudnessNormalizer?: LoudnessNormalizerConfigCommand
}

export type AudioPluginFormatName = 'clap' | 'vst3' | 'audioUnit' | 'builtinTest'

export interface AudioPluginSlotCommand {
  readonly id: string
  readonly pluginId: string
  readonly name: string
  readonly format: AudioPluginFormatName
  readonly path?: string
  readonly bypassed?: boolean
  readonly reportedLatencySamples?: number
  readonly parameters?: Readonly<Record<string, number>>
}

export type TrackDirectionName = 'forward' | 'backward' | 'bidirectional'

export interface PointTrackConfigCommand {
  readonly patternRadius: number
  readonly searchRadius: number
  readonly pyramidLevels: number
  readonly maxIterations: number
  readonly minConfidence: number
  readonly forwardBackwardThreshold: number
  readonly updateTemplate: boolean
}

export interface TrackPointSample {
  readonly frame: number
  readonly position: readonly [number, number]
  readonly confidence: number
  readonly occluded: boolean
}

export interface PointTrackCurve {
  readonly referenceFrame: number
  readonly referencePosition: readonly [number, number]
  readonly samples: readonly TrackPointSample[]
}

export interface TwoPointSample {
  readonly frame: number
  readonly translation: readonly [number, number]
  readonly scale: number
  readonly rotationDeg: number
  readonly pointA: TrackPointSample
  readonly pointB: TrackPointSample
  readonly confidence: number
}

export interface TwoPointTrackCurve {
  readonly referenceFrame: number
  readonly samples: readonly TwoPointSample[]
}

export type PointTrackSourceCommand =
  | ({ readonly source: 'single' } & PointTrackCurve)
  | ({ readonly source: 'twoPoint' } & TwoPointTrackCurve)

export type PointTrackBindTargetCommand =
  | {
      readonly kind: 'transform'
      readonly applyPosition?: boolean
      readonly applyScale?: boolean
      readonly applyRotation?: boolean
      readonly offset?: readonly [number, number]
    }
  | {
      readonly kind: 'stabilize'
      readonly stabilizePosition?: boolean
      readonly stabilizeScale?: boolean
      readonly stabilizeRotation?: boolean
    }
  | {
      readonly kind: 'effectPoint'
      readonly gpuEffectType: string
      readonly effectId: string
      readonly paramX: string
      readonly paramY: string
      readonly normalizeWidth?: number | null
      readonly normalizeHeight?: number | null
    }

export interface PlanarTrackConfigCommand {
  readonly pyramidLevels: number
  readonly gridCols: number
  readonly gridRows: number
  readonly maxIcIterations: number
  readonly ransacIterations: number
  readonly ransacThresholdPx: number
  readonly minConfidence: number
}

export type PlanarQuad = readonly [
  readonly [number, number],
  readonly [number, number],
  readonly [number, number],
  readonly [number, number],
]

export interface PlanarTrackSample {
  readonly frame: number
  readonly quad: PlanarQuad
  readonly homography: readonly [number, number, number, number, number, number, number, number, number]
  readonly confidence: number
  readonly inlierRatio: number
  readonly occluded: boolean
}

export interface PlanarTrackCurve {
  readonly referenceFrame: number
  readonly referenceQuad: PlanarQuad
  readonly samples: readonly PlanarTrackSample[]
}

export interface TrackPathVertex {
  readonly position: readonly [number, number]
  readonly inHandle: readonly [number, number]
  readonly outHandle: readonly [number, number]
}

export interface MaskTrackSample {
  readonly frame: number
  readonly vertices: readonly TrackPathVertex[]
  readonly homography: readonly [number, number, number, number, number, number, number, number, number]
  readonly confidence: number
  readonly occluded: boolean
}

export interface MaskTrackCurve {
  readonly referenceFrame: number
  readonly width: number
  readonly height: number
  readonly samples: readonly MaskTrackSample[]
}

export interface TextPathVertexSpecCommand {
  readonly position: readonly [number, number]
  readonly inHandle?: readonly [number, number]
  readonly outHandle?: readonly [number, number]
}

export interface TextPathSpecCommand {
  readonly vertices: readonly TextPathVertexSpecCommand[]
  readonly closed?: boolean
  readonly reversed?: boolean
  readonly perpendicular?: boolean
  readonly forceAlignment?: boolean
  readonly firstMargin?: number
  readonly lastMargin?: number
}

export interface AnimatorPropertiesSpecCommand {
  readonly position?: readonly [number, number] | null
  readonly scale?: readonly [number, number] | null
  readonly rotation?: number | null
  readonly skew?: number | null
  readonly skewAxis?: number | null
  readonly tracking?: number | null
  readonly fillColor?: string | null
  readonly strokeColor?: string | null
  readonly opacity?: number | null
  readonly blur?: number | null
}

export type TextSelectorSpecCommand =
  | {
      readonly type: 'range'
      readonly id: string
      readonly mode?: string | null
      readonly basedOn?: string | null
      readonly units?: string | null
      readonly start?: number
      readonly end?: number
      readonly offset?: number
      readonly shape?: string | null
      readonly smoothness?: number
      readonly easeHigh?: number
      readonly easeLow?: number
      readonly randomizeOrder?: boolean
      readonly randomSeed?: number
      readonly amount?: number
    }
  | {
      readonly type: 'wiggly'
      readonly id: string
      readonly mode?: string | null
      readonly basedOn?: string | null
      readonly maxAmount?: number
      readonly minAmount?: number
      readonly wigglesPerSecond?: number
      readonly correlation?: number
      readonly temporalPhase?: number
      readonly spatialPhase?: number
      readonly lockDimensions?: boolean
      readonly randomSeed?: number
    }

export interface TextAnimatorSpecCommand {
  readonly id: string
  readonly name: string
  readonly enabled?: boolean
  readonly properties?: AnimatorPropertiesSpecCommand
  readonly selectors?: readonly TextSelectorSpecCommand[]
}

export interface Transform3dPatchCommand {
  readonly is3d?: boolean | null
  readonly position?: readonly [number, number, number] | null
  readonly scale?: readonly [number, number, number] | null
  readonly anchor?: readonly [number, number, number] | null
  readonly rotation?: readonly [number, number, number] | null
  readonly orientation?: readonly [number, number, number] | null
  readonly collapseTransformations?: boolean | null
}

export interface CameraDofPatchCommand {
  readonly enabled?: boolean | null
  readonly focusDistance?: number | null
  readonly aperture?: number | null
  readonly blurLevel?: number | null
  readonly fStop?: number | null
}

export interface Camera3dPatchCommand {
  readonly name?: string | null
  readonly mode?: string | null
  readonly from?: number | null
  readonly durationInFrames?: number | null
  readonly position?: readonly [number, number, number] | null
  readonly pointOfInterest?: readonly [number, number, number] | null
  readonly orientation?: readonly [number, number, number] | null
  readonly rotation?: readonly [number, number, number] | null
  readonly focalLengthMm?: number | null
  readonly filmSizeMm?: number | null
  readonly zoomPx?: number | null
  readonly nearPlane?: number | null
  readonly farPlane?: number | null
  readonly dof?: CameraDofPatchCommand | null
  readonly parentId?: string | null
  readonly enabled?: boolean | null
}

export interface Light3dPatchCommand {
  readonly name?: string | null
  readonly kind?: string | null
  readonly from?: number | null
  readonly durationInFrames?: number | null
  readonly color?: readonly [number, number, number] | null
  readonly intensity?: number | null
  readonly falloff?: string | null
  readonly radius?: number | null
  readonly falloffDistance?: number | null
  readonly coneAngleDeg?: number | null
  readonly coneFeather?: number | null
  readonly castsShadows?: boolean | null
  readonly shadowDarkness?: number | null
  readonly shadowDiffusion?: number | null
  readonly shadowBias?: number | null
  readonly position?: readonly [number, number, number] | null
  readonly target?: readonly [number, number, number] | null
  readonly direction?: readonly [number, number, number] | null
  readonly parentId?: string | null
  readonly enabled?: boolean | null
}

export interface ExtrusionMaterialSpecCommand {
  readonly baseColor?: readonly [number, number, number, number] | null
  readonly metallic?: number | null
  readonly roughness?: number | null
  readonly emissive?: readonly [number, number, number] | null
  readonly castsShadows?: boolean | null
  readonly receivesShadows?: boolean | null
}

export interface ExtrusionSettingsSpecCommand {
  readonly depth?: number | null
  readonly bevelStyle?: string | null
  readonly bevelDepth?: number | null
  readonly bevelSegments?: number | null
  readonly frontMaterial?: ExtrusionMaterialSpecCommand | null
  readonly bevelMaterial?: ExtrusionMaterialSpecCommand | null
  readonly sideMaterial?: ExtrusionMaterialSpecCommand | null
}

export interface SolvedCameraKeyframeCommand {
  readonly frame: number
  readonly position: readonly [number, number, number]
  readonly orientation: readonly [number, number, number]
  readonly zoomPx?: number | null
}

export type GroundPlaneSpawnKindCommand =
  | { readonly kind: 'null' }
  | {
      readonly kind: 'text'
      readonly text?: string
      readonly fontSize?: number
      readonly fontFamily?: string
    }
  | {
      readonly kind: 'shadowCatcher'
      readonly width?: number
      readonly height?: number
      readonly opacity?: number
    }

export interface GroundPlaneSpawnSpecCommand {
  readonly id: string
  readonly trackId?: string | null
  readonly kind: GroundPlaneSpawnKindCommand
  readonly position: readonly [number, number, number]
  readonly orientation: readonly [number, number, number]
  readonly scale?: readonly [number, number, number]
}

export type MulticamAudioModeCommand =
  | { readonly mode: 'followVideo' }
  | { readonly mode: 'lockedAngle'; readonly angleIndex: number }

export type MulticamSyncMethodName = 'audio' | 'timecode' | 'manual'

export interface MulticamAngleCommand {
  readonly angleIndex: number
  readonly label: string
  readonly mediaId: string
  readonly syncOffsetFrames?: number
  readonly sourceStartFrames?: number
  readonly sourceDurationFrames?: number | null
  readonly sourceFps?: number | null
  readonly audioEnabled?: boolean
  readonly confidence?: number | null
}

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

export interface SplitCutCommand {
  readonly itemId: string
  readonly frame: number
  readonly newItemId?: string
}

export interface AttachedCaptionCommand {
  readonly captionId: string
  readonly clipId: string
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

export type SessionErrorKind =
  | 'engine_refusal'
  | 'revision_conflict'
  | 'projection'
  | 'transport_timeout'
  | 'worker_exited'

/**
 * Strips Electron's `Error invoking remote method '<channel>': ` wrapper and leading error class
 * prefixes so user-facing refusal notices show only the engine's sentence.
 */
export function stripSessionErrorPrefix(error: unknown): string {
  const raw = error instanceof Error ? error.message : String(error)
  return raw
    .replace(
      /^(?:(?:EngineRefusalError|RevisionConflictError|TransportTimeoutError|WorkerExitedError|ProjectionError|Error):\s*)+/,
      '',
    )
    .replace(/^Error invoking remote method '[^']*':\s*/, '')
    .replace(
      /^(?:(?:EngineRefusalError|RevisionConflictError|TransportTimeoutError|WorkerExitedError|ProjectionError|Error):\s*)+/,
      '',
    )
    .trim()
}

/** The engine session itself rejected the project or command (validation / reader / invariant refusal). */
export class EngineRefusalError extends Error {
  readonly kind = 'engine_refusal' as const

  constructor(message: string, options?: ErrorOptions) {
    super(message, options)
    this.name = 'EngineRefusalError'
  }
}

/** Optimistic concurrency rejection: Rust Session revision advanced past `expected`. */
export class RevisionConflictError extends Error {
  readonly kind = 'revision_conflict' as const
  readonly expected?: number
  readonly actual?: number

  constructor(message: string, options?: ErrorOptions & { expected?: number; actual?: number }) {
    super(message, options)
    this.name = 'RevisionConflictError'
    this.expected = options?.expected
    this.actual = options?.actual
  }
}

/** The engine applied the command, but projecting the canonical JSON into UI stores threw. */
export class ProjectionError extends Error {
  readonly kind = 'projection' as const

  constructor(message: string, options?: ErrorOptions) {
    super(message, options)
    this.name = 'ProjectionError'
  }
}

/** The worker RPC timed out; the engine may still have applied or opened the session. */
export class TransportTimeoutError extends Error {
  readonly kind = 'transport_timeout' as const
  readonly operation?: string
  readonly timeoutMs?: number

  constructor(message: string, options?: ErrorOptions & { operation?: string; timeoutMs?: number }) {
    super(message, options)
    this.name = 'TransportTimeoutError'
    this.operation = options?.operation
    this.timeoutMs = options?.timeoutMs
  }
}

/** The engine worker exited, is not running, or its IPC channel closed while a request was in flight. */
export class WorkerExitedError extends Error {
  readonly kind = 'worker_exited' as const
  readonly exitCode?: number

  constructor(message: string, options?: ErrorOptions & { exitCode?: number }) {
    super(message, options)
    this.name = 'WorkerExitedError'
    this.exitCode = options?.exitCode
  }
}

export type SessionError =
  | EngineRefusalError
  | RevisionConflictError
  | ProjectionError
  | TransportTimeoutError
  | WorkerExitedError

export function isTransportSessionError(
  error: unknown,
): error is TransportTimeoutError | WorkerExitedError {
  return error instanceof TransportTimeoutError || error instanceof WorkerExitedError
}

export function isRevisionConflictError(error: unknown): error is RevisionConflictError {
  return error instanceof RevisionConflictError
}

const REVISION_CONFLICT_RE = /revision conflict:\s*expected\s+(\d+),\s*(?:actual|found)\s+(\d+)/i

/**
 * Classifies an error from a session bridge call (including errors stringified across Electron IPC)
 * into a typed `SessionError` subclass.
 */
export function classifySessionError(error: unknown): SessionError {
  if (
    error instanceof EngineRefusalError ||
    error instanceof RevisionConflictError ||
    error instanceof ProjectionError ||
    error instanceof TransportTimeoutError ||
    error instanceof WorkerExitedError
  ) {
    return error
  }
  const raw = error instanceof Error ? error.message : String(error)
  const afterIpc = raw.replace(/^Error invoking remote method '[^']*':\s*/, '').trim()
  const clean = stripSessionErrorPrefix(error)
  const options: ErrorOptions | undefined = error instanceof Error ? { cause: error } : undefined

  if (/^TransportTimeoutError:\s*/.test(afterIpc) || /engine worker timed out/i.test(afterIpc)) {
    return new TransportTimeoutError(clean, options)
  }
  if (
    /^WorkerExitedError:\s*/.test(afterIpc) ||
    /engine worker exited|engine worker is not running|EngineHost is shutting down|channel closed/i.test(
      afterIpc,
    )
  ) {
    return new WorkerExitedError(clean, options)
  }
  if (/^ProjectionError:\s*/.test(afterIpc)) {
    return new ProjectionError(clean, options)
  }
  const conflictMatch = REVISION_CONFLICT_RE.exec(clean)
  if (/^RevisionConflictError:\s*/.test(afterIpc) || conflictMatch !== null) {
    const expected = conflictMatch ? Number(conflictMatch[1]) : undefined
    const actual = conflictMatch ? Number(conflictMatch[2]) : undefined
    return new RevisionConflictError(clean, { ...options, expected, actual })
  }
  return new EngineRefusalError(clean, options)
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
