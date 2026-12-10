import {
  useRef,
  useEffect,
  useMemo,
  useCallback,
  type ComponentProps,
  type ReactNode,
} from 'react'
import { AbsoluteFill } from '@/features/preview/deps/player-core'
import {
  useClock,
  useClockIsPlaying,
  useClockPlaybackRate,
  usePlayer,
  useVideoConfig,
} from '@/features/preview/deps/player-context'
import { getBrowserMediaPlaybackRate } from '@/shared/state/playback/shuttle'
import { resolveProxyUrl } from '../utils/media-resolver'
import { usePlaybackStore } from '@/shared/state/playback'
import { useSourcePlayerStore } from '@/shared/state/source-player'
import { useMediaLibraryStore } from '@/features/preview/deps/media-library'
import { shouldSeekPlayingMedia } from '../utils/source-media-sync'
import { SourceAudioWaveform } from './source-audio-waveform'
import { LottieRenderer } from '@/infrastructure/lottie/lottie-frame-provider'

interface SourceCompositionProps {
  mediaId?: string
  src: string
  mediaType: 'video' | 'audio' | 'image' | 'lottie'
  pausedFrameSource?: 'clock' | 'source-player'
  forceFastScrub?: boolean
  /** Where a click on the audio waveform seeks; without it the waveform seeks the source clock directly. */
  onSeekFrame?: (frame: number) => void
}

function useSourceMonitorVideoSrc(mediaId: string | undefined, src: string): string {
  const useProxy = usePlaybackStore((s) => s.useProxy)
  const proxyStatus = useMediaLibraryStore((s) =>
    mediaId ? (s.proxyStatus.get(mediaId) ?? null) : null,
  )

  return useMemo(() => {
    void proxyStatus
    if (!src) return ''
    if (useProxy && mediaId) {
      return resolveProxyUrl(mediaId) || src
    }
    return src
  }, [mediaId, proxyStatus, src, useProxy])
}

export function SourceComposition({
  mediaId,
  src,
  mediaType,
  pausedFrameSource = 'source-player',
  forceFastScrub = false,
  onSeekFrame,
}: SourceCompositionProps) {
  if (mediaType === 'video') {
    return (
      <VideoSource
        mediaId={mediaId}
        src={src}
        pausedFrameSource={pausedFrameSource}
        forceFastScrub={forceFastScrub}
      />
    )
  }
  if (mediaType === 'image') {
    return <ImageSource src={src} />
  }
  if (mediaType === 'lottie') {
    return <LottieSource src={src} />
  }
  return <AudioSource mediaId={mediaId} src={src} onSeekFrame={onSeekFrame} />
}

function LottieSource({ src }: { src: string }) {
  const canvasRef = useRef<HTMLCanvasElement>(null)
  const clock = useClock()

  useEffect(() => {
    const canvas = canvasRef.current
    if (!canvas || !src) return
    const renderer = new LottieRenderer({ canvas, src, autoResize: true })
    let raf = 0
    let lastFrame = -1
    let loaded = false
    renderer.ready.then(() => {
      loaded = renderer.isLoaded
    })
    const tick = () => {
      if (loaded) {
        const total = renderer.totalFrames
        const frame =
          total > 0 ? Math.max(0, Math.min(Math.round(clock.currentFrame), total - 1)) : 0
        if (frame !== lastFrame) {
          lastFrame = frame
          renderer.renderFrame(frame)
        }
      }
      raf = requestAnimationFrame(tick)
    }
    raf = requestAnimationFrame(tick)
    return () => {
      cancelAnimationFrame(raf)
      renderer.destroy()
    }
  }, [clock, src])

  return (
    <AbsoluteFill>
      <canvas ref={canvasRef} style={{ width: '100%', height: '100%', display: 'block' }} />
    </AbsoluteFill>
  )
}

function VideoSource({
  mediaId,
  src,
  pausedFrameSource,
  forceFastScrub,
}: {
  mediaId?: string
  src: string
  pausedFrameSource: 'clock' | 'source-player'
  forceFastScrub: boolean
}) {
  const activeSrc = useSourceMonitorVideoSrc(mediaId, src)
  const clock = useClock()
  const playing = useClockIsPlaying()
  const playbackRate = useClockPlaybackRate()
  const isReverseShuttle = playbackRate < 0
  const mediaPlaybackRate = getBrowserMediaPlaybackRate(1, playbackRate)
  const followSourcePlayerFrames = pausedFrameSource === 'source-player'
  const sourcePlayerPreviewScrubbing = useSourcePlayerStore(
    (s) => followSourcePlayerFrames && s.previewSourceFrame !== null,
  )
  const isPreviewScrubbing = forceFastScrub || sourcePlayerPreviewScrubbing
  const videoRef = useRef<HTMLVideoElement | null>(null)
  const audioRef = useRef<HTMLAudioElement | null>(null)
  const latestTargetTimeRef = useRef(0)
  const { fps } = useVideoConfig()
  const playingRef = useRef(playing)
  const currentSourceFrameRef = useRef<number>(useSourcePlayerStore.getState().currentSourceFrame)
  const previewSourceFrameRef = useRef<number | null>(
    useSourcePlayerStore.getState().previewSourceFrame,
  )

  useEffect(() => {
    playingRef.current = playing
  }, [playing])

  useEffect(() => {
    if (!followSourcePlayerFrames) {
      currentSourceFrameRef.current = clock.currentFrame
      previewSourceFrameRef.current = null
      return
    }

    return useSourcePlayerStore.subscribe((state) => {
      currentSourceFrameRef.current = state.currentSourceFrame
      previewSourceFrameRef.current = state.previewSourceFrame
    })
  }, [clock.currentFrame, followSourcePlayerFrames])

  const getResolvedPausedSourceFrame = useCallback(() => {
    if (!followSourcePlayerFrames) {
      return clock.currentFrame
    }
    return previewSourceFrameRef.current ?? currentSourceFrameRef.current
  }, [clock.currentFrame, followSourcePlayerFrames])

  const syncSourceFrame = useCallback(
    (frame: number) => {
      const video = videoRef.current
      const audio = audioRef.current
      const targetTime = frame / Math.max(1, fps)
      latestTargetTimeRef.current = targetTime

      if (audio && src && audio.readyState >= 1) {
        if (!playingRef.current || shouldSeekPlayingMedia(audio, targetTime, fps)) {
          try {
            audio.currentTime = targetTime
          } catch {
            // Ignore seek errors while media is loading
          }
        }
      }

      if (!video || !activeSrc || video.readyState < 1) {
        return
      }

      if (playingRef.current) {
        if (!shouldSeekPlayingMedia(video, targetTime, fps)) {
          return
        }
        try {
          video.currentTime = targetTime
        } catch {
          // Ignore seek errors while media is loading
        }
        return
      }

      const epsilon = isPreviewScrubbing ? 0.016 : 0.001
      if (Math.abs(video.currentTime - targetTime) >= epsilon) {
        try {
          video.currentTime = targetTime
        } catch {
          // Ignore seek errors while media is loading
        }
      }
    },
    [activeSrc, fps, isPreviewScrubbing, src],
  )

  useEffect(() => {
    syncSourceFrame(playing ? clock.currentFrame : getResolvedPausedSourceFrame())
    return clock.onFrameChange((frame) => {
      if (!playingRef.current) {
        return
      }
      syncSourceFrame(frame)
    })
  }, [clock, getResolvedPausedSourceFrame, playing, syncSourceFrame])

  useEffect(() => {
    syncSourceFrame(playing ? clock.currentFrame : getResolvedPausedSourceFrame())
  }, [clock, getResolvedPausedSourceFrame, playing, syncSourceFrame])

  useEffect(() => {
    if (!followSourcePlayerFrames) {
      return
    }

    return useSourcePlayerStore.subscribe((state, prevState) => {
      if (
        playingRef.current ||
        (state.previewSourceFrame === prevState.previewSourceFrame &&
          state.currentSourceFrame === prevState.currentSourceFrame)
      ) {
        return
      }

      syncSourceFrame(state.previewSourceFrame ?? state.currentSourceFrame)
    })
  }, [followSourcePlayerFrames, syncSourceFrame])

  useEffect(() => {
    const video = videoRef.current
    if (!video || !activeSrc) return

    if (playing && !isReverseShuttle) {
      video.playbackRate = mediaPlaybackRate
      if (video.readyState >= 1) {
        try {
          video.currentTime = latestTargetTimeRef.current
        } catch {
          // Ignore seek errors while media is loading
        }
      }
      video.play().catch(() => {})
    } else {
      video.pause()
    }
  }, [activeSrc, isReverseShuttle, mediaPlaybackRate, playing])

  useEffect(() => {
    const audio = audioRef.current
    if (!audio || !src) return

    if (playing && !isReverseShuttle) {
      audio.playbackRate = mediaPlaybackRate
      if (audio.readyState >= 1) {
        try {
          audio.currentTime = latestTargetTimeRef.current
        } catch {
          // Ignore seek errors while media is loading
        }
      }
      audio.play().catch(() => {})
    } else {
      audio.pause()
    }
  }, [isReverseShuttle, mediaPlaybackRate, playing, src])

  return (
    <AbsoluteFill>
      <video
        ref={videoRef}
        src={activeSrc}
        muted
        playsInline
        preload="auto"
        style={{
          width: '100%',
          height: '100%',
          objectFit: 'contain',
          display: 'block',
        }}
      />
      <audio ref={audioRef} src={src} preload="auto" style={{ display: 'none' }} />
    </AbsoluteFill>
  )
}

function ImageSource({ src }: { src: string }) {
  return (
    <AbsoluteFill>
      <img
        src={src}
        style={{ width: '100%', height: '100%', objectFit: 'contain' }}
        alt="Source preview"
      />
    </AbsoluteFill>
  )
}

function AudioSource({
  mediaId,
  src,
  onSeekFrame,
}: {
  mediaId?: string
  src: string
  onSeekFrame?: (frame: number) => void
}) {
  const audioRef = useRef<HTMLAudioElement>(null)
  const clock = useClock()
  const playing = useClockIsPlaying()
  const playbackRate = useClockPlaybackRate()
  const isReverseShuttle = playbackRate < 0
  const mediaPlaybackRate = getBrowserMediaPlaybackRate(1, playbackRate)
  const { fps, durationInFrames } = useVideoConfig()
  const player = usePlayer(durationInFrames)
  const lastFrameRef = useRef(clock.currentFrame)

  const syncAudioFrame = useCallback(
    (frame: number) => {
      const audio = audioRef.current
      if (!audio || !src) return

      const targetTime = frame / fps
      lastFrameRef.current = frame

      const canSeek = audio.readyState >= 1
      if (!canSeek) {
        return
      }

      if (playing && !shouldSeekPlayingMedia(audio, targetTime, fps)) {
        return
      }

      try {
        audio.currentTime = targetTime
      } catch {
        // Ignore seek errors while media is loading
      }
    },
    [fps, playing, src],
  )

  useEffect(() => {
    syncAudioFrame(clock.currentFrame)
    return clock.onFrameChange((frame) => {
      syncAudioFrame(frame)
    })
  }, [clock, syncAudioFrame])

  useEffect(() => {
    syncAudioFrame(clock.currentFrame)
  }, [clock, playing, syncAudioFrame])

  useEffect(() => {
    const audio = audioRef.current
    if (!audio || !src) return

    if (playing && !isReverseShuttle) {
      audio.playbackRate = mediaPlaybackRate
      if (audio.readyState >= 1) {
        try {
          audio.currentTime = lastFrameRef.current / fps
        } catch {
          // Ignore seek errors while media is loading
        }
      }
      audio.play().catch(() => {})
    } else {
      audio.pause()
    }
  }, [playing, isReverseShuttle, mediaPlaybackRate, src, fps])

  const handleSeekSeconds = useCallback(
    (timeSeconds: number) => {
      const frame = Math.max(
        0,
        Math.min(durationInFrames - 1, Math.round(timeSeconds * Math.max(1, fps))),
      )
      lastFrameRef.current = frame
      if (onSeekFrame) {
        onSeekFrame(frame)
        return
      }
      useSourcePlayerStore.getState().setCurrentSourceFrame(frame)
      player.seek(frame)
    },
    [durationInFrames, fps, onSeekFrame, player],
  )

  return (
    <SourceAudioPicture
      mediaId={mediaId}
      src={src}
      durationSeconds={durationInFrames / Math.max(1, fps)}
      currentTimeSeconds={clock.currentFrame / Math.max(1, fps)}
      onSeekSeconds={handleSeekSeconds}
    >
      <audio ref={audioRef} src={src} preload="auto" />
    </SourceAudioPicture>
  )
}

/** An audio file's picture in the Source Monitor: its waveform with the playhead, whichever engine plays the sound. */
export function SourceAudioPicture({
  children,
  ...waveform
}: ComponentProps<typeof SourceAudioWaveform> & { children?: ReactNode }) {
  return (
    <AbsoluteFill
      style={{
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        backgroundColor: '#171821',
        padding: 18,
      }}
    >
      <div
        style={{
          width: '100%',
          height: 'min(100%, 360px)',
          maxHeight: '100%',
          display: 'flex',
          flexDirection: 'column',
          alignItems: 'stretch',
          justifyContent: 'center',
        }}
      >
        <SourceAudioWaveform {...waveform} />
      </div>
      {children}
    </AbsoluteFill>
  )
}
