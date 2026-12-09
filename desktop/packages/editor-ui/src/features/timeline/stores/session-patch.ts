import type { CropPatch, EditorCommand, TransformPatch } from '@editor/host-bridge'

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
          ] as const
          const bRest = { ...beforeItem, transform: undefined }
          const aRest = { ...afterItem, transform: undefined }
          if (sameValue(bRest, aRest)) {
            for (const k of keys) {
              const val = afterItem.transform[k]
              if (val !== beforeItem.transform?.[k] && val !== undefined) {
                patchTransform[k] = val
              }
            }
            if (Object.keys(patchTransform).length > 0) {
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

const VECTOR_PROPERTIES = new Set(['position', 'scale', 'anchor'])

function toPair(value: unknown): [number, number] {
  if (Array.isArray(value) && value.length >= 2) {
    return [Number(value[0]) || 0, Number(value[1]) || 0]
  }
  if (value && typeof value === 'object') {
    const v = value as { x?: unknown; y?: unknown }
    return [Number(v.x) || 0, Number(v.y) || 0]
  }
  return [0, 0]
}

function toVec2(value: unknown): { x: number; y: number } {
  const [x, y] = toPair(value)
  return { x, y }
}

function sanitizeSpatialFor21(spatial: unknown): Record<string, unknown> | undefined {
  if (!spatial || typeof spatial !== 'object') return undefined
  const s = spatial as Record<string, unknown>
  return {
    ...(s.inTangent !== undefined ? { inTangent: toPair(s.inTangent) } : {}),
    ...(s.outTangent !== undefined ? { outTangent: toPair(s.outTangent) } : {}),
    ...(s.continuous !== undefined ? { continuous: Boolean(s.continuous) } : {}),
  }
}

function sanitizeKfFor21(k: Record<string, unknown>, isVec2: boolean): Record<string, unknown> {
  const spatial = sanitizeSpatialFor21(k.spatial)
  return {
    ...(k.id !== undefined ? { id: k.id } : {}),
    frame: k.frame,
    value: isVec2 ? toPair(k.value) : k.value,
    ...(k.easing !== undefined ? { easing: k.easing } : {}),
    ...(k.easingConfig !== undefined ? { easingConfig: k.easingConfig } : {}),
    ...(k.temporalEase !== undefined ? { temporalEase: k.temporalEase } : {}),
    ...(spatial !== undefined ? { spatial } : {}),
    ...(k.source !== undefined ? { source: k.source } : {}),
  }
}

/** Convert UI `ItemKeyframes` (`properties`/`vectorProperties`/`propertyLinks`) to Rust `2.1` (`lanes`/`links`). */
export function uiKeyframesToCanonical21(list: readonly unknown[]): Record<string, unknown>[] {
  return list.flatMap((raw) => {
    if (!raw || typeof raw !== 'object') return []
    const entry = raw as Record<string, unknown>
    const hasLegacy =
      'properties' in entry ||
      'vectorProperties' in entry ||
      'separatedVectorProperties' in entry ||
      'propertyLinks' in entry

    if (Array.isArray(entry.lanes) && !hasLegacy) {
      return [entry]
    }

    const lanes: Array<{ property: string; keyframes: Record<string, unknown>[] }> = []
    if (Array.isArray(entry.properties)) {
      for (const prop of entry.properties as Array<Record<string, unknown>>) {
        const property = String(prop.property ?? '')
        if (!property) continue
        const kfs = Array.isArray(prop.keyframes)
          ? (prop.keyframes as Array<Record<string, unknown>>).map((k) => sanitizeKfFor21(k, false))
          : []
        if (kfs.length > 0) lanes.push({ property, keyframes: kfs })
      }
    }
    if (Array.isArray(entry.vectorProperties)) {
      for (const prop of entry.vectorProperties as Array<Record<string, unknown>>) {
        const property = String(prop.property ?? '')
        if (!property) continue
        const kfs = Array.isArray(prop.keyframes)
          ? (prop.keyframes as Array<Record<string, unknown>>).map((k) => sanitizeKfFor21(k, true))
          : []
        if (kfs.length > 0) lanes.push({ property, keyframes: kfs })
      }
    }

    const links = Array.isArray(entry.links)
      ? (entry.links as Record<string, unknown>[])
      : Array.isArray(entry.propertyLinks)
        ? (entry.propertyLinks as Array<Record<string, unknown>>).map((l) => ({
            type: 'link',
            targetProperty: l.targetProperty,
            sourceItemId: l.sourceItemId,
            sourceProperty: l.sourceProperty,
            enabled: l.enabled ?? true,
            ...(l.timeOffsetFrames !== undefined ? { timeOffsetFrames: l.timeOffsetFrames } : {}),
          }))
        : []

    const expressions = Array.isArray(entry.expressions)
      ? (entry.expressions as Array<Record<string, unknown>>).map((e) => ({
          type: 'expression',
          ...e,
        }))
      : []

    const separatedVectorProperties = Array.isArray(entry.separatedVectorProperties)
      ? (entry.separatedVectorProperties as unknown[]).filter((p): p is string => typeof p === 'string')
      : []

    const out: Record<string, unknown> = {
      itemId: entry.itemId,
      ...(entry.animationVersion !== undefined ? { animationVersion: entry.animationVersion } : {}),
      lanes,
      ...(separatedVectorProperties.length > 0 ? { separatedVectorProperties } : {}),
      ...(links.length > 0 ? { links } : {}),
      ...(expressions.length > 0 ? { expressions } : {}),
    }
    return [out]
  })
}

/** Convert Rust `2.1` keyframes (`lanes`/`links`) back into UI `ItemKeyframes` (`properties`/`vectorProperties`). */
export function canonical21ToUiKeyframes(list: readonly unknown[]): Record<string, unknown>[] {
  return list.flatMap((raw) => {
    if (!raw || typeof raw !== 'object') return []
    const entry = raw as Record<string, unknown>
    if (Array.isArray(entry.properties) && !Array.isArray(entry.lanes)) {
      return [entry]
    }

    const itemId = String(entry.itemId ?? '')
    const properties: Array<Record<string, unknown>> = []
    const vectorProperties: Array<Record<string, unknown>> = []

    const lanes = Array.isArray(entry.lanes) ? (entry.lanes as Array<Record<string, unknown>>) : []
    for (const lane of lanes) {
      const property = String(lane.property ?? '')
      if (!property) continue
      const kfsRaw = Array.isArray(lane.keyframes) ? (lane.keyframes as Array<Record<string, unknown>>) : []
      if (VECTOR_PROPERTIES.has(property)) {
        vectorProperties.push({
          property,
          keyframes: kfsRaw.map((k) => {
            const spatial = k.spatial as Record<string, unknown> | undefined
            return {
              id: typeof k.id === 'string' && k.id.length > 0 ? k.id : `${itemId}:${property}:${k.frame}`,
              frame: k.frame,
              value: toVec2(k.value),
              easing: k.easing ?? 'linear',
              ...(k.easingConfig !== undefined ? { easingConfig: k.easingConfig } : {}),
              ...(k.temporalEase !== undefined ? { temporalEase: k.temporalEase } : {}),
              ...(spatial
                ? {
                    spatial: {
                      inTangent: toVec2(spatial.inTangent),
                      outTangent: toVec2(spatial.outTangent),
                      ...(spatial.continuous !== undefined ? { continuous: Boolean(spatial.continuous) } : {}),
                    },
                  }
                : {}),
              ...(k.source !== undefined ? { source: k.source } : {}),
            }
          }),
        })
      } else {
        properties.push({
          property,
          keyframes: kfsRaw.map((k) => ({
            id: typeof k.id === 'string' && k.id.length > 0 ? k.id : `${itemId}:${property}:${k.frame}`,
            frame: k.frame,
            value: k.value,
            easing: k.easing ?? 'linear',
            ...(k.easingConfig !== undefined ? { easingConfig: k.easingConfig } : {}),
            ...(k.temporalEase !== undefined ? { temporalEase: k.temporalEase } : {}),
            ...(k.source !== undefined ? { source: k.source } : {}),
          })),
        })
      }
    }

    const separatedVectorProperties = Array.isArray(entry.separatedVectorProperties)
      ? (entry.separatedVectorProperties as unknown[]).filter((p): p is string => typeof p === 'string')
      : []

    const rawLinks = Array.isArray(entry.links) ? (entry.links as Array<Record<string, unknown>>) : []
    const propertyLinks = rawLinks.map((l, idx) => ({
      id: typeof l.id === 'string' && l.id.length > 0 ? l.id : `${itemId}:link:${idx}`,
      targetProperty: l.targetProperty,
      sourceItemId: l.sourceItemId,
      sourceProperty: l.sourceProperty,
      enabled: l.enabled ?? true,
      ...(l.timeOffsetFrames !== undefined ? { timeOffsetFrames: l.timeOffsetFrames } : {}),
    }))

    const rawExpressions = Array.isArray(entry.expressions)
      ? (entry.expressions as Array<Record<string, unknown>>).map(({ type: _t, ...rest }) => rest)
      : []

    return [
      {
        itemId,
        animationVersion: 2,
        properties,
        ...(vectorProperties.length > 0 ? { vectorProperties } : {}),
        ...(separatedVectorProperties.length > 0 ? { separatedVectorProperties } : {}),
        ...(propertyLinks.length > 0 ? { propertyLinks } : {}),
        ...(rawExpressions.length > 0 ? { expressions: rawExpressions } : {}),
      },
    ]
  })
}
