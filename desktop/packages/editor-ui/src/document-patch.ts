/**
 * The editor's document as the engine takes it (M3, D21): the patch between two versions of the project file
 * (0.1.11's shape), the records compared by id in each collection the engine's `editor_core::document` names. The
 * editor's stores keep unchanged records as the same objects (immutable updates), so a record is compared by identity
 * first and by its text only when the object changed. What a patch cannot say (a change elsewhere in the file) answers
 * `null`: the caller sends a snapshot.
 */

/** The parts of a project file a patch speaks of. */
export interface ProjectFile {
  metadata: unknown
  timeline: {
    tracks: Keyed[]
    items: Keyed[]
    transitions?: Keyed[]
    keyframes?: Keyed[]
    compositions?: (Keyed & { items?: Keyed[]; keyframes?: Keyed[]; transitions?: Keyed[] })[]
    [other: string]: unknown
  }
  [other: string]: unknown
}

type Keyed = { id?: string; itemId?: string; [field: string]: unknown }

export type Op =
  | { op: 'upsert'; in: string; value: Keyed; composition?: string }
  | { op: 'remove'; in: string; id: string; composition?: string }
  | { op: 'set'; key: 'metadata' | 'tracks' | 'masterBusDb' | 'busAudioEq'; value: unknown }

const same = (a: unknown, b: unknown) => a === b || JSON.stringify(a) === JSON.stringify(b)

/** The operations that take `before` to `after` in one collection (`key`: the field records are named by). */
function collectionOps(name: string, key: 'id' | 'itemId', before: Keyed[] = [], after: Keyed[] = [], composition?: string): Op[] {
  const ops: Op[] = []
  const old = new Map(before.map((r) => [String(r[key]), r]))
  const seen = new Set<string>()
  for (const r of after) {
    const id = String(r[key])
    seen.add(id)
    const was = old.get(id)
    if (!was || !same(was, r)) ops.push({ op: 'upsert', in: name, value: r, ...(composition ? { composition } : {}) })
  }
  for (const id of old.keys()) if (!seen.has(id)) ops.push({ op: 'remove', in: name, id, ...(composition ? { composition } : {}) })
  return ops
}

/** The patch from `before` to `after`, or `null` when only a snapshot can say it. */
export function patchOf(before: ProjectFile, after: ProjectFile): { ops: Op[] } | null {
  const outside = (f: ProjectFile) => {
    const { metadata: _m, timeline, ...rest } = f
    const {
      tracks: _t,
      items: _i,
      transitions: _r,
      keyframes: _k,
      compositions: _c,
      masterBusDb: _mb,
      busAudioEq: _eq,
      ...others
    } = timeline
    return [rest, others]
  }
  if (!same(outside(before), outside(after))) return null
  const ops: Op[] = []
  if (!same(before.metadata, after.metadata)) ops.push({ op: 'set', key: 'metadata', value: after.metadata })
  if (!same(before.timeline.tracks, after.timeline.tracks)) ops.push({ op: 'set', key: 'tracks', value: after.timeline.tracks })
  if (!same(before.timeline.masterBusDb ?? 0, after.timeline.masterBusDb ?? 0)) {
    ops.push({ op: 'set', key: 'masterBusDb', value: after.timeline.masterBusDb ?? 0 })
  }
  if (!same(before.timeline.busAudioEq ?? null, after.timeline.busAudioEq ?? null)) {
    ops.push({ op: 'set', key: 'busAudioEq', value: after.timeline.busAudioEq ?? null })
  }
  const b = before.timeline
  const a = after.timeline
  ops.push(...collectionOps('items', 'id', b.items, a.items))
  ops.push(...collectionOps('transitions', 'id', b.transitions, a.transitions))
  ops.push(...collectionOps('keyframes', 'itemId', b.keyframes, a.keyframes))
  // a composition's own fields (its size, rate) change it whole; its items, keyframes and transitions by record
  const strip = (c: Keyed) => {
    const { items: _i, keyframes: _k, transitions: _t, ...own } = c as Record<string, unknown>
    return own
  }
  const oldComps = new Map((b.compositions ?? []).map((c) => [String(c.id), c]))
  for (const c of a.compositions ?? []) {
    const was = oldComps.get(String(c.id))
    if (!was || !same(strip(was), strip(c))) {
      ops.push({ op: 'upsert', in: 'compositions', value: c })
      continue
    }
    if (was === c) continue
    ops.push(...collectionOps('items', 'id', was.items, c.items, String(c.id)))
    ops.push(...collectionOps('keyframes', 'itemId', was.keyframes, c.keyframes, String(c.id)))
    ops.push(...collectionOps('transitions', 'id', was.transitions, c.transitions, String(c.id)))
  }
  const ids = new Set((a.compositions ?? []).map((c) => String(c.id)))
  for (const id of oldComps.keys()) if (!ids.has(id)) ops.push({ op: 'remove', in: 'compositions', id })
  return { ops }
}

/**
 * Pushes the editor's document to the engine: the first version as a snapshot, each later one as its patch (or a
 * snapshot when a patch cannot say it), each with the next revision. Answers the revision sent, or the same one when
 * nothing changed.
 */
export class DocumentSync {
  private last: ProjectFile | null = null
  private revision = 0
  private readonly push: { snapshot(text: string, revision: number): void; patch(text: string, revision: number): void }

  constructor(push: { snapshot(text: string, revision: number): void; patch(text: string, revision: number): void }) {
    this.push = push
  }

  /** Forgets what the engine holds: the next update goes as a snapshot (the engine was opened again, or failed to open). */
  resync(): void {
    this.last = null
  }

  update(next: ProjectFile): number {
    const patch = this.last ? patchOf(this.last, next) : null
    if (this.last && patch && patch.ops.length === 0) return this.revision
    this.revision += 1
    if (patch) this.push.patch(JSON.stringify(patch), this.revision)
    else this.push.snapshot(JSON.stringify(next), this.revision)
    this.last = next
    return this.revision
  }
}
