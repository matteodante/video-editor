export type PuppetPinKind = 'position' | 'bend' | 'starch' | 'overlap'

export type WarpToolMode = 'puppet' | 'mesh-warp' | 'bezier-warp' | 'liquify'

export type LiquifyBrushKind =
  | 'push'
  | 'bloat'
  | 'pucker'
  | 'twirl-cw'
  | 'twirl-ccw'
  | 'reconstruct'

export interface PuppetPinItem {
  id: string
  name: string
  kind: PuppetPinKind
  /** Rest position in layer pixel space. */
  restPos: [number, number]
  /** Deformed target position (Position pin). */
  targetPos: [number, number]
  /** Local rotation in degrees (Bend pin). */
  rotationDeg: number
  /** Local scale multiplier (Bend pin). */
  scale: number
  /** Local stiffness weight (Starch pin). */
  starchAmount: number
  /** Influence radius in pixels (Starch pin). */
  starchExtent: number
  /** Signed front/back Z-depth (Overlap pin: positive = in front). */
  overlapDepth: number
  /** Influence radius in pixels (Overlap pin). */
  overlapExtent: number
}

export interface PuppetMeshPreview {
  vertices: [number, number][]
  triangles: [number, number, number][]
}

export interface PuppetMeshSettings {
  expansionPx: number
  density: number
  alphaThreshold: number
  showMesh: boolean
}

export interface MeshWarpControlPoint {
  position: [number, number]
  tangentRight: [number, number]
  tangentLeft: [number, number]
  tangentDown: [number, number]
  tangentUp: [number, number]
}

export interface MeshWarpGridState {
  rows: number
  cols: number
  points: MeshWarpControlPoint[]
}

export type BezierHandleKey =
  | 'topLeft'
  | 'topTangentLeft'
  | 'topTangentRight'
  | 'topRight'
  | 'rightTangentTop'
  | 'rightTangentBottom'
  | 'bottomRight'
  | 'bottomTangentRight'
  | 'bottomTangentLeft'
  | 'bottomLeft'
  | 'leftTangentBottom'
  | 'leftTangentTop'

export const BEZIER_HANDLE_KEYS: readonly BezierHandleKey[] = [
  'topLeft',
  'topTangentLeft',
  'topTangentRight',
  'topRight',
  'rightTangentTop',
  'rightTangentBottom',
  'bottomRight',
  'bottomTangentRight',
  'bottomTangentLeft',
  'bottomLeft',
  'leftTangentBottom',
  'leftTangentTop',
]

export type BezierWarpState = Record<BezierHandleKey, [number, number]>

export interface LiquifyStrokeItem {
  id: string
  brush: LiquifyBrushKind
  points: [number, number][]
  radius: number
  pressure: number
  feather: number
}

export interface LiquifyBrushSettings {
  brush: LiquifyBrushKind
  /** Normalized brush radius relative to layer height (`0.01..=0.6`). */
  radius: number
  /** Brush pressure (`0..=1`). */
  pressure: number
  /** Brush edge feather (`0..=1`). */
  feather: number
  /** Global distortion percentage (`0..=200`). */
  distortionPct: number
}

export const PUPPET_PIN_KINDS: readonly PuppetPinKind[] = [
  'position',
  'bend',
  'starch',
  'overlap',
]

export const LIQUIFY_BRUSHES: readonly LiquifyBrushKind[] = [
  'push',
  'bloat',
  'pucker',
  'twirl-cw',
  'twirl-ccw',
  'reconstruct',
]

export function createDefaultPuppetPin(
  kind: PuppetPinKind,
  pos: [number, number],
  index: number,
): PuppetPinItem {
  return {
    id: `pin-${kind}-${index}`,
    name: `${kind[0]?.toUpperCase() ?? 'P'}${kind.slice(1)} ${index}`,
    kind,
    restPos: [pos[0], pos[1]],
    targetPos: [pos[0], pos[1]],
    rotationDeg: 0,
    scale: 1,
    starchAmount: kind === 'starch' ? 2.0 : 0,
    starchExtent: 60,
    overlapDepth: kind === 'overlap' ? 5.0 : 0,
    overlapExtent: 80,
  }
}

export function createIdentityMeshWarpGrid(rows: number, cols: number): MeshWarpGridState {
  const r = Math.max(1, Math.min(16, Math.round(rows)))
  const c = Math.max(1, Math.min(16, Math.round(cols)))
  const du = 1 / c
  const dv = 1 / r
  const points: MeshWarpControlPoint[] = []
  for (let row = 0; row <= r; row += 1) {
    const v = row * dv
    for (let col = 0; col <= c; col += 1) {
      const u = col * du
      points.push({
        position: [u, v],
        tangentRight: [du / 3, 0],
        tangentLeft: [-du / 3, 0],
        tangentDown: [0, dv / 3],
        tangentUp: [0, -dv / 3],
      })
    }
  }
  return { rows: r, cols: c, points }
}

export function createIdentityBezierWarp(): BezierWarpState {
  const t1 = 1 / 3
  const t2 = 2 / 3
  return {
    topLeft: [0, 0],
    topTangentLeft: [t1, 0],
    topTangentRight: [t2, 0],
    topRight: [1, 0],
    rightTangentTop: [1, t1],
    rightTangentBottom: [1, t2],
    bottomRight: [1, 1],
    bottomTangentRight: [t2, 1],
    bottomTangentLeft: [t1, 1],
    bottomLeft: [0, 1],
    leftTangentBottom: [0, t2],
    leftTangentTop: [0, t1],
  }
}
