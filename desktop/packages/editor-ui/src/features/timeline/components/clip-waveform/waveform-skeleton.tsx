import { memo } from 'react'

const WAVEFORM_HEIGHT = 32

interface WaveformSkeletonProps {
  clipWidth: number
  height?: number
  className?: string
}

export const WaveformSkeleton = memo(function WaveformSkeleton({
  clipWidth,
  height = WAVEFORM_HEIGHT,
  className = '',
}: WaveformSkeletonProps) {
  return (
    <div
      className={`absolute left-0 right-0 overflow-hidden bg-timeline-audio/10 ${className}`}
      style={{
        height,
        width: clipWidth,
        backgroundImage: `linear-gradient(
          90deg,
          transparent 0%,
          color-mix(in srgb, var(--waveform) 15%, transparent) 50%,
          transparent 100%
        )`,
        backgroundSize: '120px 100%',
        animation: 'filmstrip-shimmer 1.5s ease-in-out infinite',
      }}
    />
  )
})
