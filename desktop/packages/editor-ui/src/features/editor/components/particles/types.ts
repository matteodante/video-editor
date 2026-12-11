export type Vec3 = readonly [number, number, number]
export type RgbaColor = readonly [number, number, number, number]

export const EMITTER_SHAPE_KINDS = ['point', 'box', 'sphere', 'layer'] as const
export type EmitterShapeKind = (typeof EMITTER_SHAPE_KINDS)[number]

export type EmitterShapeConfig =
  | { readonly kind: 'point' }
  | { readonly kind: 'box'; readonly size: Vec3 }
  | { readonly kind: 'sphere'; readonly radius: number }
  | { readonly kind: 'layer'; readonly width: number; readonly height: number }

export const SPRITE_KINDS = ['softCircle', 'spark', 'smoke', 'star', 'texture'] as const
export type SpriteKind = (typeof SPRITE_KINDS)[number]

export const PARTICLE_BLEND_MODES = ['alpha', 'additive'] as const
export type ParticleBlendMode = (typeof PARTICLE_BLEND_MODES)[number]

export const PARTICLE_PRESET_IDS = ['sparks', 'snow', 'dust', 'smoke'] as const
export type ParticlePresetId = (typeof PARTICLE_PRESET_IDS)[number]

export const MAX_PARTICLES_LIMIT = 100_000
export const MAX_CURVE_STOPS = 16

export type SizeOverLifeStop = readonly [number, number]
export type ColorOverLifeStop = readonly [number, RgbaColor]

export interface ParticlePhysicsConfig {
  readonly gravity: Vec3
  readonly drag: number
  readonly turbulenceStrength: number
  readonly turbulenceScale: number
  readonly turbulenceSpeed: number
}

export interface ParticleVisualConfig {
  readonly sizeOverLife: readonly SizeOverLifeStop[]
  readonly colorOverLife: readonly ColorOverLifeStop[]
  readonly spriteKind: SpriteKind
  readonly motionBlurStretch: number
  readonly blendMode: ParticleBlendMode
}

export interface ParticleSystemConfig {
  readonly emitterShape: EmitterShapeConfig
  readonly emitterOrigin: Vec3
  readonly emitterDirection: Vec3
  readonly emitterSpreadDeg: number
  readonly initialSpeed: number
  readonly speedRandomness: number
  readonly physics: ParticlePhysicsConfig
  readonly visual: ParticleVisualConfig
  readonly seed: number
  readonly birthRate: number
  readonly lifetimeSec: number
  readonly lifetimeRandomness: number
  readonly maxParticles: number
  readonly substepsPerFrame: number
}

export const PARTICLE_PRESETS: Readonly<Record<ParticlePresetId, ParticleSystemConfig>> = {
  sparks: {
    emitterShape: { kind: 'point' },
    emitterOrigin: [0, 0, 0],
    emitterDirection: [0, -1, 0],
    emitterSpreadDeg: 42,
    initialSpeed: 320,
    speedRandomness: 0.4,
    physics: {
      gravity: [0, 420, 0],
      drag: 0.45,
      turbulenceStrength: 140,
      turbulenceScale: 0.01,
      turbulenceSpeed: 1.2,
    },
    visual: {
      sizeOverLife: [
        [0, 8],
        [0.2, 6.5],
        [1, 1],
      ],
      colorOverLife: [
        [0, [1, 0.98, 0.82, 1]],
        [0.35, [1, 0.62, 0.16, 0.95]],
        [0.8, [0.95, 0.22, 0.05, 0.6]],
        [1, [0.4, 0.05, 0.02, 0]],
      ],
      spriteKind: 'spark',
      motionBlurStretch: 1,
      blendMode: 'additive',
    },
    seed: 42,
    birthRate: 1500,
    lifetimeSec: 1.8,
    lifetimeRandomness: 0.25,
    maxParticles: 25_000,
    substepsPerFrame: 1,
  },
  snow: {
    emitterShape: { kind: 'box', size: [1400, 80, 700] },
    emitterOrigin: [0, -420, 0],
    emitterDirection: [0, 1, 0],
    emitterSpreadDeg: 25,
    initialSpeed: 75,
    speedRandomness: 0.35,
    physics: {
      gravity: [0, 38, 0],
      drag: 0.6,
      turbulenceStrength: 65,
      turbulenceScale: 0.004,
      turbulenceSpeed: 0.35,
    },
    visual: {
      sizeOverLife: [
        [0, 0],
        [0.12, 9],
        [0.88, 9],
        [1, 0],
      ],
      colorOverLife: [
        [0, [0.95, 0.98, 1, 0]],
        [0.15, [0.95, 0.98, 1, 0.9]],
        [0.85, [0.92, 0.96, 1, 0.85]],
        [1, [0.92, 0.96, 1, 0]],
      ],
      spriteKind: 'softCircle',
      motionBlurStretch: 0.15,
      blendMode: 'alpha',
    },
    seed: 108,
    birthRate: 800,
    lifetimeSec: 5,
    lifetimeRandomness: 0.2,
    maxParticles: 10_000,
    substepsPerFrame: 1,
  },
  dust: {
    emitterShape: { kind: 'sphere', radius: 420 },
    emitterOrigin: [0, 0, 0],
    emitterDirection: [0, -1, 0],
    emitterSpreadDeg: 180,
    initialSpeed: 18,
    speedRandomness: 0.6,
    physics: {
      gravity: [0, -4, 0],
      drag: 0.85,
      turbulenceStrength: 32,
      turbulenceScale: 0.005,
      turbulenceSpeed: 0.25,
    },
    visual: {
      sizeOverLife: [
        [0, 0],
        [0.2, 5],
        [0.8, 5],
        [1, 0],
      ],
      colorOverLife: [
        [0, [1, 0.96, 0.88, 0]],
        [0.25, [1, 0.96, 0.88, 0.55]],
        [0.75, [0.95, 0.92, 0.85, 0.45]],
        [1, [0.95, 0.92, 0.85, 0]],
      ],
      spriteKind: 'softCircle',
      motionBlurStretch: 0,
      blendMode: 'alpha',
    },
    seed: 314,
    birthRate: 450,
    lifetimeSec: 4.5,
    lifetimeRandomness: 0.3,
    maxParticles: 6000,
    substepsPerFrame: 1,
  },
  smoke: {
    emitterShape: { kind: 'layer', width: 90, height: 90 },
    emitterOrigin: [0, 120, 0],
    emitterDirection: [0, -1, 0],
    emitterSpreadDeg: 24,
    initialSpeed: 110,
    speedRandomness: 0.3,
    physics: {
      gravity: [0, -35, 0],
      drag: 0.55,
      turbulenceStrength: 95,
      turbulenceScale: 0.006,
      turbulenceSpeed: 0.5,
    },
    visual: {
      sizeOverLife: [
        [0, 22],
        [0.4, 58],
        [1, 110],
      ],
      colorOverLife: [
        [0, [0.75, 0.77, 0.8, 0]],
        [0.18, [0.7, 0.72, 0.76, 0.42]],
        [0.75, [0.55, 0.58, 0.62, 0.25]],
        [1, [0.45, 0.48, 0.52, 0]],
      ],
      spriteKind: 'smoke',
      motionBlurStretch: 0,
      blendMode: 'alpha',
    },
    seed: 777,
    birthRate: 180,
    lifetimeSec: 3.5,
    lifetimeRandomness: 0.2,
    maxParticles: 2000,
    substepsPerFrame: 1,
  },
}

export const DEFAULT_PARTICLE_SYSTEM_CONFIG: ParticleSystemConfig = PARTICLE_PRESETS.sparks

function clamp(value: number, min: number, max: number): number {
  if (!Number.isFinite(value)) return min
  return Math.min(max, Math.max(min, value))
}

function sanitizeVec3(v: Vec3): Vec3 {
  return [
    Number.isFinite(v[0]) ? v[0] : 0,
    Number.isFinite(v[1]) ? v[1] : 0,
    Number.isFinite(v[2]) ? v[2] : 0,
  ]
}

export function normalizeEmitterShape(shape: EmitterShapeConfig): EmitterShapeConfig {
  switch (shape.kind) {
    case 'point':
      return { kind: 'point' }
    case 'box':
      return {
        kind: 'box',
        size: [
          Math.max(0, Number.isFinite(shape.size[0]) ? shape.size[0] : 0),
          Math.max(0, Number.isFinite(shape.size[1]) ? shape.size[1] : 0),
          Math.max(0, Number.isFinite(shape.size[2]) ? shape.size[2] : 0),
        ],
      }
    case 'sphere':
      return {
        kind: 'sphere',
        radius: Math.max(0, Number.isFinite(shape.radius) ? shape.radius : 0),
      }
    case 'layer':
      return {
        kind: 'layer',
        width: Math.max(0, Number.isFinite(shape.width) ? shape.width : 0),
        height: Math.max(0, Number.isFinite(shape.height) ? shape.height : 0),
      }
  }
}

export function createShapeOfKind(
  kind: EmitterShapeKind,
  previous?: EmitterShapeConfig,
): EmitterShapeConfig {
  switch (kind) {
    case 'point':
      return { kind: 'point' }
    case 'box':
      return previous?.kind === 'box' ? previous : { kind: 'box', size: [300, 120, 300] }
    case 'sphere':
      return previous?.kind === 'sphere' ? previous : { kind: 'sphere', radius: 160 }
    case 'layer':
      return previous?.kind === 'layer' ? previous : { kind: 'layer', width: 240, height: 140 }
  }
}

export function normalizeParticleConfig(config: ParticleSystemConfig): ParticleSystemConfig {
  const sizeStops = [...config.visual.sizeOverLife]
    .filter(([t, s]) => Number.isFinite(t) && Number.isFinite(s))
    .map(([t, s]): SizeOverLifeStop => [clamp(t, 0, 1), Math.max(0, s)])
    .sort((a, b) => a[0] - b[0])
    .slice(0, MAX_CURVE_STOPS)

  const colorStops = [...config.visual.colorOverLife]
    .filter(([t, c]) => Number.isFinite(t) && c.every((ch) => Number.isFinite(ch)))
    .map(
      ([t, c]): ColorOverLifeStop => [
        clamp(t, 0, 1),
        [Math.max(0, c[0]), Math.max(0, c[1]), Math.max(0, c[2]), clamp(c[3], 0, 1)],
      ],
    )
    .sort((a, b) => a[0] - b[0])
    .slice(0, MAX_CURVE_STOPS)

  return {
    emitterShape: normalizeEmitterShape(config.emitterShape),
    emitterOrigin: sanitizeVec3(config.emitterOrigin),
    emitterDirection: sanitizeVec3(config.emitterDirection),
    emitterSpreadDeg: clamp(config.emitterSpreadDeg, 0, 180),
    initialSpeed: Math.max(0, Number.isFinite(config.initialSpeed) ? config.initialSpeed : 0),
    speedRandomness: clamp(config.speedRandomness, 0, 1),
    physics: {
      gravity: sanitizeVec3(config.physics.gravity),
      drag: Math.max(0, Number.isFinite(config.physics.drag) ? config.physics.drag : 0),
      turbulenceStrength: Number.isFinite(config.physics.turbulenceStrength)
        ? config.physics.turbulenceStrength
        : 0,
      turbulenceScale: Math.max(
        0,
        Number.isFinite(config.physics.turbulenceScale) ? config.physics.turbulenceScale : 0,
      ),
      turbulenceSpeed: Number.isFinite(config.physics.turbulenceSpeed)
        ? config.physics.turbulenceSpeed
        : 0,
    },
    visual: {
      sizeOverLife: sizeStops.length > 0 ? sizeStops : [[0, 8], [1, 0]],
      colorOverLife:
        colorStops.length > 0
          ? colorStops
          : [
              [0, [1, 1, 1, 1]],
              [1, [1, 1, 1, 0]],
            ],
      spriteKind: config.visual.spriteKind,
      motionBlurStretch: clamp(config.visual.motionBlurStretch, 0, 10),
      blendMode: config.visual.blendMode,
    },
    seed: Math.max(0, Math.min(0xffffffff, Math.floor(Number.isFinite(config.seed) ? config.seed : 0))),
    birthRate: Math.max(0, Number.isFinite(config.birthRate) ? config.birthRate : 0),
    lifetimeSec: Math.max(0.05, Number.isFinite(config.lifetimeSec) ? config.lifetimeSec : 1),
    lifetimeRandomness: clamp(config.lifetimeRandomness, 0, 0.95),
    maxParticles: Math.round(clamp(config.maxParticles, 0, MAX_PARTICLES_LIMIT)),
    substepsPerFrame: Math.round(clamp(config.substepsPerFrame, 1, 8)),
  }
}

export function applyParticlePreset(preset: ParticlePresetId): ParticleSystemConfig {
  return structuredClone(PARTICLE_PRESETS[preset])
}

export function addSizeStop(
  stops: readonly SizeOverLifeStop[],
  t: number,
  size: number,
): readonly SizeOverLifeStop[] {
  if (stops.length >= MAX_CURVE_STOPS) return stops
  return [...stops, [clamp(t, 0, 1), Math.max(0, size)] as const].sort((a, b) => a[0] - b[0])
}

export function updateSizeStop(
  stops: readonly SizeOverLifeStop[],
  index: number,
  t: number,
  size: number,
): readonly SizeOverLifeStop[] {
  return stops
    .map((stop, i) => (i === index ? ([clamp(t, 0, 1), Math.max(0, size)] as const) : stop))
    .sort((a, b) => a[0] - b[0])
}

export function removeSizeStop(
  stops: readonly SizeOverLifeStop[],
  index: number,
): readonly SizeOverLifeStop[] {
  if (stops.length <= 1) return stops
  return stops.filter((_, i) => i !== index)
}

export function addColorStop(
  stops: readonly ColorOverLifeStop[],
  t: number,
  color: RgbaColor,
): readonly ColorOverLifeStop[] {
  if (stops.length >= MAX_CURVE_STOPS) return stops
  return [...stops, [clamp(t, 0, 1), color] as const].sort((a, b) => a[0] - b[0])
}

export function updateColorStop(
  stops: readonly ColorOverLifeStop[],
  index: number,
  t: number,
  color: RgbaColor,
): readonly ColorOverLifeStop[] {
  return stops
    .map((stop, i) => (i === index ? ([clamp(t, 0, 1), color] as const) : stop))
    .sort((a, b) => a[0] - b[0])
}

export function removeColorStop(
  stops: readonly ColorOverLifeStop[],
  index: number,
): readonly ColorOverLifeStop[] {
  if (stops.length <= 1) return stops
  return stops.filter((_, i) => i !== index)
}

export function rgbaToHex(color: RgbaColor): string {
  const toByte = (v: number) =>
    Math.round(clamp(v, 0, 1) * 255)
      .toString(16)
      .padStart(2, '0')
  return `#${toByte(color[0])}${toByte(color[1])}${toByte(color[2])}`
}

export function hexToRgba(hex: string, alpha: number): RgbaColor {
  const cleaned = hex.replace(/^#/, '')
  if (cleaned.length !== 6) return [1, 1, 1, clamp(alpha, 0, 1)]
  const r = Number.parseInt(cleaned.slice(0, 2), 16) / 255
  const g = Number.parseInt(cleaned.slice(2, 4), 16) / 255
  const b = Number.parseInt(cleaned.slice(4, 6), 16) / 255
  if (!Number.isFinite(r) || !Number.isFinite(g) || !Number.isFinite(b)) {
    return [1, 1, 1, clamp(alpha, 0, 1)]
  }
  return [r, g, b, clamp(alpha, 0, 1)]
}

export function buildColorRampCss(stops: readonly ColorOverLifeStop[]): string {
  if (stops.length === 0) return 'linear-gradient(90deg, #ffffff 0%, transparent 100%)'
  const parts = stops.map(([t, c]) => {
    const r = Math.round(clamp(c[0], 0, 1) * 255)
    const g = Math.round(clamp(c[1], 0, 1) * 255)
    const b = Math.round(clamp(c[2], 0, 1) * 255)
    const a = clamp(c[3], 0, 1).toFixed(2)
    return `rgba(${r}, ${g}, ${b}, ${a}) ${(clamp(t, 0, 1) * 100).toFixed(1)}%`
  })
  return `linear-gradient(90deg, ${parts.join(', ')})`
}

export interface OverlayCameraProjection {
  readonly eye: Vec3
  readonly target: Vec3
  readonly focalLengthPx: number
}

export function defaultOverlayCamera(canvasSize: readonly [number, number]): OverlayCameraProjection {
  const focal = (canvasSize[0] * 50) / 36
  return {
    eye: [0, 0, -focal],
    target: [0, 0, 0],
    focalLengthPx: focal,
  }
}

/**
 * Projects a 3D AE-world point (`+X` right, `+Y` down, `+Z` into screen) into 2D viewport pixels.
 */
export function projectEmitterPoint(
  point: Vec3,
  viewportSize: readonly [number, number],
  canvasSize: readonly [number, number],
  camera?: OverlayCameraProjection,
): readonly [number, number, number] | null {
  const cam = camera ?? defaultOverlayCamera(canvasSize)
  const fx = cam.target[0] - cam.eye[0]
  const fy = cam.target[1] - cam.eye[1]
  const fz = cam.target[2] - cam.eye[2]
  const flen = Math.hypot(fx, fy, fz)
  const forward: Vec3 = flen > 1e-6 ? [fx / flen, fy / flen, fz / flen] : [0, 0, 1]

  // World up in AE coordinates is -Y.
  const worldUp: Vec3 = [0, -1, 0]
  let rx = forward[1] * worldUp[2] - forward[2] * worldUp[1]
  let ry = forward[2] * worldUp[0] - forward[0] * worldUp[2]
  let rz = forward[0] * worldUp[1] - forward[1] * worldUp[0]
  const rlen = Math.hypot(rx, ry, rz)
  if (rlen < 1e-6) {
    rx = 1
    ry = 0
    rz = 0
  } else {
    rx /= rlen
    ry /= rlen
    rz /= rlen
  }
  const ux = ry * forward[2] - rz * forward[1]
  const uy = rz * forward[0] - rx * forward[2]
  const uz = rx * forward[1] - ry * forward[0]

  const dx = point[0] - cam.eye[0]
  const dy = point[1] - cam.eye[1]
  const dz = point[2] - cam.eye[2]

  const vx = dx * rx + dy * ry + dz * rz
  const vy = dx * ux + dy * uy + dz * uz
  const vz = dx * forward[0] + dy * forward[1] + dz * forward[2]
  if (vz <= 1.0) return null

  const scaleX = viewportSize[0] / Math.max(canvasSize[0], 1)
  const scaleY = viewportSize[1] / Math.max(canvasSize[1], 1)
  const px = viewportSize[0] * 0.5 + (vx * cam.focalLengthPx * scaleX) / vz
  const py = viewportSize[1] * 0.5 - (vy * cam.focalLengthPx * scaleY) / vz
  return [px, py, vz]
}
