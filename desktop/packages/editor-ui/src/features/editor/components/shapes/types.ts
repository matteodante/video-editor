export const SHAPE_MODIFIER_KINDS = [
  'repeater',
  'wigglePaths',
  'zigZag',
  'roundCorners',
  'offsetPaths',
  'mergePaths',
] as const

export type ShapeModifierKind = (typeof SHAPE_MODIFIER_KINDS)[number]

export const PATH_POINT_KINDS = ['corner', 'smooth'] as const
export type PathPointKind = (typeof PATH_POINT_KINDS)[number]

export const REPEATER_COMPOSITE_ORDERS = ['above', 'below'] as const
export type RepeaterCompositeOrder = (typeof REPEATER_COMPOSITE_ORDERS)[number]

export const OFFSET_LINE_JOINS = ['miter', 'round', 'bevel'] as const
export type OffsetLineJoin = (typeof OFFSET_LINE_JOINS)[number]

export const MERGE_PATHS_MODES = ['merge', 'add', 'subtract', 'intersect', 'exclude'] as const
export type MergePathsMode = (typeof MERGE_PATHS_MODES)[number]

export const AUTO_ORIENT_MODES = ['off', 'alongPath'] as const
export type AutoOrientMode = (typeof AUTO_ORIENT_MODES)[number]

export interface RepeaterModifierEntry {
  readonly id: string
  readonly kind: 'repeater'
  readonly enabled: boolean
  readonly copies: number
  readonly offset: number
  readonly anchor: readonly [number, number]
  readonly position: readonly [number, number]
  readonly scale: readonly [number, number]
  readonly rotation: number
  readonly startOpacity: number
  readonly endOpacity: number
  readonly composite: RepeaterCompositeOrder
}

export interface WigglePathsModifierEntry {
  readonly id: string
  readonly kind: 'wigglePaths'
  readonly enabled: boolean
  readonly size: number
  readonly detail: number
  readonly points: PathPointKind
  readonly wigglesPerSecond: number
  readonly correlation: number
  readonly temporalPhase: number
  readonly spatialPhase: number
  readonly seed: number
}

export interface ZigZagModifierEntry {
  readonly id: string
  readonly kind: 'zigZag'
  readonly enabled: boolean
  readonly size: number
  readonly ridgesPerSegment: number
  readonly points: PathPointKind
}

export interface RoundCornersModifierEntry {
  readonly id: string
  readonly kind: 'roundCorners'
  readonly enabled: boolean
  readonly radius: number
}

export interface OffsetPathsModifierEntry {
  readonly id: string
  readonly kind: 'offsetPaths'
  readonly enabled: boolean
  readonly amount: number
  readonly lineJoin: OffsetLineJoin
  readonly miterLimit: number
}

export interface MergePathsModifierEntry {
  readonly id: string
  readonly kind: 'mergePaths'
  readonly enabled: boolean
  readonly mode: MergePathsMode
}

export type ShapeModifierEntry =
  | RepeaterModifierEntry
  | WigglePathsModifierEntry
  | ZigZagModifierEntry
  | RoundCornersModifierEntry
  | OffsetPathsModifierEntry
  | MergePathsModifierEntry

function clamp(value: number, min: number, max: number, fallback: number): number {
  if (!Number.isFinite(value)) return fallback
  return Math.max(min, Math.min(max, value))
}

export function createDefaultShapeModifier(kind: ShapeModifierKind, id: string): ShapeModifierEntry {
  switch (kind) {
    case 'repeater':
      return {
        id,
        kind: 'repeater',
        enabled: true,
        copies: 3,
        offset: 0,
        anchor: [0, 0],
        position: [100, 0],
        scale: [100, 100],
        rotation: 0,
        startOpacity: 100,
        endOpacity: 100,
        composite: 'above',
      }
    case 'wigglePaths':
      return {
        id,
        kind: 'wigglePaths',
        enabled: true,
        size: 10,
        detail: 10,
        points: 'corner',
        wigglesPerSecond: 2,
        correlation: 50,
        temporalPhase: 0,
        spatialPhase: 0,
        seed: 1,
      }
    case 'zigZag':
      return {
        id,
        kind: 'zigZag',
        enabled: true,
        size: 10,
        ridgesPerSegment: 5,
        points: 'corner',
      }
    case 'roundCorners':
      return {
        id,
        kind: 'roundCorners',
        enabled: true,
        radius: 10,
      }
    case 'offsetPaths':
      return {
        id,
        kind: 'offsetPaths',
        enabled: true,
        amount: 10,
        lineJoin: 'miter',
        miterLimit: 4,
      }
    case 'mergePaths':
      return {
        id,
        kind: 'mergePaths',
        enabled: true,
        mode: 'add',
      }
  }
}

export function normalizeShapeModifier(entry: ShapeModifierEntry): ShapeModifierEntry {
  switch (entry.kind) {
    case 'repeater':
      return {
        ...entry,
        copies: clamp(entry.copies, 0, 512, 3),
        offset: Number.isFinite(entry.offset) ? entry.offset : 0,
        anchor: [
          Number.isFinite(entry.anchor[0]) ? entry.anchor[0] : 0,
          Number.isFinite(entry.anchor[1]) ? entry.anchor[1] : 0,
        ],
        position: [
          Number.isFinite(entry.position[0]) ? entry.position[0] : 0,
          Number.isFinite(entry.position[1]) ? entry.position[1] : 0,
        ],
        scale: [clamp(entry.scale[0], 0, 1000, 100), clamp(entry.scale[1], 0, 1000, 100)],
        rotation: Number.isFinite(entry.rotation) ? entry.rotation : 0,
        startOpacity: clamp(entry.startOpacity, 0, 100, 100),
        endOpacity: clamp(entry.endOpacity, 0, 100, 100),
      }
    case 'wigglePaths':
      return {
        ...entry,
        size: clamp(entry.size, 0, 500, 10),
        detail: clamp(entry.detail, 0, 100, 10),
        wigglesPerSecond: clamp(entry.wigglesPerSecond, 0, 60, 2),
        correlation: clamp(entry.correlation, 0, 100, 50),
        temporalPhase: Number.isFinite(entry.temporalPhase) ? entry.temporalPhase : 0,
        spatialPhase: Number.isFinite(entry.spatialPhase) ? entry.spatialPhase : 0,
        seed: Math.max(0, Math.floor(Number.isFinite(entry.seed) ? entry.seed : 1)),
      }
    case 'zigZag':
      return {
        ...entry,
        size: clamp(entry.size, 0, 500, 10),
        ridgesPerSegment: clamp(entry.ridgesPerSegment, 0, 256, 5),
      }
    case 'roundCorners':
      return {
        ...entry,
        radius: clamp(entry.radius, 0, 2000, 10),
      }
    case 'offsetPaths':
      return {
        ...entry,
        amount: clamp(entry.amount, -2000, 2000, 10),
        miterLimit: clamp(entry.miterLimit, 1, 100, 4),
      }
    case 'mergePaths':
      return { ...entry }
  }
}

export function addShapeModifier(
  stack: readonly ShapeModifierEntry[],
  kind: ShapeModifierKind,
  id: string,
): ShapeModifierEntry[] {
  return [...stack, createDefaultShapeModifier(kind, id)]
}

export function removeShapeModifier(
  stack: readonly ShapeModifierEntry[],
  id: string,
): ShapeModifierEntry[] {
  return stack.filter((entry) => entry.id !== id)
}

export function toggleShapeModifier(
  stack: readonly ShapeModifierEntry[],
  id: string,
  enabled?: boolean,
): ShapeModifierEntry[] {
  return stack.map((entry) =>
    entry.id === id ? { ...entry, enabled: enabled ?? !entry.enabled } : entry,
  )
}

export function moveShapeModifier(
  stack: readonly ShapeModifierEntry[],
  id: string,
  direction: 'up' | 'down',
): ShapeModifierEntry[] {
  const index = stack.findIndex((entry) => entry.id === id)
  if (index < 0) return [...stack]
  const target = direction === 'up' ? index - 1 : index + 1
  if (target < 0 || target >= stack.length) return [...stack]
  const next = [...stack]
  const [moved] = next.splice(index, 1)
  if (moved) next.splice(target, 0, moved)
  return next
}

export function updateShapeModifier<T extends ShapeModifierEntry>(
  stack: readonly ShapeModifierEntry[],
  id: string,
  updater: (entry: ShapeModifierEntry) => T,
): ShapeModifierEntry[] {
  return stack.map((entry) => (entry.id === id ? normalizeShapeModifier(updater(entry)) : entry))
}
