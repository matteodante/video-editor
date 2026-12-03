import { useState, useCallback, useEffect, useMemo, useRef, useEffectEvent } from 'react'

export interface MarqueeState {
  active: boolean
  startX: number
  startY: number
  currentX: number
  currentY: number
}

export interface Rect {
  left: number
  top: number
  right: number
  bottom: number
  width: number
  height: number
}

export interface MarqueeItem {
  id: string
  getBoundingRect: () => Rect | null
}

interface ResolvedMarqueeItem {
  id: string
  rect: Rect | null
}

export interface MarqueeController {
  subscribe: (listener: () => void) => () => void
  getSnapshot: () => MarqueeState
}

interface UseMarqueeSelectionOptions {
  containerRef: React.RefObject<HTMLElement>

  hitAreaRef?: React.RefObject<HTMLElement>

  items: MarqueeItem[]

  resolveItems?: () => ResolvedMarqueeItem[]

  onSelectionChange?: (selectedIds: string[]) => void

  onPreviewSelectionChange?: (selectedIds: string[]) => void

  committedSelectionIds?: readonly string[]

  onGestureEnd?: (event: MouseEvent, wasActualDrag: boolean) => void

  onGestureCancel?: (wasActualDrag: boolean) => void

  enabled?: boolean

  appendMode?: boolean

  threshold?: number

  commitSelectionOnMouseUp?: boolean

  liveCommitThrottleMs?: number
}

function rectIntersects(rect1: Rect, rect2: Rect): boolean {
  return !(
    rect1.right < rect2.left ||
    rect1.left > rect2.right ||
    rect1.bottom < rect2.top ||
    rect1.top > rect2.bottom
  )
}

export function getMarqueeRect(
  startX: number,
  startY: number,
  currentX: number,
  currentY: number,
): Rect {
  const left = Math.min(startX, currentX)
  const top = Math.min(startY, currentY)
  const right = Math.max(startX, currentX)
  const bottom = Math.max(startY, currentY)

  return {
    left,
    top,
    right,
    bottom,
    width: right - left,
    height: bottom - top,
  }
}

function areStringListsEqual(previous: readonly string[], next: readonly string[]): boolean {
  if (previous.length !== next.length) {
    return false
  }

  for (let index = 0; index < previous.length; index += 1) {
    if (previous[index] !== next[index]) {
      return false
    }
  }

  return true
}

const INACTIVE_SNAPSHOT: MarqueeState = Object.freeze({
  active: false,
  startX: 0,
  startY: 0,
  currentX: 0,
  currentY: 0,
})

let marqueeJustFinished = false

export function isMarqueeJustFinished(): boolean {
  return marqueeJustFinished
}

export function useMarqueeSelection({
  containerRef,
  hitAreaRef,
  items,
  resolveItems,
  onSelectionChange,
  onPreviewSelectionChange,
  committedSelectionIds,
  onGestureEnd,
  onGestureCancel,
  enabled = true,
  appendMode = false,
  threshold = 5,
  commitSelectionOnMouseUp = false,
  liveCommitThrottleMs = 0,
}: UseMarqueeSelectionOptions) {
  const boundsRef = hitAreaRef ?? containerRef

  const marqueeRef = useRef({ startX: 0, startY: 0, currentX: 0, currentY: 0 })

  const snapshotRef = useRef<MarqueeState>(INACTIVE_SNAPSHOT)
  const listenersRef = useRef<Set<() => void>>(new Set())

  const subscribe = useCallback((listener: () => void) => {
    const listeners = listenersRef.current
    listeners.add(listener)
    return () => {
      listeners.delete(listener)
    }
  }, [])

  const getSnapshot = useCallback(() => snapshotRef.current, [])

  const publishSnapshot = useCallback((next: MarqueeState) => {
    snapshotRef.current = next
    listenersRef.current.forEach((listener) => listener())
  }, [])

  const [isActive, setIsActive] = useState(false)

  const isDraggingRef = useRef(false)
  const hasMovedRef = useRef(false)
  const onSelectionChangeRef = useRef(onSelectionChange)
  const onPreviewSelectionChangeRef = useRef(onPreviewSelectionChange)
  const committedSelectionIdsRef = useRef(committedSelectionIds)
  const prevSelectedIdsRef = useRef<string[]>([])
  const rafIdRef = useRef<number | null>(null)
  const itemsRef = useRef(items)
  const resolveItemsRef = useRef(resolveItems)
  const enabledRef = useRef(enabled)
  const resolvedItemsRef = useRef<ResolvedMarqueeItem[] | null>(null)
  const liveCommitTimeoutRef = useRef<ReturnType<typeof setTimeout> | null>(null)
  const pendingLiveCommitIdsRef = useRef<string[] | null>(null)
  const lastLiveCommitTimeRef = useRef(0)
  const gestureStartSelectionIdsRef = useRef<string[] | null>(null)
  const hasLiveCommittedRef = useRef(false)

  useEffect(() => {
    onSelectionChangeRef.current = onSelectionChange
  }, [onSelectionChange])

  useEffect(() => {
    onPreviewSelectionChangeRef.current = onPreviewSelectionChange
  }, [onPreviewSelectionChange])

  useEffect(() => {
    committedSelectionIdsRef.current = committedSelectionIds
  }, [committedSelectionIds])

  useEffect(() => {
    itemsRef.current = items
  }, [items])

  useEffect(() => {
    resolveItemsRef.current = resolveItems
  }, [resolveItems])

  useEffect(() => {
    enabledRef.current = enabled
  }, [enabled])

  const captureResolvedItems = useCallback(() => {
    resolvedItemsRef.current =
      resolveItemsRef.current?.() ??
      itemsRef.current.map((item) => ({
        id: item.id,
        rect: item.getBoundingRect(),
      }))
  }, [])

  const flushLiveCommit = useCallback((ids: string[]) => {
    if (liveCommitTimeoutRef.current !== null) {
      clearTimeout(liveCommitTimeoutRef.current)
      liveCommitTimeoutRef.current = null
    }
    pendingLiveCommitIdsRef.current = null
    lastLiveCommitTimeRef.current = performance.now()
    hasLiveCommittedRef.current = true
    onSelectionChangeRef.current?.(ids)
  }, [])

  const scheduleLiveCommit = useCallback(
    (ids: string[]) => {
      if (!commitSelectionOnMouseUp || liveCommitThrottleMs <= 0) {
        return false
      }

      const now = performance.now()
      const elapsed = now - lastLiveCommitTimeRef.current

      if (elapsed >= liveCommitThrottleMs) {
        flushLiveCommit(ids)
        return true
      }

      pendingLiveCommitIdsRef.current = ids
      if (liveCommitTimeoutRef.current === null) {
        liveCommitTimeoutRef.current = setTimeout(
          () => {
            const pendingIds = pendingLiveCommitIdsRef.current
            if (!pendingIds) {
              liveCommitTimeoutRef.current = null
              return
            }
            flushLiveCommit(pendingIds)
          },
          Math.max(0, liveCommitThrottleMs - elapsed),
        )
      }

      return true
    },
    [commitSelectionOnMouseUp, flushLiveCommit, liveCommitThrottleMs],
  )

  const updateSelectionFromRefs = useCallback(() => {
    if (!containerRef.current) return

    const container = containerRef.current
    const containerRect = container.getBoundingClientRect()
    const m = marqueeRef.current

    const marqueeRect = getMarqueeRect(
      m.startX - container.scrollLeft + containerRect.left,
      m.startY - container.scrollTop + containerRect.top,
      m.currentX - container.scrollLeft + containerRect.left,
      m.currentY - container.scrollTop + containerRect.top,
    )

    const currentItems =
      resolvedItemsRef.current ??
      itemsRef.current.map((item) => ({
        id: item.id,
        rect: item.getBoundingRect(),
      }))
    const intersectingIds = currentItems
      .filter((item) => {
        if (!item.rect) return false
        return rectIntersects(marqueeRect, item.rect)
      })
      .map((item) => item.id)

    const prevIds = prevSelectedIdsRef.current
    if (!areStringListsEqual(prevIds, intersectingIds)) {
      prevSelectedIdsRef.current = intersectingIds
      if (commitSelectionOnMouseUp) {
        onPreviewSelectionChangeRef.current?.(intersectingIds)
        scheduleLiveCommit(intersectingIds)
      } else {
        onSelectionChangeRef.current?.(intersectingIds)
      }
    }
  }, [commitSelectionOnMouseUp, containerRef, scheduleLiveCommit])

  const cancelGesture = useEffectEvent(() => {
    if (!isDraggingRef.current) return

    const wasActualDrag = hasMovedRef.current
    const selectionToRestore = hasLiveCommittedRef.current
      ? gestureStartSelectionIdsRef.current
      : null

    if (rafIdRef.current !== null) {
      cancelAnimationFrame(rafIdRef.current)
      rafIdRef.current = null
    }
    if (liveCommitTimeoutRef.current !== null) {
      clearTimeout(liveCommitTimeoutRef.current)
      liveCommitTimeoutRef.current = null
    }

    isDraggingRef.current = false
    hasMovedRef.current = false
    marqueeRef.current = { startX: 0, startY: 0, currentX: 0, currentY: 0 }
    resolvedItemsRef.current = null
    pendingLiveCommitIdsRef.current = null
    lastLiveCommitTimeRef.current = 0
    gestureStartSelectionIdsRef.current = null
    hasLiveCommittedRef.current = false

    setIsActive(false)
    publishSnapshot(INACTIVE_SNAPSHOT)

    if (commitSelectionOnMouseUp) {
      onPreviewSelectionChangeRef.current?.([])
    }
    if (selectionToRestore !== null) {
      onSelectionChangeRef.current?.(selectionToRestore)
    }
    onGestureCancel?.(wasActualDrag)
  })

  const onMouseDown = useEffectEvent((e: MouseEvent) => {
    cancelGesture()

    if (!enabledRef.current || !containerRef.current || !boundsRef.current) return

    if (e.button !== 0) return

    const boundsEl = boundsRef.current
    const rect = boundsEl.getBoundingClientRect()

    if (
      e.clientX < rect.left ||
      e.clientX > rect.right ||
      e.clientY < rect.top ||
      e.clientY > rect.bottom
    ) {
      return
    }

    const target = e.target as HTMLElement
    if (
      target.tagName === 'BUTTON' ||
      target.tagName === 'INPUT' ||
      target.tagName === 'A' ||
      target.closest('button') ||
      target.closest('input') ||
      target.closest('a') ||
      target.closest('[role="button"]') ||
      target.closest('[data-item-id]') ||
      target.closest('[data-timeline-density-bucket]') ||
      target.closest('[data-media-id]') ||
      target.closest('[data-composition-id]') ||
      target.closest('.timeline-ruler') ||
      target.closest('[data-marquee-ignore]') ||
      target.closest('[data-playhead-handle]') ||
      target.closest('[data-gizmo]') ||
      target.closest('[data-resize-handle]') ||
      target.closest('[data-track-push]') ||
      target.style.cursor === 'col-resize' ||
      target.style.cursor === 'ns-resize'
    ) {
      return
    }
    isDraggingRef.current = true
    hasMovedRef.current = false
    gestureStartSelectionIdsRef.current = committedSelectionIdsRef.current
      ? [...committedSelectionIdsRef.current]
      : null
    hasLiveCommittedRef.current = false
    prevSelectedIdsRef.current = []
    resolvedItemsRef.current = null
    pendingLiveCommitIdsRef.current = null
    if (liveCommitTimeoutRef.current !== null) {
      clearTimeout(liveCommitTimeoutRef.current)
      liveCommitTimeoutRef.current = null
    }
    lastLiveCommitTimeRef.current = 0

    const container = containerRef.current
    const containerRect = container.getBoundingClientRect()
    const startX = e.clientX - containerRect.left + container.scrollLeft
    const startY = e.clientY - containerRect.top + container.scrollTop

    marqueeRef.current = { startX, startY, currentX: startX, currentY: startY }

    if (!appendMode) {
      prevSelectedIdsRef.current = []
      if (commitSelectionOnMouseUp) {
        onPreviewSelectionChangeRef.current?.([])
      }
    }
  })

  const onMouseMove = useEffectEvent((e: MouseEvent) => {
    if (!isDraggingRef.current || !containerRef.current) return

    const container = containerRef.current
    const rect = container.getBoundingClientRect()

    const rawX = e.clientX - rect.left + container.scrollLeft
    const rawY = e.clientY - rect.top + container.scrollTop
    const currentX = Math.max(
      container.scrollLeft,
      Math.min(container.scrollLeft + container.clientWidth, rawX),
    )
    const currentY = Math.max(
      container.scrollTop,
      Math.min(container.scrollTop + container.clientHeight, rawY),
    )

    if (!hasMovedRef.current) {
      const m = marqueeRef.current
      const deltaX = Math.abs(currentX - m.startX)
      const deltaY = Math.abs(currentY - m.startY)

      if (deltaX > threshold || deltaY > threshold) {
        hasMovedRef.current = true
        captureResolvedItems()
        setIsActive(true)
        publishSnapshot({
          active: true,
          startX: m.startX,
          startY: m.startY,
          currentX,
          currentY,
        })
      } else {
        return
      }
    }

    marqueeRef.current.currentX = currentX
    marqueeRef.current.currentY = currentY

    if (rafIdRef.current === null) {
      rafIdRef.current = requestAnimationFrame(() => {
        rafIdRef.current = null
        const m = marqueeRef.current

        publishSnapshot({
          active: true,
          startX: m.startX,
          startY: m.startY,
          currentX: m.currentX,
          currentY: m.currentY,
        })

        updateSelectionFromRefs()
      })
    }
  })

  const onMouseUp = useEffectEvent((e: MouseEvent) => {
    if (!isDraggingRef.current) return

    const wasActualDrag = hasMovedRef.current

    onGestureEnd?.(e, wasActualDrag)

    if (rafIdRef.current !== null) {
      cancelAnimationFrame(rafIdRef.current)
      rafIdRef.current = null
    }

    isDraggingRef.current = false
    hasMovedRef.current = false
    marqueeRef.current = { startX: 0, startY: 0, currentX: 0, currentY: 0 }
    resolvedItemsRef.current = null

    setIsActive(false)
    publishSnapshot(INACTIVE_SNAPSHOT)

    if (wasActualDrag) {
      if (commitSelectionOnMouseUp) {
        onPreviewSelectionChangeRef.current?.([])
        if (liveCommitThrottleMs > 0) {
          flushLiveCommit(prevSelectedIdsRef.current)
        } else {
          onSelectionChangeRef.current?.(prevSelectedIdsRef.current)
        }
      }
      e.stopPropagation()
      e.preventDefault()

      marqueeJustFinished = true
      requestAnimationFrame(() => {
        marqueeJustFinished = false
      })
    } else if (commitSelectionOnMouseUp) {
      if (liveCommitThrottleMs > 0) {
        if (liveCommitTimeoutRef.current !== null) {
          clearTimeout(liveCommitTimeoutRef.current)
          liveCommitTimeoutRef.current = null
        }
        pendingLiveCommitIdsRef.current = null
      }
      onPreviewSelectionChangeRef.current?.([])
    }
    gestureStartSelectionIdsRef.current = null
    hasLiveCommittedRef.current = false
  })

  useEffect(() => {
    return () => {
      if (rafIdRef.current !== null) {
        cancelAnimationFrame(rafIdRef.current)
      }
      if (liveCommitTimeoutRef.current !== null) {
        clearTimeout(liveCommitTimeoutRef.current)
      }
    }
  }, [])

  useEffect(() => {
    document.addEventListener('mousedown', onMouseDown, true)
    document.addEventListener('mousemove', onMouseMove)
    document.addEventListener('mouseup', onMouseUp, true)
    window.addEventListener('blur', cancelGesture)

    const handleVisibilityChange = () => {
      if (document.hidden) {
        cancelGesture()
      }
    }
    document.addEventListener('visibilitychange', handleVisibilityChange)

    return () => {
      document.removeEventListener('mousedown', onMouseDown, true)
      document.removeEventListener('mousemove', onMouseMove)
      document.removeEventListener('mouseup', onMouseUp, true)
      window.removeEventListener('blur', cancelGesture)
      document.removeEventListener('visibilitychange', handleVisibilityChange)
    }
  }, [])

  const marquee = useMemo<MarqueeController>(
    () => ({ subscribe, getSnapshot }),
    [subscribe, getSnapshot],
  )

  return {
    isActive,
    marquee,
    selectedIds: prevSelectedIdsRef.current,
  }
}
