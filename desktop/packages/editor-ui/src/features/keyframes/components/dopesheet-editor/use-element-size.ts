import { useEffect, useState } from 'react'
import type { RefObject } from 'react'

export interface ElementSize {
  width: number
  height: number
}

export function useElementSize(
  ref: RefObject<HTMLElement | null>,
  options: { enabled?: boolean; deps?: ReadonlyArray<unknown> } = {},
): ElementSize {
  const { enabled = true, deps = [] } = options
  const [size, setSize] = useState<ElementSize>({ width: 0, height: 0 })

  useEffect(() => {
    if (!enabled) return
    const node = ref.current
    if (!node) return

    const update = () => {
      setSize({ width: node.clientWidth, height: node.clientHeight })
    }

    update()
    const observer = new ResizeObserver(update)
    observer.observe(node)
    return () => observer.disconnect()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [enabled, ref, ...deps])

  return size
}
