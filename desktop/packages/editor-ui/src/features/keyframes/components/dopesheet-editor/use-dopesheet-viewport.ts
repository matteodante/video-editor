import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { normalizeKeyframeNavigatorViewport } from './compact-navigator-utils'
import { MIN_VISIBLE_FRAMES } from './dopesheet-constants'
import type { Viewport } from './dopesheet-types'

interface UseDopesheetViewportOptions {
  itemId: string
  totalFrames: number
  keyframeFrameBounds: { min: number; max: number } | null
  frameViewport: Viewport | undefined
  onFrameViewportChange: ((viewport: Viewport) => void) | undefined
  clampToContent?: boolean
}

interface UseDopesheetViewportResult {
  viewport: Viewport
  updateViewport: (next: Viewport | ((prev: Viewport) => Viewport)) => void
  normalizeViewport: (next: Viewport) => Viewport
  contentFrameMax: number
  minViewportFrames: number
}

export function useDopesheetViewport({
  itemId,
  totalFrames,
  keyframeFrameBounds,
  frameViewport,
  onFrameViewportChange,
  clampToContent = true,
}: UseDopesheetViewportOptions): UseDopesheetViewportResult {
  const contentFrameMax = useMemo(() => Math.max(totalFrames, 1), [totalFrames])
  const minViewportFrames = useMemo(
    () => Math.max(1, Math.min(MIN_VISIBLE_FRAMES, contentFrameMax)),
    [contentFrameMax],
  )

  const boundsRef = useRef(keyframeFrameBounds)
  boundsRef.current = keyframeFrameBounds

  const normalizeViewport = useCallback(
    (nextViewport: Viewport) => {
      if (clampToContent) {
        return normalizeKeyframeNavigatorViewport(nextViewport, contentFrameMax, minViewportFrames)
      }
      const startFrame = Number.isFinite(nextViewport.startFrame) ? nextViewport.startFrame : 0
      const endFrame = Number.isFinite(nextViewport.endFrame)
        ? nextViewport.endFrame
        : startFrame + 1
      return { startFrame, endFrame: Math.max(startFrame + 1, endFrame) }
    },
    [clampToContent, contentFrameMax, minViewportFrames],
  )

  const buildDefaultViewport = useCallback((): Viewport => {
    const bounds = boundsRef.current
    if (bounds && bounds.max > bounds.min) {
      const span = bounds.max - bounds.min
      const pad = Math.max(Math.ceil(span * 0.4), 3)
      const fittedSpan = span + pad * 2
      if (fittedSpan < contentFrameMax * 0.6) {
        return normalizeViewport({
          startFrame: Math.max(0, bounds.min - pad),
          endFrame: Math.min(contentFrameMax, bounds.max + pad),
        })
      }
    }
    return normalizeViewport({ startFrame: 0, endFrame: contentFrameMax })
  }, [contentFrameMax, normalizeViewport])

  const [internalViewport, setInternalViewport] = useState<Viewport>(() =>
    frameViewport ? normalizeViewport(frameViewport) : buildDefaultViewport(),
  )
  const controlledViewport = useMemo(
    () => (frameViewport ? normalizeViewport(frameViewport) : null),
    [frameViewport, normalizeViewport],
  )
  const viewport = controlledViewport ?? internalViewport
  const viewportRef = useRef(viewport)
  viewportRef.current = viewport

  const updateViewport = useCallback(
    (next: Viewport | ((prev: Viewport) => Viewport)) => {
      if (controlledViewport) {
        const previous = viewportRef.current
        const resolved = normalizeViewport(typeof next === 'function' ? next(previous) : next)
        if (
          resolved.startFrame !== previous.startFrame ||
          resolved.endFrame !== previous.endFrame
        ) {
          viewportRef.current = resolved
          onFrameViewportChange?.(resolved)
        }
        return
      }

      setInternalViewport((prev) => {
        const resolved = normalizeViewport(typeof next === 'function' ? next(prev) : next)
        if (resolved.startFrame !== prev.startFrame || resolved.endFrame !== prev.endFrame) {
          onFrameViewportChange?.(resolved)
        }
        return resolved
      })
    },
    [controlledViewport, normalizeViewport, onFrameViewportChange],
  )

  const prevItemIdRef = useRef(itemId)
  const prevHadBoundsRef = useRef(Boolean(keyframeFrameBounds))
  useEffect(() => {
    if (frameViewport) {
      prevItemIdRef.current = itemId
      prevHadBoundsRef.current = Boolean(keyframeFrameBounds)
      return
    }

    const hasBounds = Boolean(keyframeFrameBounds)
    const clipChanged = prevItemIdRef.current !== itemId
    const keyframesAppeared = !prevHadBoundsRef.current && hasBounds
    prevItemIdRef.current = itemId
    prevHadBoundsRef.current = hasBounds

    if (clipChanged || keyframesAppeared) {
      setInternalViewport(buildDefaultViewport())
    }
  }, [itemId, keyframeFrameBounds, frameViewport, normalizeViewport, buildDefaultViewport])

  useEffect(() => {
    if (frameViewport) return
    setInternalViewport((prev) => {
      const clamped = normalizeViewport(prev)
      return clamped.startFrame === prev.startFrame && clamped.endFrame === prev.endFrame
        ? prev
        : clamped
    })
  }, [contentFrameMax, frameViewport, normalizeViewport])

  return {
    viewport,
    updateViewport,
    normalizeViewport,
    contentFrameMax,
    minViewportFrames,
  }
}
