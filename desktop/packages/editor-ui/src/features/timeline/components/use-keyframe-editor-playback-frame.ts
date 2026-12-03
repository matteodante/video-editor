import { useEffect, useRef, useState, type RefObject } from 'react'
import { usePlaybackStore } from '@/shared/state/playback'

export function useKeyframeEditorPlaybackFrame(
  selectedItemId: string | null,
  editorScrubbingRef: RefObject<boolean>,
): number {
  const [frame, setFrame] = useState(() => usePlaybackStore.getState().currentFrame)
  const frameRef = useRef(frame)

  useEffect(() => {
    const nextFrame = usePlaybackStore.getState().currentFrame
    frameRef.current = nextFrame
    setFrame(nextFrame)
  }, [selectedItemId])

  useEffect(() => {
    let wasPlaying = usePlaybackStore.getState().isPlaying
    let rafId: number | null = null
    let pendingFrame: number | null = null

    const flush = () => {
      rafId = null
      if (pendingFrame === null) return
      const nextFrame = pendingFrame
      pendingFrame = null
      if (frameRef.current === nextFrame) return
      frameRef.current = nextFrame
      setFrame(nextFrame)
    }

    const commitFrame = (nextFrame: number) => {
      pendingFrame = nextFrame
      if (rafId === null) {
        rafId = requestAnimationFrame(flush)
      }
    }

    const unsubscribe = usePlaybackStore.subscribe((state) => {
      const nextFrame = state.currentFrame

      if (state.isPlaying) {
        wasPlaying = true
        return
      }

      if (wasPlaying) {
        wasPlaying = false
        commitFrame(nextFrame)
        return
      }

      const isSettledSeek = state.previewFrame === null
      if (isSettledSeek && !editorScrubbingRef.current) {
        commitFrame(nextFrame)
      }
    })

    return () => {
      unsubscribe()
      if (rafId !== null) {
        cancelAnimationFrame(rafId)
      }
    }
  }, [editorScrubbingRef, selectedItemId])

  return frame
}
