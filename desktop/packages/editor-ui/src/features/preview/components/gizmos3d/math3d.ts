/**
 * Pure 3D projection, gizmo geometry, and interactive camera orbit/pan/dolly math
 * matching Rust `editor-core::scene3d` conventions:
 * - Composition-centered world: +X right, +Y down, +Z into screen
 * - wgpu NDC: X in [-1, 1], Y in [-1, 1] (top = +1), Z in [0, 1]
 */

export type Vec3 = readonly [number, number, number]

/** Column-major 4x4 matrix (16 numbers). */
export type Mat4 = readonly [
  number, number, number, number,
  number, number, number, number,
  number, number, number, number,
  number, number, number, number,
]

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

export type ViewportLayoutMode = 'single' | 'twoUpActiveTop'

export type GizmoMode3D = 'translate' | 'rotate' | 'scale'

export type GizmoAxis3D = 'x' | 'y' | 'z'

export type CameraNavMode = 'orbit' | 'pan' | 'dolly'

export interface Transform3DState {
  is3d: boolean
  collapseTransformations: boolean
  position: Vec3
  anchor: Vec3
  scale: Vec3
  rotation: Vec3
  orientation: Vec3
}

export interface CameraDepthOfFieldState {
  enabled: boolean
  focusDistance: number
  aperture: number
  blurLevel: number
  fStop: number
}

export interface Camera3DState {
  id: string
  name: string
  mode: CameraNodeMode
  position: Vec3
  pointOfInterest: Vec3
  orientation: Vec3
  rotation: Vec3
  focalLengthMm: number
  filmSizeMm: number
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

export const DEFAULT_CUSTOM_ORBIT: CustomCameraOrbit = {
  yawDeg: -35,
  pitchDeg: 25,
  distance: 1800,
  target: [0, 0, 0],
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

export const IDENTITY_MAT4: Mat4 = [
  1, 0, 0, 0,
  0, 1, 0, 0,
  0, 0, 1, 0,
  0, 0, 0, 1,
]

export function vec3Add(a: Vec3, b: Vec3): Vec3 {
  return [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

export function vec3Sub(a: Vec3, b: Vec3): Vec3 {
  return [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

export function vec3Scale(v: Vec3, s: number): Vec3 {
  return [v[0] * s, v[1] * s, v[2] * s]
}

export function vec3Dot(a: Vec3, b: Vec3): number {
  return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

export function vec3Cross(a: Vec3, b: Vec3): Vec3 {
  return [
    a[1] * b[2] - a[2] * b[1],
    a[2] * b[0] - a[0] * b[2],
    a[0] * b[1] - a[1] * b[0],
  ]
}

export function vec3Length(v: Vec3): number {
  return Math.hypot(v[0], v[1], v[2])
}

export function vec3Normalize(v: Vec3, fallback: Vec3 = [0, 0, 1]): Vec3 {
  const len = vec3Length(v)
  if (len < 1e-8) return fallback
  return [v[0] / len, v[1] / len, v[2] / len]
}

export function mat4Mul(a: Mat4, b: Mat4): Mat4 {
  const out = new Array<number>(16).fill(0)
  for (let col = 0; col < 4; col++) {
    for (let row = 0; row < 4; row++) {
      let sum = 0
      for (let k = 0; k < 4; k++) {
        sum += a[k * 4 + row]! * b[col * 4 + k]!
      }
      out[col * 4 + row] = sum
    }
  }
  return out as unknown as Mat4
}

export function buildLookAtViewMatrix(eye: Vec3, target: Vec3, worldUp: Vec3): Mat4 {
  const forward = vec3Normalize(vec3Sub(target, eye), [0, 0, 1])
  let right = vec3Cross(forward, worldUp)
  if (vec3Length(right) < 1e-6) {
    const altUp: Vec3 = Math.abs(forward[1]) > 0.9 ? [0, 0, 1] : [0, -1, 0]
    right = vec3Cross(forward, altUp)
  }
  right = vec3Normalize(right, [1, 0, 0])
  const trueUp = vec3Normalize(vec3Cross(right, forward), [0, -1, 0])

  const tx = -vec3Dot(right, eye)
  const ty = -vec3Dot(trueUp, eye)
  const tz = -vec3Dot(forward, eye)

  return [
    right[0], trueUp[0], forward[0], 0,
    right[1], trueUp[1], forward[1], 0,
    right[2], trueUp[2], forward[2], 0,
    tx, ty, tz, 1,
  ]
}

export function buildPerspectiveWgpu(fovYRad: number, aspect: number, near: number, far: number): Mat4 {
  const n = Math.max(near, 0.01)
  const f = Math.max(far, n + 1)
  const safeAspect = Math.max(aspect, 1e-4)
  const halfFov = Math.min(Math.max(fovYRad * 0.5, 1e-3), Math.PI * 0.5 - 1e-3)
  const fy = 1 / Math.tan(halfFov)
  const fx = fy / safeAspect
  const a = f / (f - n)
  const b = -(f * n) / (f - n)
  return [
    fx, 0, 0, 0,
    0, fy, 0, 0,
    0, 0, a, 1,
    0, 0, b, 0,
  ]
}

export function buildOrthographicWgpu(halfW: number, halfH: number, near: number, far: number): Mat4 {
  const hw = Math.max(halfW, 1)
  const hh = Math.max(halfH, 1)
  const span = Math.max(far - near, 1)
  return [
    1 / hw, 0, 0, 0,
    0, 1 / hh, 0, 0,
    0, 0, 1 / span, 0,
    0, 0, -near / span, 1,
  ]
}

export function resolveCameraViewProj(
  preset: CameraViewPreset,
  canvasSize: readonly [number, number],
  activeCamera?: Camera3DState,
  customOrbit?: CustomCameraOrbit,
): { view: Mat4; projection: Mat4; viewProj: Mat4; eye: Vec3 } {
  const cw = Math.max(canvasSize[0], 1)
  const ch = Math.max(canvasSize[1], 1)
  const aspect = cw / ch
  const defaultZoom = (cw * 50) / 36

  if (preset === 'activeCamera') {
    const focal = activeCamera?.focalLengthMm ?? 50
    const film = activeCamera?.filmSizeMm ?? 36
    const zoom = (cw * Math.max(focal, 1)) / Math.max(film, 1)
    const fovY = 2 * Math.atan((ch * 0.5) / Math.max(zoom, 1))
    const eye: Vec3 = activeCamera?.position ?? [0, 0, -defaultZoom]
    const target: Vec3 =
      activeCamera?.mode === 'oneNode'
        ? vec3Add(eye, [0, 0, 1])
        : (activeCamera?.pointOfInterest ?? [0, 0, 0])
    const view = buildLookAtViewMatrix(eye, target, [0, -1, 0])
    const projection = buildPerspectiveWgpu(
      fovY,
      aspect,
      activeCamera?.nearPlane ?? 1,
      activeCamera?.farPlane ?? 100_000,
    )
    return { view, projection, viewProj: mat4Mul(projection, view), eye }
  }

  if (
    preset === 'top' ||
    preset === 'bottom' ||
    preset === 'front' ||
    preset === 'back' ||
    preset === 'left' ||
    preset === 'right'
  ) {
    const span = Math.max(cw, ch) * 1.25
    const halfH = span * 0.5
    const halfW = halfH * aspect
    const dist = span * 4
    let eye: Vec3 = [0, 0, -dist]
    let up: Vec3 = [0, -1, 0]
    switch (preset) {
      case 'top':
        eye = [0, -dist, 0]
        up = [0, 0, 1]
        break
      case 'bottom':
        eye = [0, dist, 0]
        up = [0, 0, -1]
        break
      case 'front':
        eye = [0, 0, -dist]
        up = [0, -1, 0]
        break
      case 'back':
        eye = [0, 0, dist]
        up = [0, -1, 0]
        break
      case 'left':
        eye = [-dist, 0, 0]
        up = [0, -1, 0]
        break
      case 'right':
        eye = [dist, 0, 0]
        up = [0, -1, 0]
        break
    }
    const view = buildLookAtViewMatrix(eye, [0, 0, 0], up)
    const projection = buildOrthographicWgpu(halfW, halfH, 1, dist * 2 + span * 4)
    return { view, projection, viewProj: mat4Mul(projection, view), eye }
  }

  const orbit: CustomCameraOrbit = customOrbit ?? {
    yawDeg: preset === 'customView2' ? 40 : preset === 'customView3' ? -55 : -35,
    pitchDeg: preset === 'customView2' ? 20 : preset === 'customView3' ? 45 : 25,
    distance: defaultZoom * (preset === 'customView3' ? 1.4 : preset === 'customView2' ? 1.25 : 1.15),
    target: [0, 0, 0],
  }
  const yaw = (orbit.yawDeg * Math.PI) / 180
  const pitch = (Math.min(Math.max(orbit.pitchDeg, -85), 85) * Math.PI) / 180
  const dist = Math.max(orbit.distance, 10)
  const eye: Vec3 = [
    orbit.target[0] + dist * Math.cos(pitch) * Math.sin(yaw),
    orbit.target[1] - dist * Math.sin(pitch),
    orbit.target[2] - dist * Math.cos(pitch) * Math.cos(yaw),
  ]
  const fovY = 2 * Math.atan((ch * 0.5) / defaultZoom)
  const view = buildLookAtViewMatrix(eye, orbit.target, [0, -1, 0])
  const projection = buildPerspectiveWgpu(fovY, aspect, 1, 100_000)
  return { view, projection, viewProj: mat4Mul(projection, view), eye }
}

export function projectPointToViewport(
  viewProj: Mat4,
  worldPos: Vec3,
  viewport: readonly [number, number],
): ProjectedPoint | null {
  const x = worldPos[0]
  const y = worldPos[1]
  const z = worldPos[2]
  const cx = viewProj[0] * x + viewProj[4] * y + viewProj[8] * z + viewProj[12]
  const cy = viewProj[1] * x + viewProj[5] * y + viewProj[9] * z + viewProj[13]
  const cz = viewProj[2] * x + viewProj[6] * y + viewProj[10] * z + viewProj[14]
  const cw = viewProj[3] * x + viewProj[7] * y + viewProj[11] * z + viewProj[15]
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
  if (lenSq < 1e-4) return 0
  const projPx = (pointerDelta[0] * ax + pointerDelta[1] * ay) / lenSq
  return projPx * handleLength
}

/** Interactive orbit drag: updates yaw and pitch (clamped to [-85, 85] deg). */
export function applyCameraOrbitDrag(
  orbit: CustomCameraOrbit,
  dx: number,
  dy: number,
  sensitivityDegPerPx = 0.35,
): CustomCameraOrbit {
  const nextYaw = ((orbit.yawDeg + dx * sensitivityDegPerPx) % 360 + 540) % 360 - 180
  const nextPitch = Math.min(Math.max(orbit.pitchDeg + dy * sensitivityDegPerPx, -85), 85)
  return {
    ...orbit,
    yawDeg: nextYaw,
    pitchDeg: nextPitch,
  }
}

/** Interactive pan drag: translates camera orbit target perpendicular to view direction. */
export function applyCameraPanDrag(
  orbit: CustomCameraOrbit,
  dx: number,
  dy: number,
  panScale = 1.0,
): CustomCameraOrbit {
  const yaw = (orbit.yawDeg * Math.PI) / 180
  const right: Vec3 = [Math.cos(yaw), 0, -Math.sin(yaw)]
  const down: Vec3 = [0, 1, 0]
  const shift = vec3Add(vec3Scale(right, -dx * panScale), vec3Scale(down, -dy * panScale))
  return {
    ...orbit,
    target: vec3Add(orbit.target, shift),
  }
}

/** Interactive dolly drag / wheel zoom: scales camera orbit distance safely within [50, 20000]. */
export function applyCameraDollyDrag(
  orbit: CustomCameraOrbit,
  deltaY: number,
  dollyFactor = 0.004,
): CustomCameraOrbit {
  const mult = Math.exp(deltaY * dollyFactor)
  const nextDist = Math.min(Math.max(orbit.distance * mult, 50), 20_000)
  return {
    ...orbit,
    distance: nextDist,
  }
}
