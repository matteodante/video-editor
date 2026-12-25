import type {
  MaskTrackCurve,
  PlanarTrackCurve,
  PointTrackCurve,
  TwoPointTrackCurve,
} from '@editor/host-bridge'
import type { TimelineItem } from '@/types/timeline'

export interface Size2D {
  readonly width: number
  readonly height: number
}

/** Placement of a clip's image rectangle in canvas pixels (`[0..canvasW, 0..canvasH]`). */
export interface TrackerClipPlacement {
  readonly centerX: number
  readonly centerY: number
  readonly width: number
  readonly height: number
  readonly rotationDeg: number
  readonly flipHorizontal: boolean
  readonly flipVertical: boolean
}

/**
 * Resolves where `item`'s image box sits on the canvas (matching `resolve_transform` defaults:
 * centered at `(canvasW/2 + x, canvasH/2 + y)` with aspect-fitted source size when `width`/`height`
 * are omitted).
 */
export function resolveTrackerClipPlacement(
  item: TimelineItem,
  canvas: Size2D,
  sourceSize: Size2D,
): TrackerClipPlacement {
  const cw = Math.max(1, canvas.width)
  const ch = Math.max(1, canvas.height)
  const sw = Math.max(1, sourceSize.width)
  const sh = Math.max(1, sourceSize.height)
  const t = item.transform

  let width = t?.width
  let height = t?.height
  if (width === undefined || height === undefined) {
    const scale = Math.min(cw / sw, ch / sh)
    width = width ?? sw * scale
    height = height ?? sh * scale
  }
  return {
    centerX: cw * 0.5 + (t?.x ?? 0),
    centerY: ch * 0.5 + (t?.y ?? 0),
    width: Math.max(1, width),
    height: Math.max(1, height),
    rotationDeg: t?.rotation ?? 0,
    flipHorizontal: Boolean(t?.flipHorizontal),
    flipVertical: Boolean(t?.flipVertical),
  }
}

/** Maps a canvas pixel coordinate to the clip's native source pixel coordinate. */
export function canvasPointToSourcePoint(
  point: readonly [number, number],
  placement: TrackerClipPlacement,
  sourceSize: Size2D,
): [number, number] {
  const dx = point[0] - placement.centerX
  const dy = point[1] - placement.centerY
  const rad = (-placement.rotationDeg * Math.PI) / 180
  const cos = Math.cos(rad)
  const sin = Math.sin(rad)
  let lx = dx * cos - dy * sin
  let ly = dx * sin + dy * cos
  if (placement.flipHorizontal) lx = -lx
  if (placement.flipVertical) ly = -ly
  const u = lx / placement.width + 0.5
  const v = ly / placement.height + 0.5
  return [u * sourceSize.width, v * sourceSize.height]
}

/** Inverse of `canvasPointToSourcePoint`: maps a native source pixel back to canvas pixels. */
export function sourcePointToCanvasPoint(
  point: readonly [number, number],
  placement: TrackerClipPlacement,
  sourceSize: Size2D,
): [number, number] {
  const sw = Math.max(1, sourceSize.width)
  const sh = Math.max(1, sourceSize.height)
  let lx = (point[0] / sw - 0.5) * placement.width
  let ly = (point[1] / sh - 0.5) * placement.height
  if (placement.flipHorizontal) lx = -lx
  if (placement.flipVertical) ly = -ly
  const rad = (placement.rotationDeg * Math.PI) / 180
  const cos = Math.cos(rad)
  const sin = Math.sin(rad)
  return [
    placement.centerX + (lx * cos - ly * sin),
    placement.centerY + (lx * sin + ly * cos),
  ]
}

/** Scales a pixel radius (pattern/search box) from canvas pixels into native source pixels. */
export function canvasRadiusToSourceRadius(
  radiusPx: number,
  placement: TrackerClipPlacement,
  sourceSize: Size2D,
): number {
  const sx = sourceSize.width / Math.max(1, placement.width)
  const sy = sourceSize.height / Math.max(1, placement.height)
  return Math.max(1, Math.round(radiusPx * ((sx + sy) * 0.5)))
}

export function mapPointCurveToCanvas(
  curve: PointTrackCurve | TwoPointTrackCurve,
  placement: TrackerClipPlacement,
  sourceSize: Size2D,
): PointTrackCurve | TwoPointTrackCurve {
  const pt = (p: readonly [number, number]) => sourcePointToCanvasPoint(p, placement, sourceSize)
  if (!('referencePosition' in curve)) {
    const refSample =
      curve.samples.find((s) => s.frame === curve.referenceFrame) ?? curve.samples[0]
    const refA = refSample ? pt(refSample.pointA.position) : ([0, 0] as [number, number])
    const refB = refSample ? pt(refSample.pointB.position) : ([0, 0] as [number, number])
    const refMidX = 0.5 * (refA[0] + refB[0])
    const refMidY = 0.5 * (refA[1] + refB[1])
    return {
      ...curve,
      samples: curve.samples.map((s) => {
        const a = pt(s.pointA.position)
        const b = pt(s.pointB.position)
        const midX = 0.5 * (a[0] + b[0])
        const midY = 0.5 * (a[1] + b[1])
        return {
          ...s,
          translation: [midX - refMidX, midY - refMidY] as const,
          pointA: { ...s.pointA, position: a },
          pointB: { ...s.pointB, position: b },
        }
      }),
    }
  }
  return {
    ...curve,
    referencePosition: pt(curve.referencePosition),
    samples: curve.samples.map((s) => ({
      ...s,
      position: pt(s.position),
    })),
  }
}

export function mapPlanarCurveToCanvas(
  curve: PlanarTrackCurve,
  placement: TrackerClipPlacement,
  sourceSize: Size2D,
): PlanarTrackCurve {
  const pt = (p: readonly [number, number]) => sourcePointToCanvasPoint(p, placement, sourceSize)
  const mapQuad = (
    q: readonly [
      readonly [number, number],
      readonly [number, number],
      readonly [number, number],
      readonly [number, number],
    ],
  ): [[number, number], [number, number], [number, number], [number, number]] => [
    pt(q[0]),
    pt(q[1]),
    pt(q[2]),
    pt(q[3]),
  ]
  return {
    ...curve,
    referenceQuad: mapQuad(curve.referenceQuad),
    samples: curve.samples.map((s) => ({
      ...s,
      quad: mapQuad(s.quad),
    })),
  }
}

export function mapMaskCurveToCanvas(
  curve: MaskTrackCurve,
  placement: TrackerClipPlacement,
  sourceSize: Size2D,
): MaskTrackCurve {
  const pt = (p: readonly [number, number]) => sourcePointToCanvasPoint(p, placement, sourceSize)
  const vec = (
    base: readonly [number, number],
    delta: readonly [number, number],
  ): [number, number] => {
    const a = pt(base)
    const b = pt([base[0] + delta[0], base[1] + delta[1]])
    return [b[0] - a[0], b[1] - a[1]]
  }
  return {
    ...curve,
    samples: curve.samples.map((s) => ({
      ...s,
      vertices: s.vertices.map((v) => ({
        position: pt(v.position),
        inHandle: vec(v.position, v.inHandle),
        outHandle: vec(v.position, v.outHandle),
      })),
    })),
  }
}
