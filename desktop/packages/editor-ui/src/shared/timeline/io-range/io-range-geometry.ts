import { useCallback, useRef, useState, type RefObject } from 'react'

export const IO_HANDLE_WIDTH = 6
export const IO_HANDLE_COLOR = 'var(--color-timeline-io-handle)'

export function computeIoGripWidth(spanPx: number | null, nominal = IO_HANDLE_WIDTH): number {
  if (spanPx === null) return nominal
  return Math.max(0, Math.min(nominal, spanPx / 2))
}

export function useMeasuredWidth<T extends HTMLElement>(
  ref?: RefObject<T | null>,
): {
  width: number
  measureRef: (node: T | null) => void
} {
  const [width, setWidth] = useState(0)
  const observerRef = useRef<ResizeObserver | null>(null)

  const measureRef = useCallback(
    (node: T | null) => {
      if (ref) ref.current = node
      observerRef.current?.disconnect()
      if (!node) {
        observerRef.current = null
        return
      }
      const update = () => setWidth(node.clientWidth)
      update()
      const observer = new ResizeObserver(update)
      observer.observe(node)
      observerRef.current = observer
    },
    [ref],
  )

  return { width, measureRef }
}
