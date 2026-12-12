export interface SessionPatchTimelineItem {
  id: string
  transform?: Record<string, unknown>
  crop?: Record<string, unknown>
  [other: string]: unknown
}

export interface SessionPatchDocLike {
  schemaVersion?: string
  metadata: {
    width: number
    height: number
    fps: number
    backgroundColor?: string
  }
  media?: Record<string, string>
  timeline: {
    tracks: unknown[]
    items: unknown[]
    transitions?: unknown[]
    keyframes?: unknown[]
    compositions?: (Record<string, unknown> & {
      id?: string
      items?: unknown[]
      keyframes?: unknown[]
      transitions?: unknown[]
    })[]
    masterBusDb?: number
    busAudioEq?: unknown
    [other: string]: unknown
  }
  [other: string]: unknown
}

type Keyed = { id?: string; itemId?: string; [field: string]: unknown }

export type SessionPatchOp =
  | { op: 'upsert'; in: string; value: Keyed; composition?: string }
  | { op: 'remove'; in: string; id: string; composition?: string }
  | { op: 'set'; key: 'metadata' | 'tracks' | 'masterBusDb' | 'busAudioEq'; value: unknown }

const sameValue = (a: unknown, b: unknown): boolean => a === b || JSON.stringify(a) === JSON.stringify(b)

function collectionOps(
  name: string,
  key: 'id' | 'itemId',
  before: Keyed[] = [],
  after: Keyed[] = [],
  composition?: string,
): SessionPatchOp[] {
  const ops: SessionPatchOp[] = []
  const old = new Map(before.map((r) => [String(r[key]), r]))
  const seen = new Set<string>()
  for (const r of after) {
    const id = String(r[key])
    seen.add(id)
    const was = old.get(id)
    if (!was || !sameValue(was, r)) {
      ops.push({ op: 'upsert', in: name, value: r, ...(composition ? { composition } : {}) })
    }
  }
  for (const id of old.keys()) {
    if (!seen.has(id)) {
      ops.push({ op: 'remove', in: name, id, ...(composition ? { composition } : {}) })
    }
  }
  return ops
}

const normalizeTracks = (tracks: unknown[]): Record<string, unknown>[] =>
  tracks.map((t) => {
    if (!t || typeof t !== 'object') return {}
    const { items: _ignored, ...rest } = t as Record<string, unknown>
    return rest
  })

/** Compute the minimal structural delta between two canonical `2.1` snapshots (used for live viewport preview diffing). */
export function computeMinimalSessionPatch(
  before: SessionPatchDocLike,
  after: SessionPatchDocLike,
): { ops: SessionPatchOp[] } | null {
  const ops: SessionPatchOp[] = []
  if (!sameValue(before.metadata, after.metadata)) {
    ops.push({ op: 'set', key: 'metadata', value: after.metadata })
  }
  const normalizedBeforeTracks = normalizeTracks(before.timeline.tracks)
  const normalizedAfterTracks = normalizeTracks(after.timeline.tracks)
  if (!sameValue(normalizedBeforeTracks, normalizedAfterTracks)) {
    ops.push({ op: 'set', key: 'tracks', value: after.timeline.tracks })
  }
  if (!sameValue(before.timeline.masterBusDb ?? 0, after.timeline.masterBusDb ?? 0)) {
    ops.push({ op: 'set', key: 'masterBusDb', value: after.timeline.masterBusDb ?? 0 })
  }
  if (!sameValue(before.timeline.busAudioEq ?? null, after.timeline.busAudioEq ?? null)) {
    ops.push({ op: 'set', key: 'busAudioEq', value: after.timeline.busAudioEq ?? null })
  }

  const b = before.timeline as {
    items?: Keyed[]
    transitions?: Keyed[]
    keyframes?: Keyed[]
    compositions?: (Keyed & { items?: Keyed[]; keyframes?: Keyed[]; transitions?: Keyed[] })[]
  }
  const a = after.timeline as {
    items?: Keyed[]
    transitions?: Keyed[]
    keyframes?: Keyed[]
    compositions?: (Keyed & { items?: Keyed[]; keyframes?: Keyed[]; transitions?: Keyed[] })[]
  }

  ops.push(...collectionOps('items', 'id', b.items, a.items))
  ops.push(...collectionOps('transitions', 'id', b.transitions, a.transitions))
  ops.push(...collectionOps('keyframes', 'itemId', b.keyframes, a.keyframes))

  const stripComp = (c: Keyed) => {
    const { items: _i, keyframes: _k, transitions: _t, ...own } = c as Record<string, unknown>
    return own
  }
  const oldComps = new Map((b.compositions ?? []).map((c) => [String(c.id), c]))
  for (const c of a.compositions ?? []) {
    const was = oldComps.get(String(c.id))
    if (!was || !sameValue(stripComp(was), stripComp(c))) {
      ops.push({ op: 'upsert', in: 'compositions', value: c })
      continue
    }
    if (was === c) continue
    ops.push(...collectionOps('items', 'id', was.items, c.items, String(c.id)))
    ops.push(...collectionOps('keyframes', 'itemId', was.keyframes, c.keyframes, String(c.id)))
    ops.push(...collectionOps('transitions', 'id', was.transitions, c.transitions, String(c.id)))
  }
  const ids = new Set((a.compositions ?? []).map((c) => String(c.id)))
  for (const id of oldComps.keys()) {
    if (!ids.has(id)) ops.push({ op: 'remove', in: 'compositions', id })
  }
  return { ops }
}

export {
  canonical21ToUiKeyframes,
  uiKeyframesToCanonical21,
} from '../../../shared/projects/migrations/canonical-keyframes.ts'
