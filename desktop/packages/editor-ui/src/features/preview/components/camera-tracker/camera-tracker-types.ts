export type CameraFocalMode = 'auto' | 'fixedMm'

export type TrackPointColorMode = 'depth' | 'error'

export type CameraTrackerContextAction =
  | 'setGroundPlane'
  | 'createNullAndCamera'
  | 'createTextAndCamera'
  | 'createShadowCatcher'

export interface CameraSolveProgress {
  progress: number
  stage: string
  trackCount: number
  solvedFrames: number
  totalFrames: number
  rmsErrorPx: number
}

export interface SolvedCameraPose {
  frame: number
  position: [number, number, number]
  orientation: [number, number, number]
  rotationW2c: number[]
  translationW2c: [number, number, number]
  reprojectionRmsPx: number
  inlierCount: number
}

export interface TrackObservation2D {
  frame: number
  position: [number, number]
  reprojectionErrorPx: number
}

export interface SolvedTrackPoint3D {
  id: number
  position: [number, number, number]
  meanReprojectionErrorPx: number
  observations: TrackObservation2D[]
}

export interface CameraSolveResult {
  width: number
  height: number
  startFrame: number
  focalLengthPx: number
  focalLengthMm: number
  filmSizeMm: number
  principalPoint: [number, number]
  rmsReprojectionErrorPx: number
  extractedTrackCount: number
  poses: SolvedCameraPose[]
  points3d: SolvedTrackPoint3D[]
  estimatedMemoryBytes: number
}

export interface PlaneTargetTransform {
  position: [number, number, number]
  orientation: [number, number, number]
  scale: [number, number, number]
}

export interface GroundPlaneFit {
  origin: [number, number, number]
  normal: [number, number, number]
  right: [number, number, number]
  up: [number, number, number]
  forward: [number, number, number]
  planeRmsError: number
  null3d: PlaneTargetTransform
  text3d: PlaneTargetTransform
  shadowCatcher: PlaneTargetTransform
}

export interface GroundPlaneAlignment {
  plane: GroundPlaneFit
  worldScale: number
  alignedSolve: CameraSolveResult
}

export interface ProjectedTrackPoint {
  id: number
  screenPos: [number, number]
  depth: number
  errorPx: number
  worldPos: [number, number, number]
}

export interface HoveredTargetTriangle {
  pointIds: [number, number, number]
  screenTriangle: [[number, number], [number, number], [number, number]]
  centroid2d: [number, number]
  planeCenter3d: [number, number, number]
  normal3d: [number, number, number]
}

export type GroundPlaneSpawnKindPayload =
  | { kind: 'null' }
  | { kind: 'text'; text?: string; fontSize?: number; fontFamily?: string }
  | { kind: 'shadowCatcher'; width?: number; height?: number; opacity?: number }

export interface GroundPlaneSpawnSpecPayload {
  id: string
  trackId?: string | null
  kind: GroundPlaneSpawnKindPayload
  position: [number, number, number]
  orientation: [number, number, number]
  scale?: [number, number, number]
}

export interface ApplyCameraSolveCommandPayload {
  op: 'applyCameraSolve'
  compositionId: string | null
  cameraId: string
  cameraName: string
  trackId: string | null
  from: number
  durationInFrames: number
  focalLengthMm: number
  filmSizeMm: number
  zoomPx: number
  keyframes: Array<{
    frame: number
    position: [number, number, number]
    orientation: [number, number, number]
    zoomPx?: number
  }>
  spawnTarget: GroundPlaneSpawnSpecPayload | null
  timelineFrames: boolean
}

export function buildApplyCameraSolveCommand(params: {
  solve: CameraSolveResult
  cameraId: string
  cameraName?: string
  trackId?: string | null
  compositionId?: string | null
  spawnTarget?: GroundPlaneSpawnSpecPayload | null
  timelineFrames?: boolean
}): ApplyCameraSolveCommandPayload {
  const { solve } = params
  const firstFrame = solve.poses.length > 0 ? solve.poses[0]!.frame : solve.startFrame
  const lastFrame =
    solve.poses.length > 0 ? solve.poses[solve.poses.length - 1]!.frame : firstFrame
  const durationInFrames = Math.max(1, lastFrame - firstFrame + 1)

  return {
    op: 'applyCameraSolve',
    compositionId: params.compositionId ?? null,
    cameraId: params.cameraId,
    cameraName: params.cameraName ?? '3D Tracker Camera',
    trackId: params.trackId ?? null,
    from: firstFrame,
    durationInFrames,
    focalLengthMm: solve.focalLengthMm,
    filmSizeMm: solve.filmSizeMm,
    zoomPx: solve.focalLengthPx,
    keyframes: solve.poses.map((pose) => ({
      frame: pose.frame,
      position: pose.position,
      orientation: pose.orientation,
      zoomPx: solve.focalLengthPx,
    })),
    spawnTarget: params.spawnTarget ?? null,
    timelineFrames: params.timelineFrames ?? true,
  }
}
