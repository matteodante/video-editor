import { create } from 'zustand'
import type {
  Camera3DState,
  CameraNavMode,
  CameraViewPreset,
  CustomCameraOrbit,
  GizmoMode3D,
  Transform3DState,
  ViewportLayoutMode,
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
    scale: [1, 1, 1],
    rotation: [0, 0, 0],
    orientation: [0, 0, 0],
  }
}

export function createDefaultCamera3D(id = 'camera-1', name = 'Camera 1'): Camera3DState {
  return {
    id,
    name,
    mode: 'twoNode',
    position: [0, 0, -1400],
    pointOfInterest: [0, 0, 0],
    orientation: [0, 0, 0],
    rotation: [0, 0, 0],
    focalLengthMm: 50,
    filmSizeMm: 36,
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
  layoutMode: ViewportLayoutMode
  gizmoMode: GizmoMode3D
  cameraNavMode: CameraNavMode
  customOrbit: CustomCameraOrbit
  activeCamera: Camera3DState | null
  layerTransformsByItemId: Record<string, Transform3DState>
  setViewPreset: (preset: CameraViewPreset) => void
  setLayoutMode: (layout: ViewportLayoutMode) => void
  setGizmoMode: (mode: GizmoMode3D) => void
  setCameraNavMode: (mode: CameraNavMode) => void
  setCustomOrbit: (orbit: CustomCameraOrbit) => void
  resetOrbit: () => void
  setActiveCamera: (camera: Camera3DState | null) => void
  setLayerTransform: (itemId: string, transform: Transform3DState) => void
}

export const useScene3DViewportStore = create<Scene3DViewportStoreState>((set) => ({
  viewPreset: 'activeCamera',
  layoutMode: 'single',
  gizmoMode: 'translate',
  cameraNavMode: 'orbit',
  customOrbit: DEFAULT_CUSTOM_ORBIT,
  activeCamera: null,
  layerTransformsByItemId: {},

  setViewPreset: (viewPreset) => set({ viewPreset }),
  setLayoutMode: (layoutMode) => set({ layoutMode }),
  setGizmoMode: (gizmoMode) => set({ gizmoMode }),
  setCameraNavMode: (cameraNavMode) => set({ cameraNavMode }),
  setCustomOrbit: (customOrbit) => set({ customOrbit }),
  resetOrbit: () => set({ customOrbit: DEFAULT_CUSTOM_ORBIT }),
  setActiveCamera: (activeCamera) => set({ activeCamera }),
  setLayerTransform: (itemId, transform) =>
    set((state) => ({
      layerTransformsByItemId: {
        ...state.layerTransformsByItemId,
        [itemId]: transform,
      },
    })),
}))
