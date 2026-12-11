export { TrackerOverlay, type TrackerOverlayProps } from './tracker-overlay'
export { TrackerControls, type TrackerControlsProps } from './tracker-controls'
export { useTrackerStore } from './tracker-store'
export {
  TRACKER_HANDLE_HIT_RADIUS,
  TRACKER_OVERLAY_PADDING,
  canvasToProject,
  clampPointBox,
  createDefaultPlanarQuad,
  createDefaultPointBox,
  hitTestPlanarQuad,
  hitTestPointBox,
  perspectiveGridLines,
  projectToCanvas,
  projectUnitSquarePoint,
  solveUnitSquareHomography,
  type PlanarQuadHit,
  type PointBoxHit,
} from './tracker-geometry'
export {
  PLANAR_CORNER_KEYS,
  buildApplyMaskTrackCommand,
  buildApplyPlanarTrackCommand,
  buildApplyPointTrackCommand,
  quadToTuple,
  type MaskTrackSamplePayload,
  type PlanarCornerKey,
  type PlanarQuad,
  type PlanarTrackSamplePayload,
  type PointTrackBox,
  type PointTrackSamplePayload,
  type TrackPathVertexPayload,
  type TrackerBindTarget,
  type TrackerDirection,
  type TrackerMode,
  type TrackerSampleSummary,
} from './tracker-types'
