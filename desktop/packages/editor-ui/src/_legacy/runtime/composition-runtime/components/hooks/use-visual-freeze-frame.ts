import { useRef } from 'react'
import { usePlaybackStore } from '@/_legacy/runtime/composition-runtime/deps/stores'

export function useVisualFreezeFrame(liveFrame: number): number {
  const frozen = usePlaybackStore((s) => s.compositionVisualFrozen)
  const heldFrameRef = useRef(liveFrame)
  if (!frozen) {
    heldFrameRef.current = liveFrame
  }
  return frozen ? heldFrameRef.current : liveFrame
}
