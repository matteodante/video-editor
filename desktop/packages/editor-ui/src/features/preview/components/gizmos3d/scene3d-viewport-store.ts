import type {
  CameraLayout3d,
  EditorCommand,
  LayerLayout3d,
  LightLayout3d,
  Scene3dLayout,
} from '@editor/host-bridge'
import { create } from 'zustand'
import {
  isFlatView,
  type Camera3DState,
  type CameraViewPreset,
  type CustomCameraOrbit,
  type GizmoMode3D,
  type Transform3DState,
  type ViewTool,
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

/** An edit the picture shows and the project does not have yet. */
export interface LiveEdit {
  readonly command: EditorCommand
  readonly compositionId: string | null
  /** The session revision it changes. Once the session goes on, the edit is stored or gone. */
  readonly revision: number
}

/** What a layout was asked for. */
export interface LayoutSource {
  readonly compositionId: string | null
  readonly viewPreset: CameraViewPreset
  readonly revision: number
  readonly edit: LiveEdit | null
}

/** Every composition remembers where each of its views is. */
export function viewIdOf(compositionId: string | null, preset: CameraViewPreset): string {
  return `${compositionId ?? ''}/${preset}`
}

export interface Scene3DViewportStoreState {
  viewPreset: CameraViewPreset
  gizmoMode: GizmoMode3D
  viewTool: ViewTool | null
  /** Where the inspection views are, by `viewIdOf`; none until a view is opened. */
  orbits: Readonly<Record<string, CustomCameraOrbit>>
  /** The 3D layers at the playhead, as the engine places them. */
  layoutsByItemId: Readonly<Record<string, LayerLayout3d>>
  cameras: readonly CameraLayout3d[]
  lights: readonly LightLayout3d[]
  /** The camera that films the frame. */
  activeCameraId: string | null
  /** The orbit that shows the whole scene in the view of `layoutSource`. */
  fit: CustomCameraOrbit | null
  layoutSource: LayoutSource | null
  liveEdit: LiveEdit | null
  layerTransformsByItemId: Record<string, Transform3DState>
  setViewPreset: (preset: CameraViewPreset) => void
  setGizmoMode: (mode: GizmoMode3D) => void
  /** The same tool again puts it away. */
  toggleViewTool: (tool: ViewTool) => void
  clearViewTool: () => void
  setOrbit: (viewId: string, orbit: CustomCameraOrbit) => void
  /** Shows the whole scene in the view of the last layout. */
  fitView: () => void
  forgetProject: () => void
  setLayout: (layout: Scene3dLayout | null, source: LayoutSource) => void
  clearLayout: () => void
  setLiveEdit: (edit: LiveEdit | null) => void
  setLayerTransform: (itemId: string, transform: Transform3DState) => void
  /** Back to what the engine says. */
  forgetLayerTransform: (itemId: string) => void
}

const NO_LAYOUT = {
  layoutsByItemId: {},
  cameras: [],
  lights: [],
  activeCameraId: null,
  fit: null,
  layoutSource: null,
} satisfies Partial<Scene3DViewportStoreState>

export const useScene3DViewportStore = create<Scene3DViewportStoreState>((set) => ({
  viewPreset: 'activeCamera',
  gizmoMode: 'translate',
  viewTool: null,
  orbits: {},
  ...NO_LAYOUT,
  liveEdit: null,
  layerTransformsByItemId: {},

  setViewPreset: (viewPreset) =>
    set((state) => ({
      viewPreset,
      viewTool:
        // A drag that only changed an inspection view must not edit a saved camera.
        (state.viewPreset === 'activeCamera') !== (viewPreset === 'activeCamera') ||
        (state.viewTool === 'orbit' && isFlatView(viewPreset))
          ? null
          : state.viewTool,
    })),
  setGizmoMode: (gizmoMode) => set({ gizmoMode, viewTool: null }),
  toggleViewTool: (tool) => set((state) => ({ viewTool: state.viewTool === tool ? null : tool })),
  clearViewTool: () => set({ viewTool: null }),
  setOrbit: (viewId, orbit) =>
    set((state) => ({ orbits: { ...state.orbits, [viewId]: orbit } })),
  fitView: () =>
    set(({ fit, layoutSource, orbits }) =>
      fit && layoutSource
        ? {
            orbits: {
              ...orbits,
              [viewIdOf(layoutSource.compositionId, layoutSource.viewPreset)]: fit,
            },
          }
        : {},
    ),
  forgetProject: () => set({
    ...NO_LAYOUT,
    viewPreset: 'activeCamera',
    gizmoMode: 'translate',
    viewTool: null,
    orbits: {},
    liveEdit: null,
    layerTransformsByItemId: {},
  }),
  setLayout: (layout, source) =>
    set((state) => {
      const viewId = viewIdOf(source.compositionId, source.viewPreset)
      const fit = layout?.fit ?? null
      return {
        layoutsByItemId: Object.fromEntries(layout?.layers.map((layer) => [layer.id, layer]) ?? []),
        cameras: layout?.cameras ?? [],
        lights: layout?.lights ?? [],
        activeCameraId: layout?.activeCameraId ?? null,
        fit,
        layoutSource: source,
        // A view that opens for the first time shows everything.
        orbits: fit && !state.orbits[viewId] ? { ...state.orbits, [viewId]: fit } : state.orbits,
      }
    }),
  clearLayout: () => set(NO_LAYOUT),
  setLiveEdit: (liveEdit) => set({ liveEdit }),
  setLayerTransform: (itemId, transform) =>
    set((state) => ({
      layerTransformsByItemId: {
        ...state.layerTransformsByItemId,
        [itemId]: transform,
      },
    })),
  forgetLayerTransform: (itemId) =>
    set(({ layerTransformsByItemId: { [itemId]: _, ...others } }) => ({
      layerTransformsByItemId: others,
    })),
}))
