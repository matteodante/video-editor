import { startTransition, useEffect, useRef, useState } from 'react'

export function useRafDeferredValue<T>(value: T): T {
  const [deferredValue, setDeferredValue] = useState(value)
  const latestValueRef = useRef(value)
  latestValueRef.current = value

  useEffect(() => {
    if (Object.is(deferredValue, value)) return

    const rafId = requestAnimationFrame(() => {
      startTransition(() => {
        setDeferredValue(latestValueRef.current)
      })
    })

    return () => cancelAnimationFrame(rafId)
  }, [deferredValue, value])

  return deferredValue
}
