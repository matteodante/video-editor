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

export type VfxScene3dEditorCommand =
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
