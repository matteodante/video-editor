/**
 * Gizmo geometry over the matrices the engine returns (`session.scene3dLayout`), and the moves of
 * an inspection view, in Rust `editor-core::scene3d` conventions:
 * - Composition-centered world: +X right, +Y down, +Z into screen
 * - wgpu NDC: X in [-1, 1], Y in [-1, 1] (top = +1), Z in [0, 1]
 */

export type Vec3 = readonly [number, number, number]

/** Column-major 4x4 matrix (16 numbers). */
export type Mat4 = readonly number[]

export type CameraNodeMode = 'oneNode' | 'twoNode'

export type CameraViewPreset =
  | 'activeCamera'
  | 'top'
  | 'bottom'
  | 'front'
  | 'back'
  | 'left'
  | 'right'
  | 'customView1'
  | 'customView2'
  | 'customView3'

export type GizmoMode3D = 'translate' | 'rotate' | 'scale'

export type GizmoAxis3D = 'x' | 'y' | 'z'

/** What a drag in the picture does to the view, or to the camera when the view is the camera. */
export type ViewTool = 'look' | 'orbit' | 'pan' | 'dolly' | 'roll'

export interface Transform3DState {
  is3d: boolean
  collapseTransformations: boolean
  position: Vec3
  anchor: Vec3
  scale: Vec3
  rotation: Vec3
  orientation: Vec3
}

interface CameraDepthOfFieldState {
  enabled: boolean
  focusDistance: number
  aperture: number
  blurLevel: number
  fStop: number
}

export interface Camera3DState {
  id: string
  name: string
  from: number
  durationInFrames: number
  mode: CameraNodeMode
  position: Vec3
  pointOfInterest: Vec3
  orientation: Vec3
  rotation: Vec3
  focalLengthMm: number
  filmSizeMm: number
  /** Overrides the focal length when set; the lens in canvas pixels. */
  zoomPx: number | null
  nearPlane: number
  farPlane: number
  dof: CameraDepthOfFieldState
  enabled: boolean
}

export interface CustomCameraOrbit {
  yawDeg: number
  pitchDeg: number
  distance: number
  target: Vec3
}

export interface ProjectedPoint {
  x: number
  y: number
  ndcZ: number
}

export const CAMERA_VIEW_PRESETS: readonly CameraViewPreset[] = [
  'activeCamera',
  'top',
  'front',
  'left',
  'right',
  'customView1',
  'customView2',
  'customView3',
]

export function vec3Add(a: Vec3, b: Vec3): Vec3 {
  return [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

export function vec3Scale(v: Vec3, s: number): Vec3 {
  return [v[0] * s, v[1] * s, v[2] * s]
}

export function projectPointToViewport(
  viewProj: Mat4,
  worldPos: Vec3,
  viewport: readonly [number, number],
): ProjectedPoint | null {
  const x = worldPos[0]
  const y = worldPos[1]
  const z = worldPos[2]
  const row = (i: number) =>
    viewProj[i]! * x + viewProj[i + 4]! * y + viewProj[i + 8]! * z + viewProj[i + 12]!
  const cx = row(0)
  const cy = row(1)
  const cz = row(2)
  const cw = row(3)
  if (Math.abs(cw) < 1e-6 || cw < 0) return null
  const ndcX = cx / cw
  const ndcY = cy / cw
  const ndcZ = cz / cw
  return {
    x: (ndcX * 0.5 + 0.5) * viewport[0],
    y: (0.5 - ndcY * 0.5) * viewport[1],
    ndcZ,
  }
}

export function axisUnitVector(axis: GizmoAxis3D): Vec3 {
  if (axis === 'x') return [1, 0, 0]
  if (axis === 'y') return [0, 1, 0]
  return [0, 0, 1]
}

/** Projects a 3D rotation ring around `axis` centered at `origin` into 2D polyline points. */
export function projectRotationRingPoints(
  viewProj: Mat4,
  origin: Vec3,
  axis: GizmoAxis3D,
  radius: number,
  viewport: readonly [number, number],
  segments = 36,
): ProjectedPoint[] {
  const u: Vec3 = axis === 'x' ? [0, 1, 0] : [1, 0, 0]
  const v: Vec3 = axis === 'z' ? [0, 1, 0] : [0, 0, 1]
  const pts: ProjectedPoint[] = []
  for (let i = 0; i <= segments; i++) {
    const theta = (i / segments) * Math.PI * 2
    const c = Math.cos(theta) * radius
    const s = Math.sin(theta) * radius
    const world: Vec3 = [
      origin[0] + u[0] * c + v[0] * s,
      origin[1] + u[1] * c + v[1] * s,
      origin[2] + u[2] * c + v[2] * s,
    ]
    const proj = projectPointToViewport(viewProj, world, viewport)
    if (proj) pts.push(proj)
  }
  return pts
}

/**
 * A ring seen face-on follows the angle of the pointer, including across the ±180° seam.
 * Viewed edge-on it is a line. Slide along it in the direction its near side would move.
 * Keep the projection of the press, even while the preview is updating.
 */
export function rotationDrag(
  matrix: Mat4,
  axis: GizmoAxis3D,
  origin: Vec3,
  viewport: readonly [number, number],
  offsetX: number,
  offsetY: number,
): (dx: number, dy: number) => number {
  const centre = projectPointToViewport(matrix, origin, viewport)
  if (!centre) return () => 0
  // The two unit vectors spanning the ring, ordered for a positive turn.
  const projected = (i: number) => {
    const j = 4 * i
    const w = matrix[j + 3]!
    return {
      x: matrix[j]! * viewport[0] / 2 - (centre.x - viewport[0] / 2) * w,
      y: -matrix[j + 1]! * viewport[1] / 2 - (centre.y - viewport[1] / 2) * w,
      depth: matrix[j + 2]!,
    }
  }
  const u = projected(axis === 'x' ? 1 : axis === 'y' ? 2 : 0)
  const v = projected(axis === 'x' ? 2 : axis === 'y' ? 0 : 1)
  const area = u.x * v.y - u.y * v.x
  const size = Math.max(Math.hypot(u.x, u.y), Math.hypot(v.x, v.y))
  if (Math.abs(area) <= size * size * 0.15) {
    const x = u.x * v.depth - v.x * u.depth
    const y = u.y * v.depth - v.y * u.depth
    const length = Math.hypot(x, y)
    return (dx, dy) => length ? (dx * x + dy * y) / length : 0
  }
  let previous = Math.atan2(offsetY, offsetX)
  let degrees = 0
  return (dx, dy) => {
    const x = offsetX + dx
    const y = offsetY + dy
    if (Math.hypot(x, y) < 3) return degrees
    const angle = Math.atan2(y, x)
    const delta = angle - previous
    previous = angle
    degrees += Math.sign(area) * Math.atan2(Math.sin(delta), Math.cos(delta)) * (180 / Math.PI)
    return degrees
  }
}

/** Player pixels for one unit at `origin`, straight across the picture. */
export function pixelsPerUnit(viewProj: Mat4, origin: Vec3, viewportWidth: number): number {
  const w =
    viewProj[3]! * origin[0] +
    viewProj[7]! * origin[1] +
    viewProj[11]! * origin[2] +
    viewProj[15]!
  return (Math.hypot(viewProj[0]!, viewProj[4]!, viewProj[8]!) * viewportWidth) / (2 * Math.abs(w))
}

/** Where `point` goes when it follows the pointer as deep in the picture as it is. */
export function movePointInPicture(
  viewProj: Mat4,
  point: Vec3,
  pointerDelta: readonly [number, number],
  viewport: readonly [number, number],
): Vec3 {
  const row = (i: number): Vec3 => [viewProj[i]!, viewProj[i + 4]!, viewProj[i + 8]!]
  const cross = (a: Vec3, b: Vec3): Vec3 => [
    a[1] * b[2] - a[2] * b[1],
    a[2] * b[0] - a[0] * b[2],
    a[0] * b[1] - a[1] * b[0],
  ]
  const [across, up, deep] = [row(0), row(1), row(2)]
  const upDeep = cross(up, deep)
  const volume = across[0] * upDeep[0] + across[1] * upDeep[1] + across[2] * upDeep[2]
  if (volume === 0) return point
  const w =
    viewProj[3]! * point[0] + viewProj[7]! * point[1] + viewProj[11]! * point[2] + viewProj[15]!
  const x = ((pointerDelta[0] / viewport[0]) * 2 * w) / volume
  const y = ((-pointerDelta[1] / viewport[1]) * 2 * w) / volume
  return vec3Add(
    point,
    vec3Add(vec3Scale(upDeep, x), vec3Scale(cross(deep, across), y)),
  )
}

/** An axis this short on the screen points at the person: a drag up moves along it instead. */
export const END_ON_PX = 10

/** Converts a 2D viewport pointer delta `(dx, dy)` along a projected 3D axis into world units. */
export function computeGizmoAxisDelta(
  viewProj: Mat4,
  origin: Vec3,
  axis: GizmoAxis3D,
  pointerDelta: readonly [number, number],
  viewport: readonly [number, number],
  handleLength = 100,
): number {
  const p0 = projectPointToViewport(viewProj, origin, viewport)
  const tip = vec3Add(origin, vec3Scale(axisUnitVector(axis), handleLength))
  const p1 = projectPointToViewport(viewProj, tip, viewport)
  if (!p0 || !p1) return 0
  const ax = p1.x - p0.x
  const ay = p1.y - p0.y
  const lenSq = ax * ax + ay * ay
  if (lenSq < END_ON_PX * END_ON_PX) {
    return -pointerDelta[1] / pixelsPerUnit(viewProj, origin, viewport[0])
  }
  const projPx = (pointerDelta[0] * ax + pointerDelta[1] * ay) / lenSq
  return projPx * handleLength
}

const ORBIT_DEG_PER_PX = 0.35
const STEEPEST_DEG = 85
const DOLLY_PER_PX = 0.004
const NEAREST_VIEW = 10
const FARTHEST_VIEW = 80_000

/** How far a drag turns around the scene, which follows the pointer. */
export function orbitDragDegrees(dx: number, dy: number): { yawDeg: number; pitchDeg: number } {
  return { yawDeg: -dx * ORBIT_DEG_PER_PX, pitchDeg: dy * ORBIT_DEG_PER_PX }
}

/** How far a horizontal drag leans the camera around its optical axis. */
export function rollDragDegrees(dx: number): number {
  return dx * ORBIT_DEG_PER_PX
}

/** What a drag down, or a turn of the wheel toward the person, multiplies the distance by. */
export function dollyFactor(dy: number): number {
  return Math.exp(dy * DOLLY_PER_PX)
}

/** A flat view has no perspective and keeps its direction. */
export function isFlatView(preset: CameraViewPreset): boolean {
  return preset !== 'activeCamera' && !preset.startsWith('customView')
}

/** Where the right and the bottom of the picture are in the scene. */
function pictureAxes(preset: CameraViewPreset, orbit: CustomCameraOrbit): { right: Vec3; down: Vec3 } {
  switch (preset) {
    case 'top':
      return { right: [1, 0, 0], down: [0, 0, -1] }
    case 'bottom':
      return { right: [1, 0, 0], down: [0, 0, 1] }
    case 'front':
      return { right: [1, 0, 0], down: [0, 1, 0] }
    case 'back':
      return { right: [-1, 0, 0], down: [0, 1, 0] }
    case 'left':
      return { right: [0, 0, -1], down: [0, 1, 0] }
    case 'right':
      return { right: [0, 0, 1], down: [0, 1, 0] }
    default: {
      const yaw = (orbit.yawDeg * Math.PI) / 180
      const pitch = (orbit.pitchDeg * Math.PI) / 180
      return {
        right: [Math.cos(yaw), 0, Math.sin(yaw)],
        down: [
          Math.sin(pitch) * Math.sin(yaw),
          Math.cos(pitch),
          -Math.sin(pitch) * Math.cos(yaw),
        ],
      }
    }
  }
}

/** Scene pixels under one canvas pixel at the target: every view has a 50 mm lens. */
function sceneScale(orbit: CustomCameraOrbit, canvasWidth: number): number {
  return orbit.distance / ((canvasWidth * 50) / 36)
}

export function orbitView(orbit: CustomCameraOrbit, dx: number, dy: number): CustomCameraOrbit {
  const { yawDeg, pitchDeg } = orbitDragDegrees(dx, dy)
  return {
    ...orbit,
    yawDeg: ((((orbit.yawDeg + yawDeg) % 360) + 540) % 360) - 180,
    pitchDeg: Math.min(Math.max(orbit.pitchDeg + pitchDeg, -STEEPEST_DEG), STEEPEST_DEG),
  }
}

/** Moves the view so that the scene follows the pointer by `x`, `y` canvas pixels. */
export function panView(
  preset: CameraViewPreset,
  orbit: CustomCameraOrbit,
  x: number,
  y: number,
  canvasWidth: number,
): CustomCameraOrbit {
  const { right, down } = pictureAxes(preset, orbit)
  const scale = sceneScale(orbit, canvasWidth)
  const shift = vec3Add(vec3Scale(right, -x * scale), vec3Scale(down, -y * scale))
  return { ...orbit, target: vec3Add(orbit.target, shift) }
}

/**
 * Multiplies the distance. What is at `from`, in canvas pixels from the middle of the picture,
 * stays there.
 */
export function dollyView(
  preset: CameraViewPreset,
  orbit: CustomCameraOrbit,
  factor: number,
  canvasWidth: number,
  from: readonly [number, number] = [0, 0],
): CustomCameraOrbit {
  const distance = Math.min(Math.max(orbit.distance * factor, NEAREST_VIEW), FARTHEST_VIEW)
  const left = distance / orbit.distance - 1
  return {
    ...panView(preset, orbit, from[0] * left, from[1] * left, canvasWidth),
    distance,
  }
}
