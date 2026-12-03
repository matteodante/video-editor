import { memo, useEffect, useRef, useState } from 'react'

export const TimelineViewportCuller = memo(function TimelineViewportCuller({
  children,
}: {
  children: React.ReactNode
}) {
  const rootRef = useRef<HTMLDivElement>(null)
  const [isNearViewport, setIsNearViewport] = useState(true)

  useEffect(() => {
    const node = rootRef.current
    if (!node || typeof IntersectionObserver === 'undefined') return
    const scrollRoot =
      node.closest('[data-dopesheet-scroll-viewport]') ??
      node.closest('[data-testid="motion-layer-scroll-area"]')
    const observer = new IntersectionObserver(
      ([entry]) => {
        if (!entry) return
        if (!entry.isIntersecting && node.contains(document.activeElement)) return
        setIsNearViewport(entry.isIntersecting)
      },
      {
        root: scrollRoot,
        rootMargin: '96px 0px',
      },
    )
    observer.observe(node)
    return () => observer.disconnect()
  }, [])

  return (
    <div ref={rootRef} className="min-w-0 overflow-hidden">
      {isNearViewport ? children : null}
    </div>
  )
})
