export function getWaveformZoomRedrawIntervalMs(activeTileCount: number): number {
  if (activeTileCount <= 2) return 16
  if (activeTileCount <= 4) return 20
  if (activeTileCount <= 8) return 24
  return 32
}

