import { useRef, useEffect, memo } from 'react'

export const TILE_WIDTH = 1000

interface TiledCanvasProps {
  width: number
  height: number
  renderTile: (
    ctx: CanvasRenderingContext2D,
    tileIndex: number,
    tileOffset: number,
    tileWidth: number,
  ) => void
  className?: string
  version?: string | number
  visibleStartPx?: number
  visibleEndPx?: number
  overscanTiles?: number
}

export const TiledCanvas = memo(function TiledCanvas({
  width,
  height,
  renderTile,
  className = '',
  version = 0,
  visibleStartPx,
  visibleEndPx,
  overscanTiles = 0,
}: TiledCanvasProps) {
  const containerRef = useRef<HTMLDivElement>(null)
  const canvasPoolRef = useRef<Map<number, HTMLCanvasElement>>(new Map())
  const lastRenderedRef = useRef<{ version: string | number; renderTile: unknown; height: number }>(
    {
      version: -1,
      renderTile: renderTile as unknown,
      height: -1,
    },
  )

  const tileCount = Math.ceil(width / TILE_WIDTH)
  const hasVisibleWindow = Number.isFinite(visibleStartPx) && Number.isFinite(visibleEndPx)
  const clampedVisibleStart = hasVisibleWindow
    ? Math.max(0, Math.min(width, visibleStartPx ?? 0))
    : 0
  const clampedVisibleEnd = hasVisibleWindow
    ? Math.max(clampedVisibleStart, Math.min(width, visibleEndPx ?? width))
    : width
  const activeTileStart = hasVisibleWindow
    ? Math.max(0, Math.floor(clampedVisibleStart / TILE_WIDTH) - overscanTiles)
    : 0
  const activeTileEnd = hasVisibleWindow
    ? Math.min(tileCount, Math.ceil(clampedVisibleEnd / TILE_WIDTH) + overscanTiles)
    : tileCount

  useEffect(() => {
    const container = containerRef.current
    if (!container) return

    const canvasPool = canvasPoolRef.current
    const dpr = window.devicePixelRatio || 1
    const last = lastRenderedRef.current
    const needsContentRedraw =
      version !== last.version || renderTile !== last.renderTile || height !== last.height

    for (let tileIndex = activeTileStart; tileIndex < activeTileEnd; tileIndex++) {
      let canvas = canvasPool.get(tileIndex)
      const isNew = !canvas

      if (!canvas) {
        canvas = document.createElement('canvas')
        canvas.style.position = 'absolute'
        canvas.style.top = '0'
        canvas.style.left = '0'
        canvas.style.pointerEvents = 'none'
        canvas.style.willChange = 'transform'
        canvasPool.set(tileIndex, canvas)
        container.appendChild(canvas)
      }

      const tileOffset = tileIndex * TILE_WIDTH
      const actualTileWidth = Math.max(0, Math.min(TILE_WIDTH, width - tileOffset))
      const renderTileWidth = actualTileWidth > 0 ? Math.max(1, Math.ceil(actualTileWidth)) : 0

      canvas.style.transform = `translateX(${tileOffset}px)`
      canvas.style.width = `${actualTileWidth}px`
      canvas.style.height = `${height}px`

      if (needsContentRedraw || isNew) {
        canvas.width = Math.ceil(renderTileWidth * dpr)
        canvas.height = Math.ceil(height * dpr)

        const ctx = canvas.getContext('2d')
        if (ctx && renderTileWidth > 0) {
          ctx.scale(dpr, dpr)
          ctx.clearRect(0, 0, renderTileWidth, height)
          renderTile(ctx, tileIndex, tileOffset, renderTileWidth)
        }
      }
    }

    for (const [index, canvas] of canvasPool) {
      if (index < activeTileStart || index >= activeTileEnd) {
        canvas.remove()
        canvasPool.delete(index)
      }
    }

    if (needsContentRedraw) {
      last.version = version
      last.renderTile = renderTile
      last.height = height
    }
  }, [width, height, tileCount, version, renderTile, activeTileStart, activeTileEnd])

  useEffect(() => {
    const canvasPool = canvasPoolRef.current
    return () => {
      for (const canvas of canvasPool.values()) {
        canvas.remove()
      }
      canvasPool.clear()
    }
  }, [])

  return (
    <div
      ref={containerRef}
      className={`absolute inset-0 ${className}`}
      style={{ pointerEvents: 'none' }}
    />
  )
})
