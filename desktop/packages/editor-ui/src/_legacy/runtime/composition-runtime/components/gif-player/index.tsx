import React, { useMemo } from 'react'
import { AbsoluteFill, useSequenceContext } from '@/_legacy/runtime/composition-runtime/deps/player'
import { useVideoConfig } from '../../hooks/use-player-compat'
import { useGifFrames } from '@/_legacy/runtime/composition-runtime/deps/timeline'
import { GifCanvas } from './gif-canvas'

interface GifPlayerProps {
  mediaId: string
  src: string
  fit?: 'cover' | 'contain' | 'fill'
  playbackRate?: number
  loopBehavior?: 'loop' | 'pause-at-end'
  format?: 'gif' | 'webp'
  style?: React.CSSProperties
}

export const GifPlayer: React.FC<GifPlayerProps> = ({
  mediaId,
  src,
  fit = 'cover',
  playbackRate = 1,
  loopBehavior = 'loop',
  format = 'gif',
  style,
}) => {
  const sequenceContext = useSequenceContext()
  const currentFrame = sequenceContext?.localFrame ?? 0
  const { fps } = useVideoConfig()

  const { getFrameAtTime, totalDuration, isLoading, isComplete, frames, error } = useGifFrames({
    mediaId,
    blobUrl: src,
    isVisible: true,
    enabled: true,
    format,
  })

  const gifFrame = useMemo(() => {
    if (!frames || frames.length === 0 || !totalDuration) {
      return null
    }

    const timeMs = (currentFrame / fps) * 1000 * playbackRate

    let effectiveTimeMs: number
    if (loopBehavior === 'loop') {
      effectiveTimeMs = timeMs % totalDuration
    } else {
      effectiveTimeMs = Math.min(timeMs, totalDuration - 1)
    }

    return getFrameAtTime(effectiveTimeMs)
  }, [currentFrame, fps, frames, totalDuration, playbackRate, loopBehavior, getFrameAtTime])

  if (isLoading || !isComplete || !frames || frames.length === 0) {
    return (
      <AbsoluteFill
        style={{
          backgroundColor: '#1a1a1a',
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'center',
          ...style,
        }}
      >
        {error ? (
          <span style={{ color: '#ff6b6b', fontSize: 14 }}>
            {format === 'webp' ? 'WebP' : 'GIF'} load failed
          </span>
        ) : (
          <span style={{ color: '#666', fontSize: 14 }}>
            Loading {format === 'webp' ? 'WebP' : 'GIF'}...
          </span>
        )}
      </AbsoluteFill>
    )
  }

  return (
    <AbsoluteFill style={style}>
      <GifCanvas frame={gifFrame} fit={fit} />
    </AbsoluteFill>
  )
}
