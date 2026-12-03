import { useCallback } from 'react'
import { usePlaybackStore } from '@/shared/state/playback'

const ZOOM_PRESETS = [
  { label: 'Auto', value: 'fit' as const },
  { label: '25%', value: 0.25 },
  { label: '50%', value: 0.5 },
  { label: '75%', value: 0.75 },
  { label: '100%', value: 1 },
] as const

type ZoomPreset = (typeof ZOOM_PRESETS)[number]

export function usePreviewZoom() {
  const zoom = usePlaybackStore((s) => s.zoom)
  const setZoom = usePlaybackStore((s) => s.setZoom)

  const handlePresetZoom = useCallback(
    (preset: ZoomPreset) => {
      if (preset.value === 'fit') {
        setZoom(-1)
      } else {
        setZoom(preset.value)
      }
    },
    [setZoom],
  )

  const zoomIn = useCallback(() => {
    setZoom(Math.min(2, Number((zoom * 1.2).toFixed(2))))
  }, [zoom, setZoom])

  const zoomOut = useCallback(() => {
    setZoom(Math.max(0.1, Number((zoom / 1.2).toFixed(2))))
  }, [zoom, setZoom])

  const resetZoom = useCallback(() => {
    setZoom(1)
  }, [setZoom])

  return {
    zoom,
    setZoom,
    zoomPresets: ZOOM_PRESETS,
    handlePresetZoom,
    zoomIn,
    zoomOut,
    resetZoom,
  }
}
