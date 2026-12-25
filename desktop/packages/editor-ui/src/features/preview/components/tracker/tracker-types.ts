export type TrackerMode = 'point' | 'two-point' | 'planar' | 'mask'

export type TrackerBindTarget =
  | 'transform'
  | 'stabilize'
  | 'corner-pin'
  | 'mask-path'
  | 'effect-point'

export type TrackerDirection = 'forward' | 'backward' | 'bidirectional'

export interface TrackerEffectOption {
  readonly id: string
  readonly gpuEffectType: string
  readonly label: string
  readonly paramX: string
  readonly paramY: string
}

export interface PointTrackSettings {
  readonly patternRadius: number
  readonly searchRadius: number
  readonly pyramidLevels: number
  readonly maxIterations: number
  readonly minConfidence: number
  readonly forwardBackwardThreshold: number
  readonly updateTemplate: boolean
}

export interface PlanarTrackSettings {
  readonly pyramidLevels: number
  readonly gridCols: number
  readonly gridRows: number
  readonly maxIcIterations: number
  readonly ransacIterations: number
  readonly ransacThresholdPx: number
  readonly minConfidence: number
}

/** Limits match Rust `editor-engine/src/tracker.rs` clamps. */
export const POINT_TRACK_LIMITS = {
  patternRadius: { min: 4, max: 16, step: 1 },
  searchRadius: { min: 4, max: 128, step: 2 },
  pyramidLevels: { min: 1, max: 6, step: 1 },
  maxIterations: { min: 4, max: 40, step: 1 },
  minConfidence: { min: 0, max: 1, step: 0.05 },
  forwardBackwardThreshold: { min: 0.1, max: 20, step: 0.1 },
} as const

export const PLANAR_TRACK_LIMITS = {
  pyramidLevels: { min: 1, max: 6, step: 1 },
  gridCols: { min: 3, max: 10, step: 1 },
  gridRows: { min: 3, max: 10, step: 1 },
  maxIcIterations: { min: 4, max: 30, step: 1 },
  ransacIterations: { min: 16, max: 512, step: 16 },
  ransacThresholdPx: { min: 0.5, max: 20, step: 0.5 },
  minConfidence: { min: 0, max: 1, step: 0.05 },
} as const

export const DEFAULT_POINT_TRACK_SETTINGS: PointTrackSettings = {
  patternRadius: 12,
  searchRadius: 32,
  pyramidLevels: 4,
  maxIterations: 20,
  minConfidence: 0.45,
  forwardBackwardThreshold: 1.5,
  updateTemplate: false,
}

export const DEFAULT_PLANAR_TRACK_SETTINGS: PlanarTrackSettings = {
  pyramidLevels: 4,
  gridCols: 6,
  gridRows: 6,
  maxIcIterations: 15,
  ransacIterations: 128,
  ransacThresholdPx: 2.0,
  minConfidence: 0.4,
}

function clampNum(v: number, lo: number, hi: number): number {
  return Number.isFinite(v) ? Math.min(hi, Math.max(lo, v)) : lo
}

export function normalizePointTrackSettings(
  next: PointTrackSettings,
): PointTrackSettings {
  const patternRadius = Math.round(
    clampNum(next.patternRadius, POINT_TRACK_LIMITS.patternRadius.min, POINT_TRACK_LIMITS.patternRadius.max),
  )
  const searchRadius = Math.max(
    patternRadius + 4,
    Math.round(
      clampNum(next.searchRadius, POINT_TRACK_LIMITS.searchRadius.min, POINT_TRACK_LIMITS.searchRadius.max),
    ),
  )
  return {
    patternRadius,
    searchRadius,
    pyramidLevels: Math.round(
      clampNum(next.pyramidLevels, POINT_TRACK_LIMITS.pyramidLevels.min, POINT_TRACK_LIMITS.pyramidLevels.max),
    ),
    maxIterations: Math.round(
      clampNum(next.maxIterations, POINT_TRACK_LIMITS.maxIterations.min, POINT_TRACK_LIMITS.maxIterations.max),
    ),
    minConfidence: clampNum(
      next.minConfidence,
      POINT_TRACK_LIMITS.minConfidence.min,
      POINT_TRACK_LIMITS.minConfidence.max,
    ),
    forwardBackwardThreshold: clampNum(
      next.forwardBackwardThreshold,
      POINT_TRACK_LIMITS.forwardBackwardThreshold.min,
      POINT_TRACK_LIMITS.forwardBackwardThreshold.max,
    ),
    updateTemplate: Boolean(next.updateTemplate),
  }
}

export function normalizePlanarTrackSettings(
  next: PlanarTrackSettings,
): PlanarTrackSettings {
  return {
    pyramidLevels: Math.round(
      clampNum(next.pyramidLevels, PLANAR_TRACK_LIMITS.pyramidLevels.min, PLANAR_TRACK_LIMITS.pyramidLevels.max),
    ),
    gridCols: Math.round(
      clampNum(next.gridCols, PLANAR_TRACK_LIMITS.gridCols.min, PLANAR_TRACK_LIMITS.gridCols.max),
    ),
    gridRows: Math.round(
      clampNum(next.gridRows, PLANAR_TRACK_LIMITS.gridRows.min, PLANAR_TRACK_LIMITS.gridRows.max),
    ),
    maxIcIterations: Math.round(
      clampNum(next.maxIcIterations, PLANAR_TRACK_LIMITS.maxIcIterations.min, PLANAR_TRACK_LIMITS.maxIcIterations.max),
    ),
    ransacIterations: Math.round(
      clampNum(next.ransacIterations, PLANAR_TRACK_LIMITS.ransacIterations.min, PLANAR_TRACK_LIMITS.ransacIterations.max),
    ),
    ransacThresholdPx: clampNum(
      next.ransacThresholdPx,
      PLANAR_TRACK_LIMITS.ransacThresholdPx.min,
      PLANAR_TRACK_LIMITS.ransacThresholdPx.max,
    ),
    minConfidence: clampNum(
      next.minConfidence,
      PLANAR_TRACK_LIMITS.minConfidence.min,
      PLANAR_TRACK_LIMITS.minConfidence.max,
    ),
  }
}

export type PlanarCornerKey = 'topLeft' | 'topRight' | 'bottomRight' | 'bottomLeft'

export interface PointTrackBox {
  center: [number, number]
  patternRadius: number
  searchRadius: number
}

export type PlanarQuad = Record<PlanarCornerKey, [number, number]>

export interface TrackerSampleSummary {
  frame: number
  confidence: number
  occluded: boolean
}

export interface PointTrackSamplePayload {
  frame: number
  position: [number, number]
  confidence: number
  occluded: boolean
}

export interface PlanarTrackSamplePayload {
  frame: number
  quad: [[number, number], [number, number], [number, number], [number, number]]
  homography: number[]
  confidence: number
  inlierRatio: number
  occluded: boolean
}

interface TrackPathVertexPayload {
  position: [number, number]
  inHandle: [number, number]
  outHandle: [number, number]
}

export interface MaskTrackSamplePayload {
  frame: number
  vertices: TrackPathVertexPayload[]
  homography: number[]
  confidence: number
  occluded: boolean
}

export const PLANAR_CORNER_KEYS: readonly PlanarCornerKey[] = [
  'topLeft',
  'topRight',
  'bottomRight',
  'bottomLeft',
] as const

function quadToTuple(
  quad: PlanarQuad,
): [[number, number], [number, number], [number, number], [number, number]] {
  return [quad.topLeft, quad.topRight, quad.bottomRight, quad.bottomLeft]
}

export function buildApplyPointTrackCommand(params: {
  itemId: string
  compositionId?: string | null
  target: 'transform' | 'stabilize' | 'effect-point'
  effectTarget?: {
    gpuEffectType: string
    effectId: string
    paramX: string
    paramY: string
    normalizeWidth: number
    normalizeHeight: number
  }
  referenceFrame: number
  referencePosition: [number, number]
  samples: PointTrackSamplePayload[]
  timelineFrames?: boolean
}) {
  return {
    op: 'applyPointTrack' as const,
    compositionId: params.compositionId ?? null,
    itemId: params.itemId,
    target:
      params.target === 'effect-point' && params.effectTarget
        ? {
            kind: 'effectPoint' as const,
            gpuEffectType: params.effectTarget.gpuEffectType,
            effectId: params.effectTarget.effectId,
            paramX: params.effectTarget.paramX,
            paramY: params.effectTarget.paramY,
            normalizeWidth: params.effectTarget.normalizeWidth,
            normalizeHeight: params.effectTarget.normalizeHeight,
          }
        : params.target === 'stabilize'
          ? {
              kind: 'stabilize' as const,
              stabilizePosition: true,
              stabilizeScale: false,
              stabilizeRotation: false,
            }
          : {
              kind: 'transform' as const,
              applyPosition: true,
              applyScale: false,
              applyRotation: false,
              offset: [0, 0] as [number, number],
            },
    track: {
      source: 'single' as const,
      referenceFrame: params.referenceFrame,
      referencePosition: params.referencePosition,
      samples: params.samples,
    },
    timelineFrames: params.timelineFrames ?? true,
  }
}

export function buildApplyPlanarTrackCommand(params: {
  itemId: string
  compositionId?: string | null
  referenceFrame: number
  referenceQuad: PlanarQuad
  samples: PlanarTrackSamplePayload[]
  timelineFrames?: boolean
}) {
  return {
    op: 'applyPlanarTrack' as const,
    compositionId: params.compositionId ?? null,
    itemId: params.itemId,
    curve: {
      referenceFrame: params.referenceFrame,
      referenceQuad: quadToTuple(params.referenceQuad),
      samples: params.samples,
    },
    timelineFrames: params.timelineFrames ?? true,
  }
}

export function buildApplyMaskTrackCommand(params: {
  itemId: string
  compositionId?: string | null
  referenceFrame: number
  width: number
  height: number
  samples: MaskTrackSamplePayload[]
  timelineFrames?: boolean
}) {
  return {
    op: 'applyMaskTrack' as const,
    compositionId: params.compositionId ?? null,
    itemId: params.itemId,
    curve: {
      referenceFrame: params.referenceFrame,
      width: params.width,
      height: params.height,
      samples: params.samples,
    },
    timelineFrames: params.timelineFrames ?? true,
  }
}
