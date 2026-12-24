import { useCallback, useRef } from 'react'

/**
 * A menu takes the focus back while it closes, so a field its entry opened would be left at once.
 * What is given to `afterMenu` runs when the menu is gone: pass `onCloseAutoFocus` to its content.
 */
export function useAfterMenu() {
  const pendingRef = useRef<(() => void) | null>(null)
  const afterMenu = useCallback((run: () => void) => {
    pendingRef.current = run
  }, [])
  const onCloseAutoFocus = useCallback((event: Event) => {
    const run = pendingRef.current
    if (!run) return
    pendingRef.current = null
    event.preventDefault()
    run()
  }, [])
  return { afterMenu, onCloseAutoFocus }
}
