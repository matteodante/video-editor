import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  createSourceTransportRunner,
  type SourceTransportEngine,
} from '../utils/source-transport-engines'
import {
  SOURCE_TRANSPORT_PAUSED,
  type SourceTransportAction,
  type SourceTransportBounds,
  type SourceTransportMode,
} from '../utils/source-transport'

export interface SourceTransport {
  /** Re-renders on play, stop, direction and rate changes; frame changes go through `onFrameChange`. */
  readonly mode: SourceTransportMode
  readonly dispatch: (action: SourceTransportAction) => void
  readonly getFrame: () => number
  readonly isPlaying: () => boolean
  readonly onFrameChange: (listener: (frame: number) => void) => () => void
}

/** The Source Monitor transport over `engine`, for React: see `createSourceTransportRunner`. */
export function useSourceTransport(
  engine: SourceTransportEngine,
  getBounds: () => SourceTransportBounds,
): SourceTransport {
  const getBoundsRef = useRef(getBounds)
  getBoundsRef.current = getBounds
  const runner = useMemo(
    () => createSourceTransportRunner(engine, () => getBoundsRef.current()),
    [engine],
  )
  const [mode, setMode] = useState<SourceTransportMode>(SOURCE_TRANSPORT_PAUSED)

  useEffect(() => {
    setMode(runner.state().mode)
    const unsubscribe = runner.subscribe((state, previous) => {
      if (state.mode !== previous.mode) setMode(state.mode)
    })
    const disconnect = runner.connect()
    return () => {
      disconnect()
      unsubscribe()
    }
  }, [runner])

  const getFrame = useCallback(() => runner.state().frame, [runner])
  const isPlaying = useCallback(() => runner.state().mode.kind !== 'paused', [runner])
  const onFrameChange = useCallback(
    (listener: (frame: number) => void) =>
      runner.subscribe((state, previous) => {
        if (state.frame !== previous.frame) listener(state.frame)
      }),
    [runner],
  )

  return useMemo(
    () => ({ mode, dispatch: runner.dispatch, getFrame, isPlaying, onFrameChange }),
    [getFrame, isPlaying, mode, onFrameChange, runner],
  )
}
