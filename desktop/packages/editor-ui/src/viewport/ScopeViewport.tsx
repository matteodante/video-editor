import { useEffect, useRef } from 'react'
import type { HostBridge, ScopeEngineFrame } from '@editor/host-bridge'

export type ScopeViewportRegion =
  | 'full'
  | 'quad-waveform'
  | 'quad-parade'
  | 'quad-histogram'
  | 'quad-vectorscope'
  | 'vectorscope'

export interface ScopeViewportProps {
  host?: HostBridge
  region: ScopeViewportRegion
  className?: string
  onFrameReceived?: (mode: string) => void
}

function resolveCropRect(
  region: ScopeViewportRegion,
  mode: string,
  width: number,
  height: number,
): [number, number, number, number] {
  if (mode === 'quad') {
    switch (region) {
      case 'quad-waveform':
        return [0, 0, width * 0.5, height * 0.5]
      case 'quad-parade':
        return [width * 0.5, 0, width * 0.5, height * 0.5]
      case 'quad-histogram':
        return [0, height * 0.5, width * 0.5, height * 0.5]
      case 'quad-vectorscope':
      case 'vectorscope':
        return [width * 0.625, height * 0.5, width * 0.25, height * 0.5]
      case 'full':
        return [0, 0, width, height]
    }
  }
  if (mode === 'vectorscope' && (region === 'vectorscope' || region === 'quad-vectorscope')) {
    return [width * 0.25, 0, width * 0.5, height]
  }
  return [0, 0, width, height]
}

function matchesRegion(region: ScopeViewportRegion, mode: string): boolean {
  if (mode === 'quad') {
    return true
  }
  if (region === 'full') {
    return mode !== 'vectorscope'
  }
  if (region === 'vectorscope') {
    return mode === 'vectorscope'
  }
  if (region === 'quad-waveform') {
    return mode.startsWith('waveform-')
  }
  if (region === 'quad-parade') {
    return mode === 'parade'
  }
  if (region === 'quad-histogram') {
    return mode.startsWith('histogram-')
  }
  if (region === 'quad-vectorscope') {
    return mode === 'vectorscope'
  }
  return false
}

export function resizeScopeCanvasWithRetention(
  canvas: HTMLCanvasElement,
  nextWidth: number,
  nextHeight: number,
  hasDrawn: boolean,
  createSnapshotCanvas: () => HTMLCanvasElement = () => document.createElement('canvas'),
): boolean {
  if (canvas.width === nextWidth && canvas.height === nextHeight) {
    return false
  }

  let retained: HTMLCanvasElement | null = null
  if (hasDrawn && canvas.width > 0 && canvas.height > 0) {
    retained = createSnapshotCanvas()
    retained.width = canvas.width
    retained.height = canvas.height
    retained.getContext('2d')?.drawImage(canvas, 0, 0)
  }

  canvas.width = nextWidth
  canvas.height = nextHeight

  if (retained) {
    const ctx = canvas.getContext('2d')
    ctx?.drawImage(retained, 0, 0, nextWidth, nextHeight)
  }
  return true
}

export function ScopeViewport({
  host,
  region,
  className,
  onFrameReceived,
}: ScopeViewportProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null)
  const hasDrawnRef = useRef(false)
  const regionRef = useRef(region)
  regionRef.current = region
  const onFrameRef = useRef(onFrameReceived)
  onFrameRef.current = onFrameReceived

  useEffect(() => {
    const canvas = canvasRef.current
    if (!canvas) {
      return
    }

    const syncSize = () => {
      const rect = canvas.getBoundingClientRect()
      if (rect.width <= 0 || rect.height <= 0) {
        return
      }
      const dpr = Math.min(window.devicePixelRatio || 1, 2)
      const nextWidth = Math.max(1, Math.min(1024, Math.round(rect.width * dpr)))
      const nextHeight = Math.max(1, Math.min(512, Math.round(rect.height * dpr)))
      resizeScopeCanvasWithRetention(canvas, nextWidth, nextHeight, hasDrawnRef.current)
    }

    syncSize()
    const observer = new ResizeObserver(syncSize)
    observer.observe(canvas)
    return () => observer.disconnect()
  }, [])

  useEffect(() => {
    const scopes = host?.scopes
    const canvas = canvasRef.current
    if (!scopes || !canvas) {
      return
    }

    const ctx = canvas.getContext('2d')
    if (!ctx) {
      return
    }

    // The picture last drawn stays open until the next one is drawn: closing it gives its shared texture back to the
    // engine, which draws into it again, and the canvas gives no sign of when the GPU has read it.
    let drawn: VideoFrame | null = null
    const unsubscribe = scopes.subscribe((frame: ScopeEngineFrame) => {
      const vf = frame.open()
      const activeRegion = regionRef.current
      if (!matchesRegion(activeRegion, frame.mode)) {
        vf.close()
        return
      }
      const srcW = vf.displayWidth || vf.codedWidth || 1024
      const srcH = vf.displayHeight || vf.codedHeight || 512
      const [sx, sy, sw, sh] = resolveCropRect(activeRegion, frame.mode, srcW, srcH)
      ctx.clearRect(0, 0, canvas.width, canvas.height)
      ctx.drawImage(vf, sx, sy, sw, sh, 0, 0, canvas.width, canvas.height)
      drawn?.close()
      drawn = vf
      hasDrawnRef.current = true
      onFrameRef.current?.(frame.mode)
    })
    return () => {
      unsubscribe()
      drawn?.close()
      drawn = null
    }
  }, [host])

  return <canvas ref={canvasRef} className={className} />
}
