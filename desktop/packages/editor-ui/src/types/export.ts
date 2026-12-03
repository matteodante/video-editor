import type { AudioEqSettings } from './audio'
import type { TimelineTrack } from './timeline'
import type { Transition } from './transition'
import type { ItemKeyframes } from './keyframe'

export type ExportMode = 'video' | 'audio'

export type VideoContainer = 'mp4' | 'mov' | 'webm' | 'mkv'
export type AudioContainer = 'mp3' | 'aac' | 'wav'

export type VideoRateControl = 'auto' | 'variable' | 'constant'

export interface SourceVideoEncodingInfo {
  bitrate: number
  fps: number
  codec: string
}

export type SubtitleExportMode = 'off' | 'burn' | 'sidecar' | 'embedded'

export interface ExportSettings {
  codec: 'h264' | 'h265' | 'vp8' | 'vp9' | 'av1' | 'prores'
  quality: 'low' | 'medium' | 'high' | 'ultra'
  resolution: { width: number; height: number }
  rateControl?: VideoRateControl
  videoBitrate?: number
  sourceVideo?: SourceVideoEncodingInfo
  smartCopy?: boolean
  audioBitrate?: string
  proResProfile?: 'proxy' | 'light' | 'standard' | 'hq' | '4444' | '4444-xq'
}

export interface ExtendedExportSettings extends ExportSettings {
  mode: ExportMode
  videoContainer?: VideoContainer
  audioContainer?: AudioContainer
  subtitleMode?: SubtitleExportMode
  renderWholeProject?: boolean
}

export interface CompositionInputProps {
  fps: number
  durationInFrames?: number
  width?: number
  height?: number
  tracks: TimelineTrack[]
  transitions?: Transition[]
  backgroundColor?: string
  keyframes?: ItemKeyframes[]
  busAudioEq?: AudioEqSettings
  masterBusDb?: number
}
