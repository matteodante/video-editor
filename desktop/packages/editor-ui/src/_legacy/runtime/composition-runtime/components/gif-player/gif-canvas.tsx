import React, { useRef, useEffect, memo } from 'react'

interface GifCanvasProps {
  frame: ImageBitmap | null
  fit: 'cover' | 'contain' | 'fill'
  style?: React.CSSProperties
}

export const GifCanvas = memo(function GifCanvas({ frame, fit, style }: GifCanvasProps) {
  const canvasRef = useRef<HTMLCanvasElement>(null)
  const containerRef = useRef<HTMLDivElement>(null)

  useEffect(() => {
    const canvas = canvasRef.current
    const container = containerRef.current
    if (!canvas || !container || !frame) return

    const ctx = canvas.getContext('2d')
    if (!ctx) return

    const containerWidth = container.offsetWidth
    const containerHeight = container.offsetHeight

    if (containerWidth === 0 || containerHeight === 0) return

    if (canvas.width !== containerWidth || canvas.height !== containerHeight) {
      canvas.width = containerWidth
      canvas.height = containerHeight
    }

    ctx.clearRect(0, 0, containerWidth, containerHeight)

    let dx = 0
    let dy = 0
    let dw = containerWidth
    let dh = containerHeight

    if (fit === 'contain' || fit === 'cover') {
      const scaleX = containerWidth / frame.width
      const scaleY = containerHeight / frame.height
      const scale = fit === 'cover' ? Math.max(scaleX, scaleY) : Math.min(scaleX, scaleY)

      dw = frame.width * scale
      dh = frame.height * scale
      dx = (containerWidth - dw) / 2
      dy = (containerHeight - dh) / 2
    }

    try {
      ctx.drawImage(frame, dx, dy, dw, dh)
    } catch {
      // ImageBitmap was closed/detached — ignore, next frame update will fix it
    }
  }, [frame, fit])

  return (
    <div
      ref={containerRef}
      style={{
        width: '100%',
        height: '100%',
        position: 'relative',
        ...style,
      }}
    >
      <canvas
        ref={canvasRef}
        style={{
          width: '100%',
          height: '100%',
          display: 'block',
        }}
      />
    </div>
  )
})
