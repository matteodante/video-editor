import type { EditorCommand, EvaluatedItemAtFrame } from '@editor/host-bridge'
import {
  LIGHT_ANIMATABLE_PROPERTIES,
  LIGHT_AXES,
  getPropertyKeyframes,
  isAutoKeyframeEnabled,
  resolveKeyframedScalarValue,
} from '@/features/editor/deps/keyframes'
import type { AnimatableProperty, ItemKeyframes } from '@/types/keyframe'
import type { Light3DState, Vec3 } from './types'

type Light3dPatch = Extract<EditorCommand, { op: 'updateLight3d' }>['patch']

function vec3Equal(a: Vec3, b: Vec3): boolean {
  return a[0] === b[0] && a[1] === b[1] && a[2] === b[2]
}

const LIGHT_SCALAR_FIELDS = [
  'name',
  'from',
  'durationInFrames',
  'kind',
  'intensity',
  'falloff',
  'radius',
  'falloffDistance',
  'coneAngleDeg',
  'coneFeather',
  'castsShadows',
  'shadowDarkness',
  'shadowDiffusion',
  'shadowBias',
  'shadowResolution',
  'shadowLightSize',
  'shadowFitCamera',
  'parentId',
  'enabled',
] as const satisfies readonly (keyof Light3DState)[]

const LIGHT_VEC3_FIELDS = [
  'color',
  'position',
  'target',
  'direction',
] as const satisfies readonly (keyof Light3DState)[]

const LIGHT_ANIMATABLE_PATCH_KEYS: ReadonlySet<string> = new Set([
  'color',
  'intensity',
  'coneAngleDeg',
  'coneFeather',
  'position',
  'target',
  'direction',
])

/** Clamps a timeline frame into the light's span: outside it, edits target the nearest valid frame. */
export function frameInLight(
  light: Pick<Light3DState, 'from' | 'durationInFrames'>,
  frame: number,
): number {
  return Math.max(light.from, Math.min(light.from + light.durationInFrames - 1, frame))
}

/** Only the fields that differ between the shown light and the edited one, or `null` when equal. */
export function lightDiffPatch(shown: Light3DState, next: Light3DState): Light3dPatch | null {
  const patch: Record<string, unknown> = {}
  for (const field of LIGHT_SCALAR_FIELDS) {
    if (next[field] !== shown[field]) {
      patch[field] =
        field === 'shadowResolution' && next.shadowResolution === 1024 ? 0 : next[field]
    }
  }
  for (const field of LIGHT_VEC3_FIELDS) {
    if (!vec3Equal(shown[field], next[field])) {
      patch[field] = [next[field][0], next[field][1], next[field][2]]
    }
  }
  return Object.keys(patch).length > 0 ? (patch as Light3dPatch) : null
}

function asColorVec3(value: unknown): Vec3 | null {
  if (
    Array.isArray(value) &&
    value.length >= 3 &&
    typeof value[0] === 'number' &&
    typeof value[1] === 'number' &&
    typeof value[2] === 'number' &&
    Number.isFinite(value[0]) &&
    Number.isFinite(value[1]) &&
    Number.isFinite(value[2])
  ) {
    return [value[0], value[1], value[2]]
  }
  return null
}

interface LightValuesInput {
  light: Light3DState
  /** A frame of the light. */
  frame: number
  /** What the engine says of that frame, once it has answered. */
  evaluated: EvaluatedItemAtFrame | null
  keyframes: ItemKeyframes | undefined
}

/** A light with the values its keyframes, links and expressions give it at the playhead. */
export function lightAtPlayhead({
  light,
  frame,
  evaluated,
  keyframes,
}: LightValuesInput): Light3DState {
  const animated = (property: AnimatableProperty) => {
    const value = evaluated?.properties[property]
    if (typeof value === 'number') return value
    const lane = getPropertyKeyframes(keyframes, property)
    return lane.length > 0 ? resolveKeyframedScalarValue(lane, frame - light.from, 0) : null
  }
  const at = (property: AnimatableProperty, stored: number) => {
    const value = animated(property)
    return value === null ? stored : Math.round(value * 10000) / 10000
  }
  const axes = (group: keyof typeof LIGHT_AXES): Vec3 => {
    const [x, y, z] = LIGHT_AXES[group]
    const stored = light[group]
    return [at(x, stored[0]), at(y, stored[1]), at(z, stored[2])]
  }
  const color = asColorVec3(evaluated?.properties.lightColor) ?? light.color
  return {
    ...light,
    color,
    intensity: at('lightIntensity', light.intensity),
    coneAngleDeg: at('lightConeAngle', light.coneAngleDeg),
    coneFeather: at('lightConeFeather', light.coneFeather),
    position: axes('position'),
    target: axes('target'),
    direction: axes('direction'),
  }
}

interface LightEditInput {
  shown: Light3DState
  next: Light3DState
  /** The playhead. */
  frame: number
  compositionId: string | null
}

/** Builds a partial `updateLight3d` command, attaching `frame` and auto-keyed lanes when animatable fields change. */
export function lightEditCommand({
  shown,
  next,
  frame,
  compositionId,
}: LightEditInput): EditorCommand | null {
  const patch = lightDiffPatch(shown, next)
  if (!patch) return null
  const scope = compositionId ? { composition_id: compositionId } : {}
  const touchesAnimatable = Object.keys(patch).some((key) => LIGHT_ANIMATABLE_PATCH_KEYS.has(key))
  const keyed = touchesAnimatable
    ? LIGHT_ANIMATABLE_PROPERTIES.filter((lane) => isAutoKeyframeEnabled(shown.id, lane))
    : []
  return {
    op: 'updateLight3d',
    ...scope,
    light_id: shown.id,
    patch,
    ...(touchesAnimatable ? { frame: frameInLight(next, frame) } : {}),
    ...(keyed.length > 0 ? { keyed } : {}),
  }
}
