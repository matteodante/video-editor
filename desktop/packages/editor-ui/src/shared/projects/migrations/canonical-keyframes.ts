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

/** Expression Controls belong to the session; both directions carry them as they are. */
function controlsField(entry: Record<string, unknown>): { controls?: unknown[] } {
  return Array.isArray(entry.controls) && entry.controls.length > 0
    ? { controls: entry.controls.map((control) => ({ ...(control as Record<string, unknown>) })) }
    : {}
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
          ...e,
          type: 'expression',
        }))
      : []

    const out: Record<string, unknown> = {
      itemId: entry.itemId,
      ...(entry.animationVersion !== undefined ? { animationVersion: entry.animationVersion } : {}),
      lanes,
      ...(links.length > 0 ? { links } : {}),
      ...(expressions.length > 0 ? { expressions } : {}),
      ...controlsField(entry),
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

    const laneNames = new Set(lanes.map((lane) => String(lane.property ?? '')))
    const inferredSeparated = new Set<string>(
      Array.isArray(entry.separatedVectorProperties)
        ? (entry.separatedVectorProperties as unknown[]).filter((p): p is string => typeof p === 'string')
        : [],
    )
    if (!laneNames.has('position') && (laneNames.has('x') || laneNames.has('y'))) {
      inferredSeparated.add('position')
    }
    if (!laneNames.has('scale') && (laneNames.has('width') || laneNames.has('height'))) {
      inferredSeparated.add('scale')
    }
    if (!laneNames.has('anchor') && (laneNames.has('anchorX') || laneNames.has('anchorY'))) {
      inferredSeparated.add('anchor')
    }
    const separatedVectorProperties = [...inferredSeparated]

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
      ? (entry.expressions as Array<Record<string, unknown>>).map((e) => ({
          ...e,
          type: 'expression' as const,
        }))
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
        ...controlsField(entry),
      },
    ]
  })
}
