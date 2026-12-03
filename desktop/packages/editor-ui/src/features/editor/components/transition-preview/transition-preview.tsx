import { memo, useCallback, useEffect, useRef } from 'react'
import { transitionRegistry } from '@/shared/timeline/transitions'
import { createLogger } from '@/shared/logging/logger'
import { cn } from '@/shared/ui/cn'
import type { WipeDirection, SlideDirection, FlipDirection } from '@/types/transition'
import { getSampleFrames, PREVIEW_WIDTH, PREVIEW_HEIGHT, type SampleFrames } from './sample-frames'
import {
  ensureGpuTransitionPipeline,
  getReadyGpuTransitionPipeline,
} from './gpu-transition-preview'

const log = createLogger('TransitionPreview')

const SWEEP_MS = 1100
const POSTER_PROGRESS = 0.5
const BRIGHT_POSTER_PROGRESS = 0.1
const BRIGHT_POSTER_IDS = new Set(['fade', 'dipToColorDissolve', 'flip'])

interface TransitionPreviewProps {
  presentationId: string
  direction?: WipeDirection | SlideDirection | FlipDirection
  active: boolean
  className?: string
}

type PreviewDirection = WipeDirection | SlideDirection | FlipDirection | undefined

function tryDrawGpuTransitionPreview(
  ctx: CanvasRenderingContext2D,
  canvas: HTMLCanvasElement,
  frames: SampleFrames,
  presentationId: string,
  direction: PreviewDirection,
  progress: number,
): boolean {
  const gpuId = transitionRegistry.getRenderer(presentationId)?.gpuTransitionId
  if (!gpuId) return false
  const pipeline = getReadyGpuTransitionPipeline()
  if (!pipeline?.has(gpuId)) return false
  const result = pipeline.render(
    gpuId,
    frames.a,
    frames.b,
    progress,
    PREVIEW_WIDTH,
    PREVIEW_HEIGHT,
    direction,
  )
  if (!result) return false
  ctx.clearRect(0, 0, canvas.width, canvas.height)
  ctx.drawImage(result, 0, 0, canvas.width, canvas.height)
  return true
}

function drawCanvasTransitionPreview(
  ctx: CanvasRenderingContext2D,
  canvas: HTMLCanvasElement,
  frames: SampleFrames,
  presentationId: string,
  direction: PreviewDirection,
  outRef: { current: OffscreenCanvas | null },
  progress: number,
): void {
  const renderer = transitionRegistry.getRenderer(presentationId)
  if (!renderer?.renderCanvas) return
  const out = (outRef.current ??= new OffscreenCanvas(PREVIEW_WIDTH, PREVIEW_HEIGHT))
  const outCtx = out.getContext('2d')
  if (!outCtx) return
  try {
    outCtx.clearRect(0, 0, PREVIEW_WIDTH, PREVIEW_HEIGHT)
    renderer.renderCanvas(outCtx, frames.a, frames.b, progress, direction, {
      width: PREVIEW_WIDTH,
      height: PREVIEW_HEIGHT,
    })
  } catch (error) {
    log.warn('renderCanvas failed for preview', { presentationId, error: String(error) })
    return
  }
  ctx.clearRect(0, 0, canvas.width, canvas.height)
  ctx.drawImage(out, 0, 0, canvas.width, canvas.height)
}

export const TransitionPreview = memo(function TransitionPreview({
  presentationId,
  direction,
  active,
  className,
}: TransitionPreviewProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null)
  const framesRef = useRef<SampleFrames | null>(null)
  const outRef = useRef<OffscreenCanvas | null>(null)
  const posterProgress = BRIGHT_POSTER_IDS.has(presentationId)
    ? BRIGHT_POSTER_PROGRESS
    : POSTER_PROGRESS

  const draw = useCallback(
    (progress: number) => {
      const canvas = canvasRef.current
      const frames = framesRef.current
      if (!canvas || !frames) return
      const ctx = canvas.getContext('2d')
      if (!ctx) return

      if (tryDrawGpuTransitionPreview(ctx, canvas, frames, presentationId, direction, progress)) {
        return
      }
      drawCanvasTransitionPreview(ctx, canvas, frames, presentationId, direction, outRef, progress)
    },
    [presentationId, direction],
  )

  useEffect(() => {
    let cancelled = false
    getSampleFrames().then((frames) => {
      if (cancelled || !frames) return
      framesRef.current = frames
      draw(posterProgress)
      void ensureGpuTransitionPipeline().then(() => {
        if (!cancelled) draw(posterProgress)
      })
    })
    return () => {
      cancelled = true
    }
  }, [draw, posterProgress])

  useEffect(() => {
    if (!active) return
    if (window.matchMedia?.('(prefers-reduced-motion: reduce)').matches) return

    let raf = 0
    let start = 0
    const tick = (now: number) => {
      if (!start) start = now
      const phase = ((now - start) % (SWEEP_MS * 2)) / SWEEP_MS
      draw(phase <= 1 ? phase : 2 - phase)
      raf = requestAnimationFrame(tick)
    }
    raf = requestAnimationFrame(tick)
    return () => {
      cancelAnimationFrame(raf)
      draw(posterProgress)
    }
  }, [active, draw, posterProgress])

  return (
    <canvas
      ref={canvasRef}
      width={PREVIEW_WIDTH}
      height={PREVIEW_HEIGHT}
      className={cn('w-full aspect-video rounded-[3px] bg-black/40', className)}
      aria-hidden
    />
  )
})
