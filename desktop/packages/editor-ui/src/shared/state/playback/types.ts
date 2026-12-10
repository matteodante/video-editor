import type { AudioEqSettings } from '@/types/audio'

export interface CaptureOptions {
  width?: number
  height?: number
  quality?: number
  format?: 'image/jpeg' | 'image/png' | 'image/webp'
  fullResolution?: boolean
  fresh?: boolean
  preferRenderedFrame?: boolean
}

export type PreviewQuality = 1 | 0.5 | 0.33 | 0.25
export type PlaybackTransportMode = 'normal' | 'shuttle'
export interface PlaybackScrubResumeTransport {
  playbackRate: number
  transportMode: PlaybackTransportMode
}

export interface PlaybackState {
  currentFrame: number
  currentFrameEpoch: number
  isPlaying: boolean
  playbackRate: number
  transportMode: PlaybackTransportMode
  playbackScrubResumeTransport: PlaybackScrubResumeTransport | null
  loop: boolean
  volume: number
  muted: boolean
  masterBusDb: number
  busAudioEq?: AudioEqSettings
  zoom: number
  previewFrame: number | null
  previewFrameEpoch: number
  frameUpdateEpoch: number
  previewItemId: string | null
  useProxy: boolean
  previewQuality: PreviewQuality
  /** The viewer shows the project's HDR view (Rec.2100 PQ) instead of its SDR view. */
  hdrView: boolean
  compositionVisualFrozen: boolean
}

export interface PlaybackActions {
  setCurrentFrame: (frame: number) => void
  setScrubFrame: (frame: number, itemId?: string | null) => void
  finishScrub: (frame: number) => void
  beginPlaybackScrub: () => void
  resumePlaybackAfterScrub: () => void
  cancelPlaybackScrubResume: () => void
  play: () => void
  pause: () => void
  togglePlayPause: () => void
  shuttleForward: () => void
  shuttleReverse: () => void
  setPlaybackRate: (rate: number) => void
  toggleLoop: () => void
  setVolume: (volume: number) => void
  toggleMute: () => void
  setMuted: (muted: boolean) => void
  setMasterBusDb: (db: number) => void
  setBusAudioEq: (eq: AudioEqSettings | undefined) => void
  setZoom: (zoom: number) => void
  setPreviewFrame: (frame: number | null, itemId?: string | null) => void
  toggleUseProxy: () => void
  setPreviewQuality: (quality: PreviewQuality) => void
  toggleHdrView: () => void
  setCompositionVisualFrozen: (frozen: boolean) => void
}
