import type { CropPatch, EditorCommand, TransformPatch } from '@editor/host-bridge'
import { createLayerStyle, isLayerStyleKind } from '../../../types/layer-style.ts'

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

/** Compute the minimal patch accepted by Rust `Command::ApplyJsonPatch` (`io.rs`). */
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

/**
 * Translate a UI command + structural diff into a typed `EditorCommand` when it maps cleanly 1:1,
 * or emit `{ op: 'applyJsonPatch', patch_json }` when multiple invariants/items changed at once.
 */
export function buildTypedCommandFromDiff(
  commandType: string,
  beforeDoc: SessionPatchDocLike,
  afterDoc: SessionPatchDocLike,
  activeCompositionId: string | null = null,
): EditorCommand | null {
  const patch = computeMinimalSessionPatch(beforeDoc, afterDoc)
  if (patch && patch.ops.length === 0) return null

  const scopeItems = (doc: SessionPatchDocLike): SessionPatchTimelineItem[] => {
    if (!activeCompositionId) return doc.timeline.items as SessionPatchTimelineItem[]
    return (
      (doc.timeline.compositions?.find((c) => c.id === activeCompositionId)?.items as
        | SessionPatchTimelineItem[]
        | undefined) ?? []
    )
  }

  if (patch && patch.ops.length === 1) {
    const onlyOp = patch.ops[0]!
    if (onlyOp.op === 'upsert' && onlyOp.in === 'items') {
      const scope = onlyOp.composition ?? null
      const beforeItem = itemsInScope(beforeDoc, scope).find((i) => i.id === onlyOp.value.id)
      const styleCommand = beforeItem
        ? layerStyleCommandFromItemDiff(beforeItem, onlyOp.value, scope)
        : null
      if (styleCommand) return styleCommand
    }
    if (commandType === 'SET_TRANSFORM' || commandType === 'UPDATE_TRANSFORM') {
      if (onlyOp.op === 'upsert' && onlyOp.in === 'items') {
        const afterItem = onlyOp.value as unknown as SessionPatchTimelineItem
        const beforeItem = scopeItems(beforeDoc).find((i) => i.id === afterItem.id)
        if (beforeItem && afterItem.transform) {
          const patchTransform: Record<string, unknown> = {}
          const keys = [
            'x',
            'y',
            'width',
            'height',
            'anchorX',
            'anchorY',
            'rotation',
            'flipHorizontal',
            'flipVertical',
            'opacity',
            'cornerRadius',
            'aspectRatioLocked',
          ] as const
          const bRest = { ...beforeItem, transform: undefined }
          const aRest = { ...afterItem, transform: undefined }
          if (sameValue(bRest, aRest)) {
            const keySet = new Set<string>(keys)
            const beforeTransform = beforeItem.transform ?? {}
            const afterTransform = afterItem.transform
            const allKeys = new Set([
              ...Object.keys(beforeTransform),
              ...Object.keys(afterTransform),
            ])
            let canUseSetTransform = true
            for (const k of allKeys) {
              const beforeVal = beforeTransform[k]
              const afterVal = afterTransform[k]
              if (beforeVal === afterVal) continue
              if (!keySet.has(k) || afterVal === undefined || afterVal === null) {
                canUseSetTransform = false
                break
              }
              patchTransform[k] = afterVal
            }
            if (canUseSetTransform && Object.keys(patchTransform).length > 0) {
              return {
                op: 'setTransform',
                composition_id: activeCompositionId,
                item_id: afterItem.id,
                transform: patchTransform as TransformPatch,
              }
            }
          }
        }
      }
    }

    if (commandType === 'UPDATE_CROP' && onlyOp.op === 'upsert' && onlyOp.in === 'items') {
      const afterItem = onlyOp.value as unknown as SessionPatchTimelineItem
      const beforeItem = scopeItems(beforeDoc).find((i) => i.id === afterItem.id)
      const aCrop = afterItem.crop
      if (beforeItem && sameValue({ ...beforeItem, crop: undefined }, { ...afterItem, crop: undefined })) {
        return {
          op: 'setCrop',
          composition_id: activeCompositionId,
          item_id: afterItem.id,
          crop: (aCrop as CropPatch | undefined) ?? null,
        }
      }
    }

    if (onlyOp.op === 'set' && onlyOp.key === 'metadata') {
      const hex = afterDoc.metadata.backgroundColor
      const bgRgb = hex !== undefined ? parseHexRgb(hex) : undefined
      if (hex === undefined || bgRgb !== undefined) {
        return {
          op: 'setProjectMetadata',
          width: afterDoc.metadata.width,
          height: afterDoc.metadata.height,
          fps: afterDoc.metadata.fps,
          ...(bgRgb ? { background: bgRgb } : {}),
        }
      }
    }

    if (onlyOp.op === 'set' && onlyOp.key === 'tracks') {
      const trackCmd = updateTrackCommandFromDiff(
        beforeDoc.timeline.tracks,
        afterDoc.timeline.tracks,
        activeCompositionId,
      )
      if (trackCmd) return trackCmd
    }

    if (onlyOp.op === 'set' && onlyOp.key === 'masterBusDb' && typeof onlyOp.value === 'number') {
      return {
        op: 'setProjectMetadata',
        master_bus_db: onlyOp.value,
      }
    }
  }

  if (patch && patch.ops.length > 0) {
    return {
      op: 'applyJsonPatch',
      composition_id: activeCompositionId,
      patch_json: JSON.stringify(patch),
    }
  }

  return null
}

function itemsInScope(doc: SessionPatchDocLike, compositionId: string | null): Keyed[] {
  const items = compositionId
    ? doc.timeline.compositions?.find((c) => c.id === compositionId)?.items
    : doc.timeline.items
  return (items ?? []) as Keyed[]
}

const ENGINE_TRACK_FIELDS = ['order', 'visible', 'solo', 'muted', 'volume', 'locked', 'syncLock'] as const

/**
 * Translate a single-track engine property change (`locked`, `syncLock`, `visible`, `solo`,
 * `muted`, `volume`, `order`) into a typed `updateTrack` command instead of a whole-tracks patch.
 */
function updateTrackCommandFromDiff(
  beforeTracks: unknown[],
  afterTracks: unknown[],
  compositionId: string | null,
): EditorCommand | null {
  if (beforeTracks.length !== afterTracks.length) return null
  let changedIndex = -1
  for (let i = 0; i < beforeTracks.length; i++) {
    const b = beforeTracks[i] as Record<string, unknown> | undefined
    const a = afterTracks[i] as Record<string, unknown> | undefined
    if (!b || !a || typeof b.id !== 'string' || b.id !== a.id) return null
    const { items: _bi, ...bRest } = b
    const { items: _ai, ...aRest } = a
    if (!sameValue(bRest, aRest)) {
      if (changedIndex !== -1) return null
      changedIndex = i
    }
  }
  if (changedIndex === -1) return null
  const b = beforeTracks[changedIndex] as Record<string, unknown>
  const a = afterTracks[changedIndex] as Record<string, unknown>
  const stripEngine = (t: Record<string, unknown>) => {
    const copy: Record<string, unknown> = { ...t }
    delete copy.items
    for (const k of ENGINE_TRACK_FIELDS) delete copy[k]
    return copy
  }
  if (!sameValue(stripEngine(b), stripEngine(a))) return null

  const patch: Record<string, unknown> = {}
  if (a.order !== b.order && typeof a.order === 'number') patch.order = a.order
  if (a.visible !== b.visible && typeof a.visible === 'boolean') patch.visible = a.visible
  if (a.solo !== b.solo && typeof a.solo === 'boolean') patch.solo = a.solo
  if (a.muted !== b.muted && typeof a.muted === 'boolean') patch.muted = a.muted
  if (a.volume !== b.volume && typeof a.volume === 'number') patch.volume = a.volume
  if (a.locked !== b.locked && typeof a.locked === 'boolean') patch.locked = a.locked
  if ((a.syncLock ?? true) !== (b.syncLock ?? true) && typeof (a.syncLock ?? true) === 'boolean') {
    patch.sync_locked = a.syncLock ?? true
  }
  if (Object.keys(patch).length === 0) return null

  return {
    op: 'updateTrack',
    composition_id: compositionId,
    id: String(a.id),
    ...patch,
  } as EditorCommand
}

/**
 * `addLayerStyle` when the only change is one appended style still at Rust's defaults,
 * `removeLayerStyle` when the only change is one dropped style; anything else stays a patch.
 */
function layerStyleCommandFromItemDiff(
  before: Keyed,
  after: Keyed,
  compositionId: string | null,
): EditorCommand | null {
  if (!sameValue({ ...before, layerStyles: undefined }, { ...after, layerStyles: undefined })) {
    return null
  }
  const was = Array.isArray(before.layerStyles) ? (before.layerStyles as Keyed[]) : []
  const now = Array.isArray(after.layerStyles) ? (after.layerStyles as Keyed[]) : []
  const target = { composition_id: compositionId, item_id: String(after.id) }

  if (now.length === was.length + 1 && sameValue(now.slice(0, -1), was)) {
    const added = now[now.length - 1]!
    const { id, kind } = added
    if (typeof id === 'string' && isLayerStyleKind(kind) && sameValue(added, createLayerStyle(id, kind))) {
      return { op: 'addLayerStyle', ...target, style_id: id, kind }
    }
    return null
  }

  if (now.length === was.length - 1) {
    const index = was.findIndex((style, i) => !sameValue(style, now[i]))
    const removedAt = index === -1 ? was.length - 1 : index
    const removed = was[removedAt]!
    if (typeof removed.id === 'string' && sameValue(was.toSpliced(removedAt, 1), now)) {
      return { op: 'removeLayerStyle', ...target, style_id: removed.id }
    }
  }
  return null
}

function parseHexRgb(value: unknown): [number, number, number] | undefined {
  if (typeof value !== 'string') return undefined
  const m6 = /^#?([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(value.trim())
  if (m6) {
    return [parseInt(m6[1]!, 16), parseInt(m6[2]!, 16), parseInt(m6[3]!, 16)]
  }
  const m3 = /^#?([0-9a-f])([0-9a-f])([0-9a-f])$/i.exec(value.trim())
  if (m3) {
    return [parseInt(m3[1]! + m3[1]!, 16), parseInt(m3[2]! + m3[2]!, 16), parseInt(m3[3]! + m3[3]!, 16)]
  }
  return undefined
}

export {
  canonical21ToUiKeyframes,
  uiKeyframesToCanonical21,
} from '../../../shared/projects/migrations/canonical-keyframes.ts'
