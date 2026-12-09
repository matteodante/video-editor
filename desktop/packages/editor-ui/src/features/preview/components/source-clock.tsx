import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type HTMLAttributes,
  type ReactNode,
} from 'react'

export interface PlayerRef {
  play: () => void
  pause: () => void
  toggle: () => void
  seekTo: (frame: number) => void
  seek: (frame: number) => void
  frameBack: (frames?: number) => void
  frameForward: (frames?: number) => void
  isPlaying: () => boolean
  getPlaybackRate: () => number
  setPlaybackRate: (rate: number) => void
  setVolume: (volume: number) => void
  setMuted: (muted: boolean) => void
}

export interface VideoConfigValue {
  fps: number
  width: number
  height: number
  durationInFrames: number
}

const VideoConfigContext = createContext<VideoConfigValue>({
  fps: 30,
  width: 640,
  height: 360,
  durationInFrames: 1,
})

export function VideoConfigProvider({
  fps,
  width,
  height,
  durationInFrames,
  children,
}: VideoConfigValue & { children: ReactNode }) {
  const value = useMemo(
    () => ({ fps, width, height, durationInFrames }),
    [fps, width, height, durationInFrames],
  )
  return <VideoConfigContext.Provider value={value}>{children}</VideoConfigContext.Provider>
}

export function useVideoConfig(): VideoConfigValue {
  return useContext(VideoConfigContext)
}

export function AbsoluteFill({
  style,
  children,
  ...rest
}: HTMLAttributes<HTMLDivElement> & { style?: CSSProperties; children?: ReactNode }) {
  return (
    <div
      style={{
        position: 'absolute',
        inset: 0,
        display: 'flex',
        flexDirection: 'column',
        ...style,
      }}
      {...rest}
    >
      {children}
    </div>
  )
}

export function PlayerEmitterProvider({ children }: { children: ReactNode }) {
  return <>{children}</>
}

export interface SourceClockController {
  readonly currentFrame: number
  readonly isPlaying: boolean
  seekToFrame: (frame: number) => void
  onFrameChange: (listener: (frame: number) => void) => () => void
  play: () => void
  pause: () => void
  setPlaybackRate: (rate: number) => void
  getPlaybackRate: () => number
  setVolume: (volume: number) => void
  setMuted: (muted: boolean) => void
}

interface SourceClockContextValue {
  clock: SourceClockController
  isPlaying: boolean
  playbackRate: number
  durationInFrames: number
}

const SourceClockContext = createContext<SourceClockContextValue | null>(null)

export function ClockBridgeProvider({
  fps,
  durationInFrames,
  initialFrame = 0,
  onVolumeChange,
  children,
}: {
  fps: number
  durationInFrames: number
  initialFrame?: number
  onVolumeChange?: (volume: number, muted: boolean) => void
  children: ReactNode
}) {
  const [isPlaying, setIsPlaying] = useState(false)
  const [playbackRate, setPlaybackRateState] = useState(1)
  const clampedInitial = Math.max(0, Math.min(Math.max(0, durationInFrames - 1), Math.round(initialFrame)))
  const frameRef = useRef(clampedInitial)
  const exactFrameRef = useRef(clampedInitial)
  const playingRef = useRef(false)
  const rateRef = useRef(1)
  const volumeRef = useRef(1)
  const mutedRef = useRef(false)
  const listenersRef = useRef(new Set<(frame: number) => void>())
  const maxFrame = Math.max(0, durationInFrames - 1)
  const safeFps = Math.max(1, fps)

  const emitFrame = useCallback((frame: number) => {
    for (const listener of listenersRef.current) {
      listener(frame)
    }
  }, [])

  const seekToFrame = useCallback(
    (frame: number) => {
      const clamped = Math.max(0, Math.min(maxFrame, Math.round(frame)))
      exactFrameRef.current = clamped
      frameRef.current = clamped
      emitFrame(clamped)
    },
    [emitFrame, maxFrame],
  )

  const pause = useCallback(() => {
    if (!playingRef.current) return
    playingRef.current = false
    setIsPlaying(false)
  }, [])

  const play = useCallback(() => {
    if (playingRef.current) return
    if (rateRef.current >= 0 && frameRef.current >= maxFrame) {
      exactFrameRef.current = 0
      frameRef.current = 0
      emitFrame(0)
    } else if (rateRef.current < 0 && frameRef.current <= 0) {
      exactFrameRef.current = maxFrame
      frameRef.current = maxFrame
      emitFrame(maxFrame)
    }
    playingRef.current = true
    setIsPlaying(true)
  }, [emitFrame, maxFrame])

  const setPlaybackRate = useCallback((rate: number) => {
    const next = Number.isFinite(rate) && rate !== 0 ? rate : 1
    rateRef.current = next
    setPlaybackRateState(next)
  }, [])

  const setVolume = useCallback(
    (volume: number) => {
      volumeRef.current = volume
      onVolumeChange?.(volume, mutedRef.current)
    },
    [onVolumeChange],
  )

  const setMuted = useCallback(
    (muted: boolean) => {
      mutedRef.current = muted
      onVolumeChange?.(volumeRef.current, muted)
    },
    [onVolumeChange],
  )

  useEffect(() => {
    if (frameRef.current > maxFrame) {
      exactFrameRef.current = maxFrame
      frameRef.current = maxFrame
      emitFrame(maxFrame)
    }
  }, [emitFrame, maxFrame])

  useEffect(() => {
    if (!isPlaying) return
    let rafId = 0
    let lastTs = performance.now()
    const tick = (now: number) => {
      if (!playingRef.current) return
      const dtSec = Math.max(0, (now - lastTs) / 1000)
      lastTs = now
      const nextExact = exactFrameRef.current + dtSec * safeFps * rateRef.current
      if (rateRef.current >= 0 && nextExact >= maxFrame) {
        exactFrameRef.current = maxFrame
        if (frameRef.current !== maxFrame) {
          frameRef.current = maxFrame
          emitFrame(maxFrame)
        }
        playingRef.current = false
        setIsPlaying(false)
        return
      }
      if (rateRef.current < 0 && nextExact <= 0) {
        exactFrameRef.current = 0
        if (frameRef.current !== 0) {
          frameRef.current = 0
          emitFrame(0)
        }
        playingRef.current = false
        setIsPlaying(false)
        return
      }
      exactFrameRef.current = nextExact
      const nextInt = Math.max(0, Math.min(maxFrame, Math.floor(nextExact)))
      if (nextInt !== frameRef.current) {
        frameRef.current = nextInt
        emitFrame(nextInt)
      }
      rafId = requestAnimationFrame(tick)
    }
    rafId = requestAnimationFrame(tick)
    return () => cancelAnimationFrame(rafId)
  }, [emitFrame, isPlaying, maxFrame, safeFps])

  const clock = useMemo<SourceClockController>(
    () => ({
      get currentFrame() {
        return frameRef.current
      },
      get isPlaying() {
        return playingRef.current
      },
      seekToFrame,
      onFrameChange: (listener) => {
        listenersRef.current.add(listener)
        return () => {
          listenersRef.current.delete(listener)
        }
      },
      play,
      pause,
      setPlaybackRate,
      getPlaybackRate: () => rateRef.current,
      setVolume,
      setMuted,
    }),
    [pause, play, seekToFrame, setMuted, setPlaybackRate, setVolume],
  )

  const ctxValue = useMemo<SourceClockContextValue>(
    () => ({ clock, isPlaying, playbackRate, durationInFrames }),
    [clock, durationInFrames, isPlaying, playbackRate],
  )

  return <SourceClockContext.Provider value={ctxValue}>{children}</SourceClockContext.Provider>
}

function useClockContext(): SourceClockContextValue {
  const ctx = useContext(SourceClockContext)
  if (!ctx) {
    throw new Error('Source clock hooks must be used inside ClockBridgeProvider')
  }
  return ctx
}

export function useClock(): SourceClockController {
  return useClockContext().clock
}

export function useClockIsPlaying(): boolean {
  return useClockContext().isPlaying
}

export function useClockPlaybackRate(): number {
  return useClockContext().playbackRate
}

export function usePlayer(totalFramesOverride?: number): PlayerRef {
  const { clock, durationInFrames } = useClockContext()
  const total = Math.max(1, totalFramesOverride ?? durationInFrames)
  return useMemo<PlayerRef>(
    () => ({
      play: () => clock.play(),
      pause: () => clock.pause(),
      toggle: () => {
        if (clock.isPlaying) clock.pause()
        else clock.play()
      },
      seekTo: (frame: number) => clock.seekToFrame(Math.max(0, Math.min(total - 1, frame))),
      seek: (frame: number) => clock.seekToFrame(Math.max(0, Math.min(total - 1, frame))),
      frameBack: (frames = 1) => {
        clock.pause()
        clock.seekToFrame(clock.currentFrame - frames)
      },
      frameForward: (frames = 1) => {
        clock.pause()
        clock.seekToFrame(clock.currentFrame + frames)
      },
      isPlaying: () => clock.isPlaying,
      getPlaybackRate: () => clock.getPlaybackRate(),
      setPlaybackRate: (rate: number) => clock.setPlaybackRate(rate),
      setVolume: (volume: number) => clock.setVolume(volume),
      setMuted: (muted: boolean) => clock.setMuted(muted),
    }),
    [clock, total],
  )
}
