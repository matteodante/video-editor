export const LIGHT3D_KINDS = ['point', 'spot', 'directional', 'ambient'] as const
export type Light3DKind = (typeof LIGHT3D_KINDS)[number]

export const LIGHT_FALLOFF_MODES = ['none', 'smooth', 'inverseSquareClamped'] as const
export type LightFalloffMode = (typeof LIGHT_FALLOFF_MODES)[number]

export const EXTRUSION_BEVEL_STYLES = ['none', 'angular', 'concave', 'convex'] as const
export type ExtrusionBevelStyle = (typeof EXTRUSION_BEVEL_STYLES)[number]

export const EXTRUSION_DIRECTIONS = ['both', 'back', 'front'] as const
export type ExtrusionDirection = (typeof EXTRUSION_DIRECTIONS)[number]

export const SHADOW_RESOLUTIONS = [256, 512, 1024, 2048, 4096] as const
export type ShadowResolution = (typeof SHADOW_RESOLUTIONS)[number]

export interface Sky3DImageOption {
  readonly id: string
  readonly label: string
}

export interface LayerMaterial3DEligibilityInput {
  readonly type: string
  readonly isMask?: boolean
  readonly isGltf?: boolean
  readonly is3d: boolean
  readonly hasExtrusion: boolean
}

const MATERIAL3D_SUPPORTED_LAYER_TYPES = new Set([
  'image',
  'composition',
  'text',
  'lottie',
  'video',
  'shape',
  'subtitle',
])

/**
 * Mirrors Rust `Command::SetMaterial3d` (`commands/scene3d_settings.rs`) eligibility:
 * only non-mask, non-null, non-glTF, non-extruded 3D visual layers accept `material3d`.
 */
export function supportsLayerMaterial3D(input: LayerMaterial3DEligibilityInput): boolean {
  if (!input.is3d || input.hasExtrusion || input.isGltf || input.isMask) return false
  return MATERIAL3D_SUPPORTED_LAYER_TYPES.has(input.type)
}

const IMAGE_MEDIA_EXT_RE = /\.(png|jpe?g|webp|avif|bmp|tiff?|gif|svg|hdr|exr)$/i

export function collectProjectSkyImages(
  mediaItems: ReadonlyArray<{ readonly id: string; readonly fileName: string; readonly mimeType: string }>,
  projectMedia?: Readonly<Record<string, string>> | null,
  currentSkyMediaId?: string | null,
): Sky3DImageOption[] {
  const seen = new Set<string>()
  const options: Sky3DImageOption[] = []
  for (const item of mediaItems) {
    if (!item.id || seen.has(item.id)) continue
    if (!item.mimeType.toLowerCase().startsWith('image/')) continue
    seen.add(item.id)
    options.push({ id: item.id, label: item.fileName || item.id })
  }
  if (projectMedia) {
    for (const [id, filePath] of Object.entries(projectMedia)) {
      if (!id || seen.has(id) || typeof filePath !== 'string') continue
      if (!IMAGE_MEDIA_EXT_RE.test(filePath)) continue
      seen.add(id)
      const label = filePath.split(/[\\/]/).pop() || id
      options.push({ id, label })
    }
  }
  const activeId = currentSkyMediaId?.trim() ?? ''
  if (activeId && !seen.has(activeId)) {
    options.push({ id: activeId, label: activeId })
  }
  return options
}

export function applySkyKindSelection(
  sky: Sky3DState,
  nextKind: Sky3DKind,
  availableImages: readonly Sky3DImageOption[],
): { readonly nextSky: Sky3DState | null; readonly awaitingImage: boolean } {
  if (nextKind !== 'image') {
    return { nextSky: { ...sky, kind: nextKind }, awaitingImage: false }
  }
  if (sky.mediaId) {
    return { nextSky: { ...sky, kind: 'image' }, awaitingImage: false }
  }
  const firstImage = availableImages[0]
  if (firstImage) {
    return { nextSky: { ...sky, kind: 'image', mediaId: firstImage.id }, awaitingImage: false }
  }
  return { nextSky: null, awaitingImage: true }
}

export function clearSkyImageState(sky: Sky3DState): Sky3DState {
  return { ...sky, kind: 'solid', mediaId: '' }
}

export const SKY3D_KINDS = ['solid', 'gradient', 'image'] as const
export type Sky3DKind = (typeof SKY3D_KINDS)[number]

export const FOG3D_MODES = ['linear', 'exponential'] as const
export type Fog3DMode = (typeof FOG3D_MODES)[number]

export interface Sky3DState {
  kind: Sky3DKind
  color: Vec3
  topColor: Vec3
  bottomColor: Vec3
  mediaId: string
  intensity: number
  rotationDeg: number
}

export interface Fog3DState {
  mode: Fog3DMode
  color: Vec3
  start: number
  end: number
  /** Set by agents; while present the engine uses it instead of `end` for the exponential mode. */
  density?: number
}

export interface MotionBlur3DState {
  shutterDegrees: number
  shutterPhase: number
  samples: number
  previewSamples: number
  accumulateDof: boolean
}

export interface Scene3DEnvironmentState {
  linearShading: boolean
  sky: Sky3DState | null
  fog: Fog3DState | null
  motionBlur: MotionBlur3DState | null
}

export type Vec3 = readonly [number, number, number]
export type RgbaColor = readonly [number, number, number, number]

export interface Light3DState {
  id: string
  name: string
  kind: Light3DKind
  color: Vec3
  intensity: number
  falloff: LightFalloffMode
  radius: number
  falloffDistance: number
  coneAngleDeg: number
  coneFeather: number
  castsShadows: boolean
  shadowDarkness: number
  shadowDiffusion: number
  shadowBias: number
  shadowResolution: number
  shadowLightSize: number
  shadowFitCamera: boolean
  position: Vec3
  target: Vec3
  direction: Vec3
  /** The 3D layer that carries the light, `''` for none. */
  parentId: string
  enabled: boolean
}

export interface ExtrusionMaterialState {
  baseColor: RgbaColor
  metallic: number
  roughness: number
  emissive: Vec3
  castsShadows: boolean
  receivesShadows: boolean
}

export interface ExtrusionSettingsState {
  depth: number
  direction: ExtrusionDirection
  bevelStyle: ExtrusionBevelStyle
  bevelDepth: number
  bevelSegments: number
  frontMaterial: ExtrusionMaterialState
  bevelMaterial: ExtrusionMaterialState
  sideMaterial: ExtrusionMaterialState
}

export interface LayerMaterial3DState {
  acceptsLights: boolean
  receivesShadows: boolean
  shadowStrength: number
  castsShadows: boolean
  metallic: number
  roughness: number
  reflection: number
}

export interface GltfModelState {
  mediaId: string
  scale: number
  iblIntensity: number
  castsShadows: boolean
  receivesShadows: boolean
  metallicOverride: number | null
  roughnessOverride: number | null
  baseColorTint: RgbaColor
}

function clamp(v: number, lo: number, hi: number): number {
  if (!Number.isFinite(v)) return lo
  return Math.min(hi, Math.max(lo, v))
}

export function rgbUnitToHex(rgb: readonly [number, number, number] | RgbaColor): string {
  const toByte = (c: number) =>
    Math.round(clamp(c, 0, 1) * 255)
      .toString(16)
      .padStart(2, '0')
  return `#${toByte(rgb[0])}${toByte(rgb[1])}${toByte(rgb[2])}`
}

export function hexToRgbUnit(hex: string): [number, number, number] {
  const clean = hex.trim().replace(/^#/, '')
  if (!/^[0-9a-fA-F]{6}$/.test(clean)) {
    return [1, 1, 1]
  }
  const r = Number.parseInt(clean.slice(0, 2), 16) / 255
  const g = Number.parseInt(clean.slice(2, 4), 16) / 255
  const b = Number.parseInt(clean.slice(4, 6), 16) / 255
  return [r, g, b]
}

export function createDefaultLight3D(id: string, kind: Light3DKind = 'spot'): Light3DState {
  return {
    id,
    name: `${kind[0]!.toUpperCase()}${kind.slice(1)} Light`,
    kind,
    color: [1, 1, 1],
    intensity: kind === 'ambient' ? 0.25 : 1.0,
    falloff: 'smooth',
    radius: 300,
    falloffDistance: 2500,
    coneAngleDeg: 55,
    coneFeather: 0.25,
    castsShadows: kind === 'spot' || kind === 'directional',
    shadowDarkness: 0.85,
    shadowDiffusion: 1.5,
    shadowBias: 0.002,
    shadowResolution: 1024,
    shadowLightSize: 0,
    shadowFitCamera: true,
    position: [0, -400, -600],
    target: [0, 0, 0],
    direction: [0, 0.6, 0.8],
    parentId: '',
    enabled: true,
  }
}

/** A point light above the camera that reaches past what it looks at, so adding it changes the picture. */
export function createLightForCamera(
  id: string,
  camera: { position: Vec3; pointOfInterest: Vec3 } | undefined,
): Light3DState {
  const light = createDefaultLight3D(id, 'point')
  if (!camera) return light
  const [x, y, z] = camera.position
  const target = camera.pointOfInterest
  const distance = Math.hypot(x - target[0], y - target[1], z - target[2])
  return {
    ...light,
    position: [x, y - distance * 0.3, z],
    target,
    falloffDistance: Math.max(light.falloffDistance, distance * 2),
  }
}

export function normalizeLight3D(light: Light3DState): Light3DState {
  const radius = clamp(Number.isFinite(light.radius) ? light.radius : 300, 1, 1e7)
  return {
    ...light,
    color: [clamp(light.color[0], 0, 16), clamp(light.color[1], 0, 16), clamp(light.color[2], 0, 16)],
    intensity: clamp(Number.isFinite(light.intensity) ? light.intensity : 0, 0, 1000),
    radius,
    falloffDistance: clamp(Number.isFinite(light.falloffDistance) ? light.falloffDistance : radius + 100, 1, 1e7),
    coneAngleDeg: clamp(light.coneAngleDeg, 1, 178),
    coneFeather: clamp(light.coneFeather, 0, 1),
    shadowDarkness: clamp(light.shadowDarkness, 0, 1),
    shadowDiffusion: clamp(light.shadowDiffusion, 0, 16),
    shadowBias: clamp(light.shadowBias, 0, 0.1),
    shadowResolution: Math.round(clamp(light.shadowResolution, 256, 4096)),
    shadowLightSize: clamp(light.shadowLightSize, 0, 1000),
    shadowFitCamera: Boolean(light.shadowFitCamera),
  }
}

export function createDefaultExtrusionMaterial(
  overrides?: Partial<ExtrusionMaterialState>,
): ExtrusionMaterialState {
  return {
    baseColor: [0.92, 0.92, 0.95, 1],
    metallic: 0.1,
    roughness: 0.45,
    emissive: [0, 0, 0],
    castsShadows: true,
    receivesShadows: true,
    ...overrides,
  }
}

export function createDefaultExtrusion(): ExtrusionSettingsState {
  return {
    depth: 40,
    direction: 'both',
    bevelStyle: 'angular',
    bevelDepth: 4,
    bevelSegments: 4,
    frontMaterial: createDefaultExtrusionMaterial(),
    bevelMaterial: createDefaultExtrusionMaterial({
      baseColor: [0.78, 0.8, 0.86, 1],
      metallic: 0.35,
      roughness: 0.35,
    }),
    sideMaterial: createDefaultExtrusionMaterial({
      baseColor: [0.65, 0.68, 0.75, 1],
      metallic: 0.25,
      roughness: 0.5,
    }),
  }
}

function normalizeExtrusionMaterial(mat: ExtrusionMaterialState): ExtrusionMaterialState {
  return {
    ...mat,
    baseColor: [
      clamp(mat.baseColor[0], 0, 1),
      clamp(mat.baseColor[1], 0, 1),
      clamp(mat.baseColor[2], 0, 1),
      clamp(mat.baseColor[3], 0, 1),
    ],
    metallic: clamp(mat.metallic, 0, 1),
    roughness: clamp(mat.roughness, 0.04, 1),
    emissive: [
      clamp(mat.emissive[0], 0, 16),
      clamp(mat.emissive[1], 0, 16),
      clamp(mat.emissive[2], 0, 16),
    ],
  }
}

export function normalizeExtrusion(ext: ExtrusionSettingsState): ExtrusionSettingsState {
  const direction: ExtrusionDirection = EXTRUSION_DIRECTIONS.includes(ext.direction)
    ? ext.direction
    : 'both'
  return {
    ...ext,
    depth: Math.max(0, Number.isFinite(ext.depth) ? ext.depth : 0),
    direction,
    bevelDepth: Math.max(0, Number.isFinite(ext.bevelDepth) ? ext.bevelDepth : 0),
    bevelSegments: Math.round(clamp(ext.bevelSegments, 1, 16)),
    frontMaterial: normalizeExtrusionMaterial(ext.frontMaterial),
    bevelMaterial: normalizeExtrusionMaterial(ext.bevelMaterial),
    sideMaterial: normalizeExtrusionMaterial(ext.sideMaterial),
  }
}

export function hydrateExtrusionFromRecord(
  record: Record<string, unknown> | null,
): ExtrusionSettingsState | null {
  if (!record || !record.extrusion || typeof record.extrusion !== 'object' || Array.isArray(record.extrusion)) {
    return null
  }
  const raw = record.extrusion as Record<string, unknown>
  const defaults = createDefaultExtrusion()
  const num = (v: unknown, fb: number) => (typeof v === 'number' && Number.isFinite(v) ? v : fb)
  const vec3 = (v: unknown, fb: Vec3): Vec3 =>
    Array.isArray(v) && v.length >= 3 && v.slice(0, 3).every((n) => typeof n === 'number' && Number.isFinite(n))
      ? [v[0] as number, v[1] as number, v[2] as number]
      : fb
  const rgba = (v: unknown, fb: RgbaColor): RgbaColor =>
    Array.isArray(v) && v.length >= 4 && v.slice(0, 4).every((n) => typeof n === 'number' && Number.isFinite(n))
      ? [v[0] as number, v[1] as number, v[2] as number, v[3] as number]
      : fb
  const mat = (v: unknown, fb: ExtrusionMaterialState): ExtrusionMaterialState => {
    if (!v || typeof v !== 'object' || Array.isArray(v)) return fb
    const m = v as Record<string, unknown>
    return {
      baseColor: rgba(m.baseColor, fb.baseColor),
      metallic: num(m.metallic, fb.metallic),
      roughness: num(m.roughness, fb.roughness),
      emissive: vec3(m.emissive, fb.emissive),
      castsShadows: typeof m.castsShadows === 'boolean' ? m.castsShadows : fb.castsShadows,
      receivesShadows: typeof m.receivesShadows === 'boolean' ? m.receivesShadows : fb.receivesShadows,
    }
  }
  const bevelStyle = EXTRUSION_BEVEL_STYLES.includes(raw.bevelStyle as ExtrusionBevelStyle)
    ? (raw.bevelStyle as ExtrusionBevelStyle)
    : defaults.bevelStyle
  const direction = EXTRUSION_DIRECTIONS.includes(raw.direction as ExtrusionDirection)
    ? (raw.direction as ExtrusionDirection)
    : defaults.direction
  return normalizeExtrusion({
    depth: num(raw.depth, defaults.depth),
    direction,
    bevelStyle,
    bevelDepth: num(raw.bevelDepth, defaults.bevelDepth),
    bevelSegments: num(raw.bevelSegments, defaults.bevelSegments),
    frontMaterial: mat(raw.frontMaterial, createDefaultExtrusionMaterial(defaults.frontMaterial)),
    bevelMaterial: mat(raw.bevelMaterial, createDefaultExtrusionMaterial(defaults.bevelMaterial)),
    sideMaterial: mat(raw.sideMaterial, createDefaultExtrusionMaterial(defaults.sideMaterial)),
  })
}

export function createDefaultLayerMaterial3D(
  overrides?: Partial<LayerMaterial3DState>,
): LayerMaterial3DState {
  return {
    acceptsLights: true,
    receivesShadows: true,
    shadowStrength: 1,
    castsShadows: true,
    metallic: 0,
    roughness: 0.85,
    reflection: 0,
    ...overrides,
  }
}

export function normalizeLayerMaterial3D(mat: LayerMaterial3DState): LayerMaterial3DState {
  return {
    ...mat,
    shadowStrength: clamp(mat.shadowStrength, 0, 1),
    metallic: clamp(mat.metallic, 0, 1),
    roughness: clamp(mat.roughness, 0.04, 1),
    reflection: clamp(mat.reflection, 0, 4),
  }
}

export function hydrateLayerMaterial3DFromRecord(
  record: Record<string, unknown> | null,
): LayerMaterial3DState | null {
  if (!record || typeof record.material3d !== 'object' || record.material3d === null) {
    return null
  }
  const raw = record.material3d as Record<string, unknown>
  const d = createDefaultLayerMaterial3D()
  const receivesShadows =
    typeof raw.receivesShadows === 'boolean'
      ? raw.receivesShadows
      : typeof raw.acceptsShadows === 'boolean'
        ? raw.acceptsShadows
        : d.receivesShadows
  return normalizeLayerMaterial3D({
    acceptsLights: typeof raw.acceptsLights === 'boolean' ? raw.acceptsLights : d.acceptsLights,
    receivesShadows,
    shadowStrength:
      typeof raw.shadowStrength === 'number' && Number.isFinite(raw.shadowStrength)
        ? raw.shadowStrength
        : d.shadowStrength,
    castsShadows: typeof raw.castsShadows === 'boolean' ? raw.castsShadows : d.castsShadows,
    metallic:
      typeof raw.metallic === 'number' && Number.isFinite(raw.metallic)
        ? raw.metallic
        : d.metallic,
    roughness:
      typeof raw.roughness === 'number' && Number.isFinite(raw.roughness)
        ? raw.roughness
        : d.roughness,
    reflection:
      typeof raw.reflection === 'number' && Number.isFinite(raw.reflection)
        ? raw.reflection
        : d.reflection,
  })
}

export const MAX_SKY_ROTATION_DEG = 360_000

export function clampSkyRotation(value: number): number {
  return Number.isFinite(value) ? clamp(value, -MAX_SKY_ROTATION_DEG, MAX_SKY_ROTATION_DEG) : 0
}

export function createDefaultSky3D(): Sky3DState {
  return {
    kind: 'gradient',
    color: [0.62, 0.7, 0.82],
    topColor: [0.16, 0.3, 0.58],
    bottomColor: [0.14, 0.14, 0.16],
    mediaId: '',
    intensity: 1,
    rotationDeg: 0,
  }
}

export function createDefaultFog3D(): Fog3DState {
  return {
    mode: 'linear',
    color: [0.62, 0.7, 0.82],
    start: 400,
    end: 3000,
  }
}

export function createDefaultMotionBlur3D(): MotionBlur3DState {
  return {
    shutterDegrees: 180,
    shutterPhase: -90,
    samples: 16,
    previewSamples: 4,
    accumulateDof: true,
  }
}

export function hydrateScene3DEnvironment(raw: unknown): Scene3DEnvironmentState {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
    return { linearShading: false, sky: null, fog: null, motionBlur: null }
  }
  const obj = raw as Record<string, unknown>
  const vec3 = (v: unknown, fb: Vec3): Vec3 =>
    Array.isArray(v) && v.length >= 3 && v.slice(0, 3).every((n) => typeof n === 'number' && Number.isFinite(n))
      ? [v[0] as number, v[1] as number, v[2] as number]
      : fb
  let sky: Sky3DState | null = null
  if (obj.sky && typeof obj.sky === 'object' && !Array.isArray(obj.sky)) {
    const s = obj.sky as Record<string, unknown>
    const d = createDefaultSky3D()
    const kind: Sky3DKind = SKY3D_KINDS.includes(s.kind as Sky3DKind)
      ? (s.kind as Sky3DKind)
      : d.kind
    sky = {
      kind,
      color: vec3(s.color, d.color),
      topColor: vec3(s.topColor, d.topColor),
      bottomColor: vec3(s.bottomColor, d.bottomColor),
      mediaId: typeof s.mediaId === 'string' ? s.mediaId : '',
      intensity: typeof s.intensity === 'number' && Number.isFinite(s.intensity) ? clamp(s.intensity, 0, 8) : d.intensity,
      rotationDeg: typeof s.rotationDeg === 'number' ? clampSkyRotation(s.rotationDeg) : 0,
    }
  }
  let fog: Fog3DState | null = null
  if (obj.fog && typeof obj.fog === 'object' && !Array.isArray(obj.fog)) {
    const f = obj.fog as Record<string, unknown>
    const d = createDefaultFog3D()
    const mode: Fog3DMode = FOG3D_MODES.includes(f.mode as Fog3DMode)
      ? (f.mode as Fog3DMode)
      : d.mode
    const start = typeof f.start === 'number' && Number.isFinite(f.start) ? Math.max(0, f.start) : d.start
    const end = typeof f.end === 'number' && Number.isFinite(f.end) ? Math.max(start + 1, f.end) : Math.max(start + 1, d.end)
    fog = {
      mode,
      color: vec3(f.color, d.color),
      start,
      end,
      ...(typeof f.density === 'number' && f.density > 0 ? { density: f.density } : {}),
    }
  }
  let motionBlur: MotionBlur3DState | null = null
  if (obj.motionBlur && typeof obj.motionBlur === 'object' && !Array.isArray(obj.motionBlur)) {
    const mb = obj.motionBlur as Record<string, unknown>
    const d = createDefaultMotionBlur3D()
    const rawDeg = typeof mb.shutterDegrees === 'number' ? mb.shutterDegrees : mb.shutterAngle
    const shutterDegrees = typeof rawDeg === 'number' && Number.isFinite(rawDeg) ? clamp(rawDeg, 0, 360) : d.shutterDegrees
    const shutterPhase =
      typeof mb.shutterPhase === 'number' && Number.isFinite(mb.shutterPhase)
        ? clamp(mb.shutterPhase, -360, 360)
        : -shutterDegrees * 0.5
    const samples =
      typeof mb.samples === 'number' && Number.isFinite(mb.samples)
        ? Math.round(clamp(mb.samples, 2, 64))
        : d.samples
    const previewSamples =
      typeof mb.previewSamples === 'number' && Number.isFinite(mb.previewSamples)
        ? Math.round(clamp(mb.previewSamples, 1, 64))
        : d.previewSamples
    motionBlur = {
      shutterDegrees,
      shutterPhase,
      samples,
      previewSamples,
      accumulateDof: typeof mb.accumulateDof === 'boolean' ? mb.accumulateDof : d.accumulateDof,
    }
  }
  return {
    linearShading: obj.linearShading === true,
    sky,
    fog,
    motionBlur,
  }
}

export function createDefaultGltfModel(mediaId: string): GltfModelState {
  return {
    mediaId,
    scale: 1,
    iblIntensity: 1,
    castsShadows: true,
    receivesShadows: true,
    metallicOverride: null,
    roughnessOverride: null,
    baseColorTint: [1, 1, 1, 1],
  }
}

export const GLTF_SCALE_MIN = 1e-4
export const GLTF_SCALE_MAX = 1e5
export const GLTF_IBL_MAX = 100

export function normalizeGltfModel(model: GltfModelState): GltfModelState {
  return {
    ...model,
    scale: clamp(Number.isFinite(model.scale) ? model.scale : 1, GLTF_SCALE_MIN, GLTF_SCALE_MAX),
    iblIntensity: clamp(model.iblIntensity, 0, GLTF_IBL_MAX),
    metallicOverride:
      model.metallicOverride === null ? null : clamp(model.metallicOverride, 0, 1),
    roughnessOverride:
      model.roughnessOverride === null ? null : clamp(model.roughnessOverride, 0.04, 1),
    baseColorTint: [
      clamp(model.baseColorTint[0], 0, 1),
      clamp(model.baseColorTint[1], 0, 1),
      clamp(model.baseColorTint[2], 0, 1),
      clamp(model.baseColorTint[3], 0, 1),
    ],
  }
}
