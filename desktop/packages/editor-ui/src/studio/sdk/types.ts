/** Minimal shared types for internal studio helpers (`smooth-edit`, `beats`, `stabilization`). */

export type ClipId = string

export type Frame = number

export type TimelineContext =
  | { kind: 'main' }
  | { kind: 'composition'; id: string; name: string }

export type EntityKind =
  | 'clip'
  | 'track'
  | 'transition'
  | 'keyframe'
  | 'marker'
  | 'effect'
  | 'media'
  | 'subclip'
  | 'project'
  | 'range'

export interface EntityRef {
  kind: EntityKind
  id: string
  clip?: ClipId
}

export type StudioErrorCode =
  | 'INVALID_ARGUMENT'
  | 'NOT_FOUND'
  | 'CONFLICT'
  | 'UNSUPPORTED'
  | 'MEDIA_UNAVAILABLE'
  | 'EXPORT_FAILED'
  | 'INTERNAL'

export interface StudioErrorJson {
  name: 'StudioError'
  code: StudioErrorCode
  message: string
  argument?: string
  valid?: readonly string[]
  entity?: EntityRef
  hint?: string
}

export interface ClipBeats {
  beats: Frame[]
  bars: Frame[]
  strengths?: number[]
}

export interface StabilizationPatch {
  smoothness?: number
  fov?: number
  horizonLockPercent?: number
  horizonLockRoll?: number
  adaptiveZoomSeconds?: number
  framingX?: number
  framingY?: number
  keepFullFrame?: boolean
}

export interface SmoothEditTimelineOptions {
  songId?: ClipId
  bars?: 1 | 2 | 4
  crossfade?: boolean
}

export interface SmoothEditTimelineResult {
  songId: ClipId
  bars: number
  beats: number
  firstDownbeat: Frame
  shots: Array<{ clipId: ClipId; from: Frame; durationInFrames: Frame }>
  crossfades: number
  tooShort: ClipId[]
  unsupported: ClipId[]
  afterSong: ClipId[]
}
