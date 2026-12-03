import type { ProjectMarker } from '@/types/timeline'

function sortForDisplay(markers: readonly ProjectMarker[]): ProjectMarker[] {
  return [...markers].sort((a, b) => a.frame - b.frame || a.id.localeCompare(b.id))
}

export function getMarkerOrdinals(markers: readonly ProjectMarker[]): Map<string, number> {
  const ordinals = new Map<string, number>()
  sortForDisplay(markers).forEach((marker, index) => ordinals.set(marker.id, index + 1))
  return ordinals
}

export function resolveMarkerNames(
  markers: readonly ProjectMarker[],
  formatDefault: (ordinal: number) => string,
): Map<string, string> {
  const names = new Map<string, string>()
  sortForDisplay(markers).forEach((marker, index) => {
    names.set(marker.id, marker.label?.trim() || formatDefault(index + 1))
  })
  return names
}
