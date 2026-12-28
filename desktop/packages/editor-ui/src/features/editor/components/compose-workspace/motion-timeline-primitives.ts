import type { MotionTimeViewport } from './motion-time-viewport-controller'
import { usePlaybackStore } from '@/shared/state/playback'
import type { AnimatableProperty } from '@/types/keyframe'
import { useCallback, useEffect, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent, type RefObject } from 'react'

export const LAYER_COLUMN_WIDTH = 620

export const LAYER_PARENT_COLUMN_WIDTH = 148

export const COMPACT_PARENT_COLUMN_WIDTH = 128

export const LAYER_TIMING_COLUMN_WIDTH = 128

export const LAYER_MODE_COLUMN_WIDTH = 100

export const MIN_MOTION_TIMELINE_WIDTH = 360

export const MIN_MOTION_LAYER_COLUMN_WIDTH = 220

export const MAX_MOTION_LAYER_COLUMN_WIDTH = 720

export const LAYER_ROW_HEIGHT = 34

export const RULER_DIVISIONS = 10

export interface MotionLayerColumnLayout {
  totalWidth: number
  showParent: boolean
  parentWidth: number
  showTiming: boolean
  timingWidth: number
  showMode: boolean
  modeWidth: number
  minScrollContentWidth: number
}

export function resolveMotionLayerColumns(
  containerWidth: number,
  preferredWidth?: number | null,
): MotionLayerColumnLayout {
  const desired =
    typeof preferredWidth === 'number' && Number.isFinite(preferredWidth)
      ? preferredWidth
      : LAYER_COLUMN_WIDTH
  const maxAllowed =
    containerWidth > 0
      ? Math.max(
          MIN_MOTION_LAYER_COLUMN_WIDTH,
          Math.min(MAX_MOTION_LAYER_COLUMN_WIDTH, Math.floor(containerWidth - MIN_MOTION_TIMELINE_WIDTH)),
        )
      : MAX_MOTION_LAYER_COLUMN_WIDTH
  const totalWidth = Math.max(
    MIN_MOTION_LAYER_COLUMN_WIDTH,
    Math.min(maxAllowed, Math.round(desired)),
  )
  const showMode = totalWidth >= 560
  const showTiming = totalWidth >= 460
  const showParent = totalWidth >= 340
  const modeWidth = showMode ? LAYER_MODE_COLUMN_WIDTH : 0
  const timingWidth = showTiming ? LAYER_TIMING_COLUMN_WIDTH : 0
  const parentWidth = showParent
    ? totalWidth >= 460
      ? LAYER_PARENT_COLUMN_WIDTH
      : COMPACT_PARENT_COLUMN_WIDTH
    : 0
  return {
    totalWidth,
    showParent,
    parentWidth,
    showTiming,
    timingWidth,
    showMode,
    modeWidth,
    minScrollContentWidth: totalWidth + MIN_MOTION_TIMELINE_WIDTH,
  }
}

export function useResponsiveMotionLayerColumns(containerRef: RefObject<HTMLElement | null>) {
  const [containerWidth, setContainerWidth] = useState(0)
  const [preferredWidth, setPreferredWidth] = useState<number | null>(null)
  const resizeStateRef = useRef<{
    pointerId: number
    startX: number
    startWidth: number
  } | null>(null)

  useEffect(() => {
    const element = containerRef.current
    if (!element) return
    const sync = () => {
      const next = Math.round(element.clientWidth || element.getBoundingClientRect().width)
      setContainerWidth((prev) => (prev === next ? prev : next))
    }
    sync()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(sync)
    observer.observe(element)
    return () => observer.disconnect()
  }, [containerRef])

  const layout = useMemo(
    () => resolveMotionLayerColumns(containerWidth, preferredWidth),
    [containerWidth, preferredWidth],
  )

  const beginColumnResize = useCallback(
    (event: ReactPointerEvent<HTMLDivElement>) => {
      if (event.button !== 0) return
      event.preventDefault()
      event.stopPropagation()
      event.currentTarget.setPointerCapture?.(event.pointerId)
      resizeStateRef.current = {
        pointerId: event.pointerId,
        startX: event.clientX,
        startWidth: layout.totalWidth,
      }
    },
    [layout.totalWidth],
  )

  const moveColumnResize = useCallback((event: ReactPointerEvent<HTMLDivElement>) => {
    const drag = resizeStateRef.current
    if (!drag || drag.pointerId !== event.pointerId) return
    event.preventDefault()
    event.stopPropagation()
    const nextWidth = Math.max(
      MIN_MOTION_LAYER_COLUMN_WIDTH,
      Math.min(MAX_MOTION_LAYER_COLUMN_WIDTH, Math.round(drag.startWidth + (event.clientX - drag.startX))),
    )
    setPreferredWidth(nextWidth)
  }, [])

  const endColumnResize = useCallback((event: ReactPointerEvent<HTMLDivElement>) => {
    const drag = resizeStateRef.current
    if (!drag || drag.pointerId !== event.pointerId) return
    event.preventDefault()
    event.stopPropagation()
    resizeStateRef.current = null
  }, [])

  const resetColumnWidth = useCallback(() => {
    setPreferredWidth(null)
  }, [])

  return {
    layout,
    beginColumnResize,
    moveColumnResize,
    endColumnResize,
    resetColumnWidth,
  }
}


export interface MotionViewportPreviewElement {
  element: HTMLElement
  edgeInset: number
  usableWidth: number
  frame: number
  frameSpan: number | null
  clampToSurface: boolean
  left: string
  width: string
  willChange: string
}

export interface MotionViewportPreviewPlayhead {
  element: HTMLElement
  width: number
  transform: string
  hidden: boolean | 'until-found'
}

export interface MotionViewportPreviewRulerLabel {
  element: HTMLElement
  index: number
  text: string
}

export interface MotionViewportPreviewGrid {
  element: HTMLElement
  edgeInset: number
  usableWidth: number
  frames: number[]
  framesAttribute: string
  cssText: string
  willChange: string
}

export interface MotionViewportPreviewNavigator {
  element: HTMLElement
  startFrame: string
  endFrame: string
  thumb: HTMLElement
  thumbLeft: string
  thumbWidth: string
  trackWidth: number
}

export interface MotionViewportPreviewState {
  baseViewport: MotionTimeViewport
  elements: MotionViewportPreviewElement[]
  grids: MotionViewportPreviewGrid[]
  playhead: MotionViewportPreviewPlayhead | null
  rulerLabels: MotionViewportPreviewRulerLabel[]
  navigator: MotionViewportPreviewNavigator | null
}

export interface MotionMiddlePanState {
  startClientY: number
  startScrollTop: number
}

export const MOTION_INLINE_PROPERTY_GROUP_IDS = ['crop', 'audio', 'effects'] as const

export interface InlineCurveState {
  compositionId: string
  itemId: string
  property: AnimatableProperty
}

export const MOTION_ROW_NAME_FIELD_CLASS =
  'h-5 min-w-24 flex-1 rounded border border-primary/50 bg-background px-1.5 text-[11px] outline-none'

export interface RenameTarget {
  kind: 'layer' | 'group'
  id: string
}

export function useSettledMotionFrame(): number {
  const [settledFrame, setSettledFrame] = useState(
    () => usePlaybackStore.getState().previewFrame ?? usePlaybackStore.getState().currentFrame,
  )
  const settledFrameRef = useRef(settledFrame)

  useEffect(
    () =>
      usePlaybackStore.subscribe((state) => {
        if (state.isPlaying || state.previewFrame !== null) return
        const nextFrame = state.currentFrame
        if (nextFrame === settledFrameRef.current) return
        settledFrameRef.current = nextFrame
        setSettledFrame(nextFrame)
      }),
    [],
  )

  return settledFrame
}
