import { useCallback, useEffect, useRef, useState, type MouseEvent, type RefObject } from 'react'
import type { KeyframeEditorSurface } from './keyframe-graph-panel-model'

const GRAPH_PANEL_HEADER_HEIGHT = 32

export const RESIZE_HANDLE_HEIGHT = 6

const DEFAULT_PARENT_RATIO = 0.6

export const MIN_CONTENT_HEIGHT = 100

const MAX_CONTENT_HEIGHT_FALLBACK = 500

const MAX_PARENT_RATIO = 0.8

interface KeyframeGraphPanelChromeParams {
  isOpen: boolean
  placement: 'bottom' | 'top' | 'side' | undefined
  surface: KeyframeEditorSurface | undefined
  minContentHeightOverride?: number
}

interface KeyframeGraphPanelChrome {
  containerRef: RefObject<HTMLDivElement | null>
  panelRef: RefObject<HTMLDivElement | null>
  containerWidth: number
  clampedContentHeight: number
  parentHeight: number
  panelHeaderHeight: number
  isResizing: boolean
  handleResizeStart: (e: MouseEvent) => void
}

export function useKeyframeGraphPanelChrome({
  isOpen,
  placement,
  surface,
  minContentHeightOverride = 0,
}: KeyframeGraphPanelChromeParams): KeyframeGraphPanelChrome {
  const containerRef = useRef<HTMLDivElement>(null)
  const panelRef = useRef<HTMLDivElement>(null)
  const [containerWidth, setContainerWidth] = useState(0)
  const [parentHeight, setParentHeight] = useState(0)
  // Null until a person drags the edge: the panel takes its share of the space there is.
  const [resizedHeight, setResizedHeight] = useState<number | null>(null)

  const chrome = GRAPH_PANEL_HEADER_HEIGHT + RESIZE_HANDLE_HEIGHT
  const maxParentRatio = surface === 'edit' ? 0.65 : MAX_PARENT_RATIO
  const defaultParentRatio = surface === 'edit' ? 0.38 : DEFAULT_PARENT_RATIO
  const maxContentHeight =
    parentHeight > 0
      ? Math.max(MIN_CONTENT_HEIGHT, Math.floor(parentHeight * maxParentRatio) - chrome)
      : MAX_CONTENT_HEIGHT_FALLBACK

  const contentHeight = resizedHeight ?? Math.floor(parentHeight * defaultParentRatio) - chrome
  const effectiveMinHeight = Math.max(MIN_CONTENT_HEIGHT, minContentHeightOverride)
  const clampedContentHeight = Math.min(maxContentHeight, Math.max(contentHeight, effectiveMinHeight))

  const [isResizing, setIsResizing] = useState(false)
  const resizeStartY = useRef(0)
  const resizeStartHeight = useRef(0)

  useEffect(() => {
    const container = containerRef.current
    if (!container) return

    const updateWidth = () => {
      setContainerWidth(container.clientWidth)
    }

    updateWidth()

    const resizeObserver = new ResizeObserver(updateWidth)
    resizeObserver.observe(container)

    return () => {
      resizeObserver.disconnect()
    }
  }, [isOpen])

  useEffect(() => {
    const panel = panelRef.current
    const parent = panel?.parentElement
    if (!parent) return

    const update = () => setParentHeight(parent.clientHeight)
    update()
    const observer = new ResizeObserver(update)
    observer.observe(parent)
    return () => observer.disconnect()
  }, [isOpen])

  const handleResizeStart = useCallback(
    (e: MouseEvent) => {
      e.preventDefault()
      e.stopPropagation()
      setIsResizing(true)
      resizeStartY.current = e.clientY
      resizeStartHeight.current = clampedContentHeight
    },
    [clampedContentHeight],
  )

  useEffect(() => {
    if (!isResizing) return

    const handleMouseMove = (e: globalThis.MouseEvent) => {
      const deltaY =
        placement === 'top' ? e.clientY - resizeStartY.current : resizeStartY.current - e.clientY
      const newHeight = Math.min(
        maxContentHeight,
        Math.max(MIN_CONTENT_HEIGHT, resizeStartHeight.current + deltaY),
      )
      setResizedHeight(newHeight)
    }

    const handleMouseUp = () => {
      setIsResizing(false)
    }

    document.addEventListener('mousemove', handleMouseMove)
    document.addEventListener('mouseup', handleMouseUp)

    return () => {
      document.removeEventListener('mousemove', handleMouseMove)
      document.removeEventListener('mouseup', handleMouseUp)
    }
  }, [isResizing, placement, maxContentHeight])

  return {
    containerRef,
    panelRef,
    containerWidth,
    clampedContentHeight,
    parentHeight,
    panelHeaderHeight: GRAPH_PANEL_HEADER_HEIGHT,
    isResizing,
    handleResizeStart,
  }
}
