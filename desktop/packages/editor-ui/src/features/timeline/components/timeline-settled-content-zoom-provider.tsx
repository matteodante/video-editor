import { startTransition, useLayoutEffect, useRef, useState, type ReactNode } from 'react'

import { SettledContentPixelsPerSecondContext } from '../contexts/timeline-zoom-context'
import { useZoomStore } from '../stores/zoom-store'

interface SettledContentZoomBridge {
  generation: number
  pixelsPerSecond: number
}

export function TimelineSettledContentZoomProvider({ children }: { children: ReactNode }) {
  const initialPixelsPerSecondRef = useRef(useZoomStore.getState().contentPixelsPerSecond)
  const initialPixelsPerSecond = initialPixelsPerSecondRef.current
  const interactionGenerationRef = useRef(0)
  const committedBridgeRef = useRef<SettledContentZoomBridge>({
    generation: 0,
    pixelsPerSecond: initialPixelsPerSecond,
  })
  const pendingBridgeRef = useRef<SettledContentZoomBridge | null>(null)
  const [bridge, setBridge] = useState(committedBridgeRef.current)

  useLayoutEffect(() => {
    if (pendingBridgeRef.current === bridge) {
      pendingBridgeRef.current = null
    }
    if (bridge.generation === interactionGenerationRef.current) {
      committedBridgeRef.current = bridge
    }
  }, [bridge])

  useLayoutEffect(() => {
    const publishZoomState = (
      state: ReturnType<typeof useZoomStore.getState>,
      previousState: ReturnType<typeof useZoomStore.getState>,
    ) => {
      if (state.isZoomInteracting && !previousState.isZoomInteracting) {
        if (pendingBridgeRef.current === null) {
          return
        }

        const generation = interactionGenerationRef.current + 1
        interactionGenerationRef.current = generation
        const stableBridge: SettledContentZoomBridge = {
          generation,
          pixelsPerSecond: committedBridgeRef.current.pixelsPerSecond,
        }
        pendingBridgeRef.current = null
        committedBridgeRef.current = stableBridge
        setBridge(stableBridge)
        return
      }

      if (state.contentPixelsPerSecond === previousState.contentPixelsPerSecond) {
        return
      }

      const generation = interactionGenerationRef.current
      const nextBridge: SettledContentZoomBridge = {
        generation,
        pixelsPerSecond: state.contentPixelsPerSecond,
      }
      pendingBridgeRef.current = nextBridge
      startTransition(() => {
        setBridge(nextBridge)
      })
    }

    const unsubscribe = useZoomStore.subscribe(publishZoomState)
    const currentState = useZoomStore.getState()
    if (currentState.contentPixelsPerSecond !== initialPixelsPerSecond) {
      publishZoomState(currentState, {
        ...currentState,
        contentPixelsPerSecond: initialPixelsPerSecond,
      })
    }
    return unsubscribe
  }, [initialPixelsPerSecond])

  const pixelsPerSecond =
    bridge.generation === interactionGenerationRef.current
      ? bridge.pixelsPerSecond
      : committedBridgeRef.current.pixelsPerSecond

  return (
    <SettledContentPixelsPerSecondContext.Provider value={pixelsPerSecond}>
      {children}
    </SettledContentPixelsPerSecondContext.Provider>
  )
}
