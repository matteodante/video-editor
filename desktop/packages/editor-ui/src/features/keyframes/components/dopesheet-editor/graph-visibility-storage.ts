import type { AnimatableProperty } from '@/types/keyframe'
import { GRAPH_VISIBLE_PROPERTIES_STORAGE_KEY } from './dopesheet-constants'

export function getDefaultGraphVisibleProperties(
  properties: AnimatableProperty[],
  selectedProperty: AnimatableProperty | null | undefined,
  graphableProperties: AnimatableProperty[] = properties,
): Set<AnimatableProperty> {
  if (
    selectedProperty &&
    properties.includes(selectedProperty) &&
    graphableProperties.includes(selectedProperty)
  ) {
    return new Set([selectedProperty])
  }

  const firstGraphable = graphableProperties.find((property) => properties.includes(property))
  if (firstGraphable) {
    return new Set([firstGraphable])
  }

  if (selectedProperty && properties.includes(selectedProperty)) {
    return new Set([selectedProperty])
  }
  const firstProperty = properties[0]
  return firstProperty ? new Set([firstProperty]) : new Set()
}

export function loadGraphVisibleProperties(
  itemId: string,
  properties: AnimatableProperty[],
  selectedProperty: AnimatableProperty | null | undefined,
  graphableProperties: AnimatableProperty[] = properties,
): Set<AnimatableProperty> {
  const fallback = getDefaultGraphVisibleProperties(
    properties,
    selectedProperty,
    graphableProperties,
  )

  try {
    const raw = localStorage.getItem(`${GRAPH_VISIBLE_PROPERTIES_STORAGE_KEY}:${itemId}`)
    if (!raw) {
      return fallback
    }

    const parsed = JSON.parse(raw)
    if (!Array.isArray(parsed)) {
      return fallback
    }

    const normalized = parsed.filter(
      (property): property is AnimatableProperty =>
        typeof property === 'string' && properties.includes(property as AnimatableProperty),
    )

    const graphable = new Set(graphableProperties)
    const showsAGraphable = normalized.some((property) => graphable.has(property))
    if (normalized.length === 0 || (graphableProperties.length > 0 && !showsAGraphable)) {
      return fallback
    }
    return new Set(normalized)
  } catch {
    return fallback
  }
}

export function saveGraphVisibleProperties(itemId: string, properties: Set<AnimatableProperty>) {
  try {
    localStorage.setItem(
      `${GRAPH_VISIBLE_PROPERTIES_STORAGE_KEY}:${itemId}`,
      JSON.stringify([...properties]),
    )
  } catch {
    // ignore localStorage write errors
  }
}
