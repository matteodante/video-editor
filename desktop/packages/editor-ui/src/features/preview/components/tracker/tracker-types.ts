export type TrackerMode = 'point' | 'two-point' | 'planar' | 'mask'

export type TrackerBindTarget = 'transform' | 'stabilize' | 'corner-pin' | 'mask-path'

export type TrackerDirection = 'forward' | 'backward' | 'bidirectional'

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

export interface TrackPathVertexPayload {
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

export function quadToTuple(
  quad: PlanarQuad,
): [[number, number], [number, number], [number, number], [number, number]] {
  return [quad.topLeft, quad.topRight, quad.bottomRight, quad.bottomLeft]
}

export function buildApplyPointTrackCommand(params: {
  itemId: string
  compositionId?: string | null
  target: 'transform' | 'stabilize'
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
      params.target === 'stabilize'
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
