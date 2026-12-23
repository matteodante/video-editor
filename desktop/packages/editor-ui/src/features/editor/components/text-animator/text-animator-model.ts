import type {
  TextAnimatorAnimatableProperty,
  TextSelectorAnimatableProperty,
} from '@/types/keyframe'
import type {
  TextAnimator,
  TextAnimatorProperties,
  TextAnimatorPropertyKey,
  TextPath,
  TextPathVertex,
  TextRangeSelector,
  TextSelector,
  TextWigglySelector,
} from '@/types/text-animator'

export const ANIMATOR_PROPERTY_KEYS: readonly TextAnimatorPropertyKey[] = [
  'position',
  'scale',
  'rotation',
  'skew',
  'skewAxis',
  'tracking',
  'fillColor',
  'strokeColor',
  'opacity',
  'blur',
]

export const SELECTOR_MODES = [
  'add',
  'subtract',
  'intersect',
  'min',
  'max',
  'difference',
] as const

export const SELECTOR_BASES = [
  'characters',
  'charactersExcludingSpaces',
  'words',
  'lines',
] as const

export const RANGE_UNITS = ['percent', 'index'] as const

export const RANGE_SHAPES = [
  'square',
  'rampUp',
  'rampDown',
  'triangle',
  'round',
  'smooth',
] as const

function nextId(prefix: string, existingIds: readonly string[]): string {
  const taken = new Set(existingIds)
  let n = existingIds.length + 1
  while (taken.has(`${prefix}-${n}`)) {
    n += 1
  }
  return `${prefix}-${n}`
}

export function createDefaultRangeSelector(existingIds: readonly string[] = []): TextRangeSelector {
  return {
    type: 'range',
    id: nextId('range', existingIds),
    mode: 'add',
    basedOn: 'characters',
    units: 'percent',
    start: 0,
    end: 100,
    offset: 0,
    shape: 'square',
    smoothness: 100,
    easeHigh: 0,
    easeLow: 0,
    randomizeOrder: false,
    randomSeed: 0,
    amount: 100,
  }
}

export function createDefaultWigglySelector(
  existingIds: readonly string[] = [],
): TextWigglySelector {
  return {
    type: 'wiggly',
    id: nextId('wiggly', existingIds),
    mode: 'add',
    basedOn: 'characters',
    maxAmount: 100,
    minAmount: -100,
    wigglesPerSecond: 2,
    correlation: 50,
    temporalPhase: 0,
    spatialPhase: 0,
    lockDimensions: true,
    randomSeed: 0,
  }
}

export function createDefaultTextAnimator(
  existing: readonly TextAnimator[],
  name: string,
): TextAnimator {
  return {
    id: nextId(
      'anim',
      existing.map((a) => a.id),
    ),
    name,
    enabled: true,
    properties: {
      position: [0, -24],
      opacity: 0,
    },
    selectors: [createDefaultRangeSelector()],
  }
}

export function createDefaultTextPath(): TextPath {
  return {
    vertices: [
      {
        position: [0.06, 0.72],
        inHandle: [0, 0],
        outHandle: [0.22, -0.42],
      },
      {
        position: [0.94, 0.72],
        inHandle: [-0.22, -0.42],
        outHandle: [0, 0],
      },
    ],
    closed: false,
    reversed: false,
    perpendicular: true,
    forceAlignment: false,
    firstMargin: 0,
    lastMargin: 0,
  }
}

function defaultPropertyValue<K extends TextAnimatorPropertyKey>(
  key: K,
): NonNullable<TextAnimatorProperties[K]> {
  switch (key) {
    case 'position':
      return [0, -24] as NonNullable<TextAnimatorProperties[K]>
    case 'scale':
      return [120, 120] as NonNullable<TextAnimatorProperties[K]>
    case 'rotation':
      return 15 as NonNullable<TextAnimatorProperties[K]>
    case 'skew':
      return 12 as NonNullable<TextAnimatorProperties[K]>
    case 'skewAxis':
      return 0 as NonNullable<TextAnimatorProperties[K]>
    case 'tracking':
      return 8 as NonNullable<TextAnimatorProperties[K]>
    case 'fillColor':
      return '#ff9500' as NonNullable<TextAnimatorProperties[K]>
    case 'strokeColor':
      return '#111827' as NonNullable<TextAnimatorProperties[K]>
    case 'opacity':
      return 0 as NonNullable<TextAnimatorProperties[K]>
    case 'blur':
      return 8 as NonNullable<TextAnimatorProperties[K]>
  }
}

export function addAnimatorProperty(
  animator: TextAnimator,
  key: TextAnimatorPropertyKey,
): TextAnimator {
  if (animator.properties[key] !== undefined) return animator
  return {
    ...animator,
    properties: {
      ...animator.properties,
      [key]: defaultPropertyValue(key),
    },
  }
}

export function removeAnimatorProperty(
  animator: TextAnimator,
  key: TextAnimatorPropertyKey,
): TextAnimator {
  if (animator.properties[key] === undefined) return animator
  const nextProps: TextAnimatorProperties = { ...animator.properties }
  delete nextProps[key]
  return {
    ...animator,
    properties: nextProps,
  }
}

export function moveAnimatorInList(
  animators: readonly TextAnimator[],
  index: number,
  direction: -1 | 1,
): TextAnimator[] {
  const target = index + direction
  if (index < 0 || index >= animators.length || target < 0 || target >= animators.length) {
    return [...animators]
  }
  const next = [...animators]
  const item = next[index]
  const other = next[target]
  if (!item || !other) return next
  next[index] = other
  next[target] = item
  return next
}

export function insertTextPathMidpoint(path: TextPath, segmentIndex?: number): TextPath {
  const verts = path.vertices
  if (verts.length < 2) return path
  const seg = segmentIndex ?? verts.length - 2
  const a = verts[seg]
  const b = verts[(seg + 1) % verts.length]
  if (!a || !b) return path

  const p0 = a.position
  const p1: [number, number] = [a.position[0] + a.outHandle[0], a.position[1] + a.outHandle[1]]
  const p2: [number, number] = [b.position[0] + b.inHandle[0], b.position[1] + b.inHandle[1]]
  const p3 = b.position

  // Exact de Casteljau subdivision at t = 0.5
  const m01: [number, number] = [0.5 * (p0[0] + p1[0]), 0.5 * (p0[1] + p1[1])]
  const m12: [number, number] = [0.5 * (p1[0] + p2[0]), 0.5 * (p1[1] + p2[1])]
  const m23: [number, number] = [0.5 * (p2[0] + p3[0]), 0.5 * (p2[1] + p3[1])]
  const q0: [number, number] = [0.5 * (m01[0] + m12[0]), 0.5 * (m01[1] + m12[1])]
  const q1: [number, number] = [0.5 * (m12[0] + m23[0]), 0.5 * (m12[1] + m23[1])]
  const mid: [number, number] = [0.5 * (q0[0] + q1[0]), 0.5 * (q0[1] + q1[1])]

  const updatedA: TextPathVertex = {
    ...a,
    outHandle: [m01[0] - p0[0], m01[1] - p0[1]],
  }
  const inserted: TextPathVertex = {
    position: mid,
    inHandle: [q0[0] - mid[0], q0[1] - mid[1]],
    outHandle: [q1[0] - mid[0], q1[1] - mid[1]],
  }
  const updatedB: TextPathVertex = {
    ...b,
    inHandle: [m23[0] - p3[0], m23[1] - p3[1]],
  }

  const nextVerts = [...verts]
  nextVerts[seg] = updatedA
  const nextIdx = (seg + 1) % verts.length
  nextVerts[nextIdx] = updatedB
  nextVerts.splice(seg + 1, 0, inserted)
  return { ...path, vertices: nextVerts }
}

export function removeTextPathVertex(path: TextPath, index: number): TextPath {
  if (path.vertices.length <= 2 || index < 0 || index >= path.vertices.length) {
    return path
  }
  const nextVerts = path.vertices.filter((_, i) => i !== index)
  return { ...path, vertices: nextVerts }
}

export function buildTextPathSvgD(
  vertices: readonly TextPathVertex[],
  closed: boolean,
  toScreen: (norm: [number, number]) => [number, number],
): string {
  const first = vertices[0]
  if (!first || vertices.length < 2) return ''
  const [sx, sy] = toScreen(first.position)
  const parts: string[] = [`M ${sx.toFixed(2)} ${sy.toFixed(2)}`]
  const segCount = closed ? vertices.length : vertices.length - 1
  for (let i = 0; i < segCount; i += 1) {
    const a = vertices[i]
    const b = vertices[(i + 1) % vertices.length]
    if (!a || !b) continue
    const c1 = toScreen([a.position[0] + a.outHandle[0], a.position[1] + a.outHandle[1]])
    const c2 = toScreen([b.position[0] + b.inHandle[0], b.position[1] + b.inHandle[1]])
    const end = toScreen(b.position)
    parts.push(
      `C ${c1[0].toFixed(2)} ${c1[1].toFixed(2)}, ${c2[0].toFixed(2)} ${c2[1].toFixed(2)}, ${end[0].toFixed(2)} ${end[1].toFixed(2)}`,
    )
  }
  if (closed) {
    parts.push('Z')
  }
  return parts.join(' ')
}

export function textAnimatorPropertyKey(
  animatorId: string,
  prop: string,
): TextAnimatorAnimatableProperty {
  return `textAnimator:${animatorId}:${prop}`
}

export function textSelectorParamKey(
  animatorId: string,
  selectorId: string,
  param: string,
): TextSelectorAnimatableProperty {
  return `textSelector:${animatorId}:${selectorId}:${param}`
}

export function collectAnimatorKeyframeProperties(animator: TextAnimator): string[] {
  const keys: string[] = [
    'position',
    'positionX',
    'positionY',
    'scale',
    'scaleX',
    'scaleY',
    'rotation',
    'skew',
    'skewAxis',
    'tracking',
    'fillColor',
    'strokeColor',
    'opacity',
    'blur',
  ].map((p) => textAnimatorPropertyKey(animator.id, p))

  for (const sel of animator.selectors) {
    const params =
      sel.type === 'range'
        ? ['start', 'end', 'offset', 'smoothness', 'easeHigh', 'easeLow', 'amount']
        : [
            'maxAmount',
            'minAmount',
            'wigglesPerSecond',
            'correlation',
            'temporalPhase',
            'spatialPhase',
          ]
    for (const param of params) {
      keys.push(textSelectorParamKey(animator.id, sel.id, param))
    }
  }
  return keys
}

export function updateSelectorInAnimator(
  animator: TextAnimator,
  selectorId: string,
  updater: (selector: TextSelector) => TextSelector,
): TextAnimator {
  return {
    ...animator,
    selectors: animator.selectors.map((sel) => (sel.id === selectorId ? updater(sel) : sel)),
  }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/**
 * Applies to `target` only what differs between `before` and `after`, field by field. Lists are
 * matched by position, an entry added to or removed from the end or the middle is added to or
 * removed from the target in the same place, and what the target has more of stays. An `id` always
 * stays the target's own, and an entry of another `type` is left as it is.
 */
export function applyChangedFields<T>(target: T, before: T, after: T): T {
  if (target === before) return after
  return mergeChange(target, before, after) as T
}

function idOf(value: unknown): unknown {
  return isRecord(value) ? value.id : undefined
}

/** An added entry keeps its `id` unless the target already has one of its own with that name. */
function withFreeId(entry: unknown, taken: Set<unknown>): unknown {
  const id = idOf(entry)
  if (typeof id !== 'string' || !isRecord(entry)) return entry
  const names = [...taken].filter((name): name is string => typeof name === 'string')
  const freeId = taken.has(id) ? nextId(id.replace(/-[0-9]+$/, ''), names) : id
  taken.add(freeId)
  return { ...entry, id: freeId }
}

function mergeList(target: unknown[], before: unknown[], after: unknown[]): unknown[] {
  if (before.length === after.length) {
    return target.map((entry, i) => (i < before.length ? mergeChange(entry, before[i], after[i]) : entry))
  }
  const beforeIds = new Set(before.map(idOf))
  const afterIds = new Set(after.map(idOf))
  if (beforeIds.has(undefined) || afterIds.has(undefined)) return target
  const kept = target.filter((_, i) => i >= before.length || afterIds.has(idOf(before[i])))
  const taken = new Set(kept.map(idOf))
  const added = after.filter((entry) => !beforeIds.has(idOf(entry)))
  return [...kept, ...added.map((entry) => withFreeId(entry, taken))]
}

function mergeChange(target: unknown, before: unknown, after: unknown): unknown {
  if (JSON.stringify(before) === JSON.stringify(after)) return target
  if (Array.isArray(target) && Array.isArray(before) && Array.isArray(after)) {
    return mergeList(target, before, after)
  }
  if (isRecord(target) && isRecord(before) && isRecord(after)) {
    if (target.type !== before.type) return target
    const next: Record<string, unknown> = { ...target }
    for (const key of new Set([...Object.keys(before), ...Object.keys(after)])) {
      if (key === 'id') continue
      if (!(key in after)) delete next[key]
      else next[key] = mergeChange(target[key], before[key], after[key])
    }
    return next
  }
  return after
}
