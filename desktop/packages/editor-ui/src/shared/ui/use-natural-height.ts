import { useEffect, useState, type RefObject } from 'react'

export function useNaturalHeight(ref: RefObject<HTMLElement | null>, enabled = true): number {
  const [height, setHeight] = useState(0)
  useEffect(() => {
    if (!enabled) return
    const node = ref.current
    if (!node) return
    const update = () => setHeight(node.clientHeight)
    update()
    const observer = new ResizeObserver(update)
    observer.observe(node)
    return () => observer.disconnect()
  }, [enabled, ref])
  return height
}
