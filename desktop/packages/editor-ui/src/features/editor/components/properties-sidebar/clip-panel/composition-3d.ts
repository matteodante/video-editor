function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
}

/** Whether a stored clip is a 3D layer, as the engine reads it: `is3d` is true when not written. */
export function isLayer3d(item: unknown): boolean {
  return isRecord(item) && isRecord(item.transform3d) && item.transform3d.is3d !== false
}

interface StoredComposition {
  readonly id: string
  readonly items?: readonly unknown[]
}

/** Whether something in a composition is drawn in 3D. Without it, the engine ignores the collapse. */
export function compositionHas3d(
  compositions: readonly StoredComposition[],
  compositionId: string,
  visited: ReadonlySet<string> = new Set(),
): boolean {
  if (visited.has(compositionId)) return false
  const items = compositions.find((composition) => composition.id === compositionId)?.items
  const inside = new Set(visited).add(compositionId)
  return Boolean(
    items?.some((item) => {
      if (!isRecord(item) || item.type === 'null') return false
      if (item.type === 'gltf' || item.type === 'gltfModel') return true
      if (isLayer3d(item)) return true
      return (
        item.collapseTransformations === true &&
        typeof item.compositionId === 'string' &&
        compositionHas3d(compositions, item.compositionId, inside)
      )
    }),
  )
}
