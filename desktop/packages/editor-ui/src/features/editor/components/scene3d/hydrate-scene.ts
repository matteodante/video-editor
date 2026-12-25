import { i18n } from '@/i18n'
import { createDefaultCamera3D, type Camera3DState } from '@/features/editor/deps/preview'
import {
  LIGHT3D_KINDS,
  LIGHT_FALLOFF_MODES,
  createDefaultLight3D,
  normalizeLight3D,
  type Light3DKind,
  type Light3DState,
  type LightFalloffMode,
  type Vec3,
} from './types'

export function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
}

/** The camera as the inspector edits it. */
export interface SceneCamera extends Camera3DState {
  /** The 3D layer that carries the camera, `''` for none. */
  parentId: string
}

function asVec3(raw: unknown, fallback: Vec3): [number, number, number] {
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

function asFiniteNumber(raw: unknown, fallback: number): number {
  return typeof raw === 'number' && Number.isFinite(raw) ? raw : fallback
}

export function hydrateCamera3D(raw: unknown): SceneCamera | null {
  if (!isRecord(raw) || typeof raw.id !== 'string') return null
  const name =
    typeof raw.name === 'string' && raw.name.length > 0
      ? raw.name
      : i18n.t('scene3d.cameraFallbackName')
  const base = createDefaultCamera3D(raw.id, name)
  const dofRaw = isRecord(raw.dof) ? raw.dof : null
  return {
    id: raw.id,
    name,
    from: asFiniteNumber(raw.from, 0),
    durationInFrames: asFiniteNumber(raw.durationInFrames, 1),
    mode: raw.mode === 'oneNode' || raw.mode === 'twoNode' ? raw.mode : base.mode,
    position: asVec3(raw.position, base.position),
    pointOfInterest: asVec3(raw.pointOfInterest, base.pointOfInterest),
    orientation: asVec3(raw.orientation, base.orientation),
    rotation: asVec3(raw.rotation, base.rotation),
    focalLengthMm: asFiniteNumber(raw.focalLengthMm, base.focalLengthMm),
    filmSizeMm: asFiniteNumber(raw.filmSizeMm, base.filmSizeMm),
    zoomPx: typeof raw.zoomPx === 'number' ? raw.zoomPx : null,
    nearPlane: asFiniteNumber(raw.nearPlane, base.nearPlane),
    farPlane: asFiniteNumber(raw.farPlane, base.farPlane),
    dof: {
      enabled: dofRaw && typeof dofRaw.enabled === 'boolean' ? dofRaw.enabled : base.dof.enabled,
      focusDistance: dofRaw
        ? asFiniteNumber(dofRaw.focusDistance, base.dof.focusDistance)
        : base.dof.focusDistance,
      aperture: dofRaw ? asFiniteNumber(dofRaw.aperture, base.dof.aperture) : base.dof.aperture,
      blurLevel: dofRaw ? asFiniteNumber(dofRaw.blurLevel, base.dof.blurLevel) : base.dof.blurLevel,
      fStop: dofRaw ? asFiniteNumber(dofRaw.fStop, base.dof.fStop) : base.dof.fStop,
    },
    parentId: typeof raw.parentId === 'string' ? raw.parentId : '',
    enabled: typeof raw.enabled === 'boolean' ? raw.enabled : base.enabled,
  }
}

export function hydrateLight3D(raw: unknown): Light3DState | null {
  if (!isRecord(raw) || typeof raw.id !== 'string') return null
  const kind: Light3DKind = LIGHT3D_KINDS.includes(raw.kind as Light3DKind)
    ? (raw.kind as Light3DKind)
    : 'point'
  const base = createDefaultLight3D(raw.id, kind)
  const falloff: LightFalloffMode = LIGHT_FALLOFF_MODES.includes(raw.falloff as LightFalloffMode)
    ? (raw.falloff as LightFalloffMode)
    : base.falloff
  return normalizeLight3D({
    id: raw.id,
    name: typeof raw.name === 'string' && raw.name.length > 0 ? raw.name : base.name,
    from: asFiniteNumber(raw.from, 0),
    durationInFrames: asFiniteNumber(raw.durationInFrames, 1),
    kind,
    color: asVec3(raw.color, base.color),
    intensity: asFiniteNumber(raw.intensity, base.intensity),
    falloff,
    radius: asFiniteNumber(raw.radius, base.radius),
    falloffDistance: asFiniteNumber(raw.falloffDistance, base.falloffDistance),
    coneAngleDeg: asFiniteNumber(raw.coneAngleDeg, base.coneAngleDeg),
    coneFeather: asFiniteNumber(raw.coneFeather, base.coneFeather),
    castsShadows: typeof raw.castsShadows === 'boolean' ? raw.castsShadows : base.castsShadows,
    shadowDarkness: asFiniteNumber(raw.shadowDarkness, base.shadowDarkness),
    shadowDiffusion: asFiniteNumber(raw.shadowDiffusion, base.shadowDiffusion),
    shadowBias: asFiniteNumber(raw.shadowBias, base.shadowBias),
    shadowResolution: asFiniteNumber(raw.shadowResolution, base.shadowResolution),
    shadowLightSize: asFiniteNumber(raw.shadowLightSize, base.shadowLightSize),
    shadowFitCamera: typeof raw.shadowFitCamera === 'boolean' ? raw.shadowFitCamera : false,
    position: asVec3(raw.position, base.position),
    target: asVec3(raw.target, base.target),
    direction: asVec3(raw.direction, base.direction),
    parentId: typeof raw.parentId === 'string' ? raw.parentId : '',
    enabled: typeof raw.enabled === 'boolean' ? raw.enabled : base.enabled,
  })
}

export function uniqueSceneId(prefix: string, existingIds: ReadonlySet<string>): string {
  for (let attempt = 0; attempt < 8; attempt += 1) {
    const candidate = `${prefix}-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`
    if (!existingIds.has(candidate)) return candidate
  }
  return `${prefix}-${Date.now().toString(36)}-${existingIds.size + 1}`
}
