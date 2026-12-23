import type { LayerLayout3d } from '@editor/host-bridge'
import { create } from 'zustand'
import type {
  Camera3DState,
  CameraNavMode,
  CameraViewPreset,
  CustomCameraOrbit,
  GizmoMode3D,
  Transform3DState,
} from './math3d'

export const DEFAULT_CUSTOM_ORBIT: CustomCameraOrbit = {
  yawDeg: -25,
  pitchDeg: 18,
  distance: 1400,
  target: [0, 0, 0],
}

export function createDefaultTransform3D(is3d = false): Transform3DState {
  return {
    is3d,
    collapseTransformations: false,
    position: [0, 0, 0],
    anchor: [0, 0, 0],
    scale: [100, 100, 100],
    rotation: [0, 0, 0],
    orientation: [0, 0, 0],
  }
}

const DEFAULT_LAYER_TRANSFORM_3D = createDefaultTransform3D(false)

function asVec3(raw: unknown, fallback: readonly [number, number, number]): [number, number, number] {
  if (
    Array.isArray(raw) &&
    raw.length >= 3 &&
    typeof raw[0] === 'number' &&
    typeof raw[1] === 'number' &&
    typeof raw[2] === 'number' &&
    Number.isFinite(raw[0]) &&
    Number.isFinite(raw[1]) &&
    Number.isFinite(raw[2])
  ) {
    return [raw[0], raw[1], raw[2]]
  }
  return [fallback[0], fallback[1], fallback[2]]
}

export function hydrateTransform3DFromRecord(record: unknown): Transform3DState {
  if (!record || typeof record !== 'object' || Array.isArray(record)) {
    return DEFAULT_LAYER_TRANSFORM_3D
  }
  const rec = record as Record<string, unknown>
  const raw = rec.transform3d
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
    const collapse = Boolean(rec.collapseTransformations)
    return collapse
      ? { ...DEFAULT_LAYER_TRANSFORM_3D, collapseTransformations: true }
      : DEFAULT_LAYER_TRANSFORM_3D
  }
  const obj = raw as Record<string, unknown>
  const base = createDefaultTransform3D(true)
  return {
    is3d: typeof obj.is3d === 'boolean' ? obj.is3d : true,
    collapseTransformations:
      typeof obj.collapseTransformations === 'boolean'
        ? obj.collapseTransformations
        : Boolean(rec.collapseTransformations),
    position: asVec3(obj.position, base.position),
    anchor: asVec3(obj.anchor, base.anchor),
    scale: asVec3(obj.scale, base.scale),
    rotation: asVec3(obj.rotation, base.rotation),
    orientation: asVec3(obj.orientation, base.orientation),
  }
}

export function createDefaultCamera3D(id = 'camera-1', name = 'Camera 1'): Camera3DState {
  return {
    id,
    name,
    from: 0,
    durationInFrames: 1,
    mode: 'twoNode',
    position: [0, 0, -1400],
    pointOfInterest: [0, 0, 0],
    orientation: [0, 0, 0],
    rotation: [0, 0, 0],
    focalLengthMm: 50,
    filmSizeMm: 36,
    zoomPx: null,
    nearPlane: 1,
    farPlane: 10000,
    dof: {
      enabled: false,
      focusDistance: 1400,
      aperture: 2.8,
      blurLevel: 1,
      fStop: 2.8,
    },
    enabled: true,
  }
}

export interface Scene3DViewportStoreState {
  viewPreset: CameraViewPreset
  gizmoMode: GizmoMode3D
  cameraNavMode: CameraNavMode
  customOrbit: CustomCameraOrbit
  /** The 3D layers at the playhead, as the engine places them. */
  layoutsByItemId: Readonly<Record<string, LayerLayout3d>>
  /** The session revision those layouts were made from. */
  layoutsRevision: number
  layerTransformsByItemId: Record<string, Transform3DState>
  setViewPreset: (preset: CameraViewPreset) => void
  setGizmoMode: (mode: GizmoMode3D) => void
  setCameraNavMode: (mode: CameraNavMode) => void
  setCustomOrbit: (orbit: CustomCameraOrbit) => void
  resetOrbit: () => void
  setLayouts: (layouts: readonly LayerLayout3d[], revision: number) => void
  setLayerTransform: (itemId: string, transform: Transform3DState) => void
}

export const useScene3DViewportStore = create<Scene3DViewportStoreState>((set) => ({
  viewPreset: 'activeCamera',
  gizmoMode: 'translate',
  cameraNavMode: 'orbit',
  customOrbit: DEFAULT_CUSTOM_ORBIT,
  layoutsByItemId: {},
  layoutsRevision: 0,
  layerTransformsByItemId: {},

  setViewPreset: (viewPreset) => set({ viewPreset }),
  setGizmoMode: (gizmoMode) => set({ gizmoMode }),
  setCameraNavMode: (cameraNavMode) => set({ cameraNavMode }),
  setCustomOrbit: (customOrbit) => set({ customOrbit }),
  resetOrbit: () => set({ customOrbit: DEFAULT_CUSTOM_ORBIT }),
  setLayouts: (layouts, layoutsRevision) =>
    set({
      layoutsByItemId: Object.fromEntries(layouts.map((layout) => [layout.id, layout])),
      layoutsRevision,
    }),
  setLayerTransform: (itemId, transform) =>
    set((state) => ({
      layerTransformsByItemId: {
        ...state.layerTransformsByItemId,
        [itemId]: transform,
      },
    })),
}))
