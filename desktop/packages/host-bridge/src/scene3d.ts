export type CameraViewPresetName =
  | 'activeCamera'
  | 'active'
  | 'top'
  | 'bottom'
  | 'front'
  | 'back'
  | 'left'
  | 'right'
  | 'customView1'
  | 'custom1'
  | 'customView2'
  | 'custom2'
  | 'customView3'
  | 'custom3'

export interface CameraViewOrbit {
  readonly yawDeg: number
  readonly pitchDeg: number
  readonly distance: number
  readonly target?: readonly [number, number, number]
  readonly panX?: number
  readonly panY?: number
}

export interface CameraViewOptions {
  /** Canonical 3D camera view preset matching Rust `CameraViewPreset::from_str_id`. */
  readonly viewPreset?: CameraViewPresetName
  /** Alias for `viewPreset`. */
  readonly preset?: CameraViewPresetName
  /**
   * Interactive orbit/pan/dolly of a view. The flat views (`top`, `front`...) take the centre from its `target` and
   * the size from its `distance`.
   */
  readonly customOrbit?: CameraViewOrbit | null
  /** Alias for `customOrbit`. */
  readonly orbit?: CameraViewOrbit | null
  /** Renders the ActiveCamera frustum, light cones, and world origin axes in non-active views. */
  readonly showCameraWireframe?: boolean
  /** Alias for `showCameraWireframe`. */
  readonly wireframe?: boolean
}

type Point2 = readonly [number, number]
type Point3 = readonly [number, number, number]

/** One 3D layer of a frame as the renderer places it (Rust `scene3d_layout::LayerLayout3d`). */
export interface LayerLayout3d {
  readonly id: string
  /** Column-major; takes the space of the layer's own `position` to clip space. */
  readonly viewProj: readonly number[]
  /** Outline in canvas pixels, cut at the near plane; empty when the layer is behind it. */
  readonly outline: readonly Point2[]
  /** Layers with the same number cover each other by depth; between others the later one covers. */
  readonly bin: number
  /** `[a, b, c]`: `a * x + b * y + c` grows as the layer comes closer at that canvas point. */
  readonly nearness: Point3
  /** Width and height before the scale. */
  readonly size: Point2
  /** The middle of the layer in the scene, whatever its parent and anchor are. */
  readonly center: Point3
  readonly position: Point3
  readonly anchor: Point3
  /** Percent. */
  readonly scale: Point3
  readonly rotation: Point3
  readonly orientation: Point3
}

/** What a camera and a light have in common (Rust `scene3d_handles::ObjectPlace`). */
export interface SceneObjectLayout {
  readonly id: string
  /** Column-major; takes the space of the object's own `position` to clip space. */
  readonly viewProj: readonly number[]
  readonly position: Point3
  /** What it looks at or shines on, in the same space; `null` when it has no such point. */
  readonly target: Point3 | null
  /** Canvas pixels; `null` behind the view. */
  readonly at: Point2 | null
  readonly targetAt: Point2 | null
}

export interface CameraLayout3d extends SceneObjectLayout {
  readonly mode: 'oneNode' | 'twoNode'
  readonly active: boolean
  readonly rotation: Point3
  /** Where the camera goes, as lines in canvas pixels; empty when it does not move. */
  readonly path: readonly (readonly Point2[])[]
  /** Its position keys, at timeline frames. */
  readonly keys: readonly { readonly frame: number; readonly at: Point2 }[]
}

/** Ambient lights have no place and are left out. */
export interface LightLayout3d extends SceneObjectLayout {
  readonly kind: 'point' | 'spot' | 'directional'
}

/** What `frame` holds in 3D as one view shows it, from the matrices the renderer uses. */
export interface Scene3dLayout {
  readonly layers: readonly LayerLayout3d[]
  /** The camera that films the frame, whatever the view is; `null` when there is none. */
  readonly activeCameraId: string | null
  /** Without the active camera when the view is that camera. */
  readonly cameras: readonly CameraLayout3d[]
  readonly lights: readonly LightLayout3d[]
  /** The orbit that shows the whole scene in this view; `null` for the active camera. */
  readonly fit: Required<Omit<CameraViewOrbit, 'panX' | 'panY'>> | null
}
