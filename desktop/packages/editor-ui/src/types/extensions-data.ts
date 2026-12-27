interface ShadowMark {
  x: number
  y: number
  sourceFrame: number
  radius: number
}

interface ShadowRange {
  startFrame: number
  endFrame: number
  credits: number
  jobId: string
  passJobId: string
}

export interface ShadowPiece {
  jobId: string
  path: string
  src?: string
  startFrame: number
  frames: number
  patch?: { width: number; height: number; origins: [number, number][] }
  availableUntil?: string
}

interface ShadowPendingRange {
  startFrame: number
  endFrame: number
}

type ShadowPendingState = 'unreachable' | 'repriced' | 'missing'

export interface ShadowPendingClean {
  attemptId: string
  uploadId: string
  jobId?: string
  startFrame: number
  frames: number
  ranges: ShadowPendingRange[]
  passJobId: string
  credits: number
  segments: {
    startSeconds: number
    endSeconds: number
    anchor: { timeSeconds: number; x: number; y: number; radius: number }
    trackJobIds?: string[]
  }[]
  startedAt: string
  state?: ShadowPendingState
  reservedCredits?: number
}

export interface ShadowRemoval {
  mark: ShadowMark
  ranges: ShadowRange[]
  pieces: ShadowPiece[]
  pending?: ShadowPendingClean[]
}

export interface StabilizationSettings {
  enabled: boolean
  method: string
  params: Record<string, number>
  fov: number
  horizonLockPercent: number
  horizonLockRoll: number
  adaptiveZoomSeconds: number
  framingX?: number
  framingY?: number
  lensProfile?: string
  keepFullFrame?: boolean
}
