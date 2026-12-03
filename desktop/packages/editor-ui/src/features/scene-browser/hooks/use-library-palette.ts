import { useMemo } from 'react'
import { useMediaLibraryStore } from '../deps/media-library'
import {
  clusterPaletteEntries,
  flattenLibraryPalettes,
  type LabCluster,
} from '../utils/library-palette'

const DEFAULT_K = 12

export function useLibraryPalette(scope: string | null, k = DEFAULT_K): LabCluster[] {
  const mediaItems = useMediaLibraryStore((s) => s.mediaItems)

  return useMemo(() => {
    const palettes: Array<ReadonlyArray<{ l: number; a: number; b: number; weight: number }>> = []
    for (const media of mediaItems) {
      if (scope && media.id !== scope) continue
      const captions = media.aiCaptions
      if (!captions || captions.length === 0) continue
      for (const caption of captions) {
        if (caption.palette && caption.palette.length > 0) {
          palettes.push(caption.palette)
        }
      }
    }
    if (palettes.length === 0) return []

    const flat = flattenLibraryPalettes(
      palettes.map((p) =>
        p.map((e) => ({
          l: e.l,
          a: e.a,
          b: e.b,
          weight: e.weight,
        })),
      ),
    )
    const clusters = clusterPaletteEntries(flat, k)

    return clusters.slice().sort((a, b) => {
      if (b.weight !== a.weight) return b.weight - a.weight
      if (a.l !== b.l) return a.l - b.l
      return a.a - b.a
    })
  }, [mediaItems, scope, k])
}
