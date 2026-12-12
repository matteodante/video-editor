import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { WaveformSkeleton } from './waveform-skeleton'
import { VisibleWaveformCanvas } from './visible-waveform-canvas'
import { useWaveform } from '../../hooks/use-waveform'
import { importMediaLibraryService } from '@/features/timeline/deps/media-library-service'
import { resolveMediaUrl } from '@/features/timeline/deps/media-library-resolver'
import { useMediaBlobUrl } from '../../hooks/use-media-blob-url'
import {
  needsCustomAudioDecoder,
  startPreviewAudioConform,
  startPreviewAudioStartupWarm,
} from '@/features/timeline/deps/composition-runtime'
import { createLogger } from '@/shared/logging/logger'
import { computeWaveformRenderWindow } from './render-window'
import { computeWaveformAmplitude } from './amplitude'
import { observeParentElementHeight } from '../measure-parent-height'
import { useTimelineViewportStore } from '../../stores/timeline-viewport-store'
import { useZoomStore } from '../../stores/zoom-store'
import { CLIP_VISIBILITY_PREFETCH_MARGIN_PX } from '../../hooks/use-clip-visibility'
import { drawnSourceSeconds } from '@/studio/speed'
import { useUiThemeStore } from '@/shared/state/ui-theme-store'

const logger = createLogger('ClipWaveform')

const WAVEFORM_VERTICAL_PADDING_PX = 3

interface ClipWaveformProps {
  mediaId: string
  clipWidth: number
  renderWidth?: number
  sourceStart: number
  sourceEnd?: number
  sourceDuration: number
  trimStart: number
  speed: number
  sourceOffsetAt?: (clipSeconds: number) => number
  isReversed?: boolean
  fps: number
  isVisible: boolean
  visibleStartRatio?: number
  visibleEndRatio?: number
  pixelsPerSecond: number
  liveTimelineZoom?: boolean
}

export const ClipWaveform = memo(function ClipWaveform({
  mediaId,
  clipWidth,
  renderWidth,
  sourceStart,
  sourceEnd,
  sourceDuration,
  trimStart,
  speed,
  sourceOffsetAt,
  isReversed = false,
  fps,
  isVisible,
  visibleStartRatio = 0,
  visibleEndRatio = 1,
  pixelsPerSecond,
  liveTimelineZoom = false,
}: ClipWaveformProps) {
  void fps
  const containerRef = useRef<HTMLDivElement>(null)
  const pixelsPerSecondRef = useRef(pixelsPerSecond)
  const amplitudesBufferRef = useRef<Float32Array>(new Float32Array(0))
  const [height, setHeight] = useState(0)
  const viewportWidth = useTimelineViewportStore((state) => state.viewportWidth)
  const conformStartedRef = useRef(false)
  const { blobUrl, setBlobUrl, hasStartedLoadingRef, blobUrlVersion } = useMediaBlobUrl(mediaId)

  useLayoutEffect(() => {
    return observeParentElementHeight(containerRef.current, setHeight)
  }, [])

  const [audioCodecSupported, setAudioCodecSupported] = useState(true)
  const visibleClipWidth = clipWidth
  const settledRenderClipWidth = Math.max(visibleClipWidth, renderWidth ?? visibleClipWidth)
  const maxWaveformWindowWidth =
    viewportWidth > 0 ? viewportWidth + CLIP_VISIBILITY_PREFETCH_MARGIN_PX * 2 : undefined
  const settledRenderWindow = useMemo(
    () =>
      computeWaveformRenderWindow({
        renderWidth: settledRenderClipWidth,
        visibleWidth: visibleClipWidth,
        visibleStartRatio,
        visibleEndRatio,
        maxWindowWidth: maxWaveformWindowWidth,
      }),
    [
      maxWaveformWindowWidth,
      settledRenderClipWidth,
      visibleClipWidth,
      visibleEndRatio,
      visibleStartRatio,
    ],
  )
  const renderPixelsPerSecond = pixelsPerSecond
  pixelsPerSecondRef.current = renderPixelsPerSecond
  const clipTimelineDuration = visibleClipWidth / Math.max(1, pixelsPerSecond)
  const visibleSourceWindow = useMemo(() => {
    const effectiveStart = Math.max(0, sourceStart + trimStart)
    const effectiveEnd = Math.min(
      sourceDuration,
      Math.max(
        effectiveStart,
        sourceEnd ?? effectiveStart + (visibleClipWidth / Math.max(1, pixelsPerSecond)) * speed,
      ),
    )
    const visibleStartX = visibleClipWidth * Math.max(0, Math.min(1, visibleStartRatio))
    const visibleEndX = visibleClipWidth * Math.max(0, Math.min(1, visibleEndRatio))
    const sourceAt = (x: number) =>
      drawnSourceSeconds({
        clipSeconds: x / Math.max(1, pixelsPerSecond),
        effectiveStart,
        effectiveEnd,
        speed,
        isReversed,
        sourceOffsetAt,
      })
    const sourceA = sourceAt(visibleStartX)
    const sourceB = sourceAt(visibleEndX)
    const padSeconds = Math.max(
      2,
      ((visibleEndX - visibleStartX) / Math.max(1, pixelsPerSecond)) * 0.25,
    )

    return {
      start: Math.max(0, Math.min(sourceA, sourceB) - padSeconds),
      end: Math.min(sourceDuration, Math.max(sourceA, sourceB) + padSeconds),
    }
  }, [
    sourceStart,
    trimStart,
    sourceDuration,
    sourceEnd,
    visibleClipWidth,
    pixelsPerSecond,
    speed,
    sourceOffsetAt,
    visibleStartRatio,
    visibleEndRatio,
    isReversed,
  ])

  useEffect(() => {
    conformStartedRef.current = false
  }, [mediaId])

  useEffect(() => {
    if (hasStartedLoadingRef.current) {
      return
    }

    if (!isVisible || !mediaId) {
      return
    }

    hasStartedLoadingRef.current = true
    let mounted = true

    const loadBlobUrl = async () => {
      try {
        const { mediaLibraryService } = await importMediaLibraryService()
        const media = await mediaLibraryService.getMedia(mediaId)
        if (!mounted) return

        const isAudioMedia = media?.mimeType.startsWith('audio/') ?? false
        if (media && !isAudioMedia && media.audioCodec == null) {
          setAudioCodecSupported(false)
          return
        }

        const previewAudioCodec = isAudioMedia ? media?.codec : (media?.audioCodec ?? media?.codec)
        const requiresCustomDecode = needsCustomAudioDecoder(previewAudioCodec)
        const codecSupported = media
          ? media.audioCodecSupported !== false || requiresCustomDecode
          : true
        setAudioCodecSupported(codecSupported)

        if (!codecSupported) {
          return
        }

        const url = await resolveMediaUrl(mediaId)
        if (mounted && url) {
          setBlobUrl(url)
          if (requiresCustomDecode && !conformStartedRef.current) {
            conformStartedRef.current = true
            const startupWarmup = startPreviewAudioStartupWarm(mediaId, url).catch((error) => {
              logger.warn('Failed to warm preview startup audio from waveform load:', error)
            })
            void startupWarmup.finally(() => {
              void startPreviewAudioConform(mediaId, url).catch((error) => {
                logger.warn('Failed to start preview audio conform from waveform load:', error)
              })
            })
          }
        }
      } catch (error) {
        logger.error('Failed to load media blob URL:', error)
      }
    }

    loadBlobUrl()

    return () => {
      mounted = false
    }
  }, [mediaId, isVisible, blobUrlVersion, hasStartedLoadingRef, setBlobUrl])

  const { peaks, duration, sampleRate, stereo, maxPeak, loadedSamples, isLoading, error } =
    useWaveform({
      mediaId,
      blobUrl,
      isVisible,
      enabled: audioCodecSupported,
      deferDurationSec: sourceDuration,
      pixelsPerSecond,
      visibleSourceStartSec: visibleSourceWindow.start,
      visibleSourceEndSec: visibleSourceWindow.end,
    })
  const normalizationPeak = maxPeak > 0 ? maxPeak : 1
  const peakSampleCount = useMemo(
    () => (peaks ? (stereo ? Math.floor(peaks.length / 2) : peaks.length) : 0),
    [peaks, stereo],
  )
  const { visibleStartPx, visibleEndPx } = settledRenderWindow

  const renderWindow = useCallback(
    (ctx: CanvasRenderingContext2D, windowOffset: number, windowWidth: number) => {
      if (!peaks || peakSampleCount === 0 || duration === 0) {
        return
      }

      const effectiveStart = sourceStart + trimStart
      const currentPps = Math.max(
        1,
        liveTimelineZoom ? useZoomStore.getState().pixelsPerSecond : pixelsPerSecondRef.current,
      )
      const effectiveEnd = Math.min(
        sourceDuration,
        Math.max(effectiveStart, sourceEnd ?? effectiveStart + clipTimelineDuration * speed),
      )
      const centerY = height / 2
      const maxWaveHeight = Math.max(1, height / 2 - WAVEFORM_VERTICAL_PADDING_PX)
      const amplitudeCount = windowWidth + 1
      if (amplitudesBufferRef.current.length < amplitudeCount) {
        amplitudesBufferRef.current = new Float32Array(amplitudeCount)
      }
      const amplitudes = amplitudesBufferRef.current
      amplitudes.fill(0, 0, amplitudeCount)

      ctx.beginPath()
      ctx.moveTo(0, centerY)

      for (let x = 0; x < amplitudeCount; x++) {
        const timelinePosition = (windowOffset + x) / currentPps
        const mapping = { effectiveStart, effectiveEnd, speed, isReversed, sourceOffsetAt }
        const sourceTime = drawnSourceSeconds({ ...mapping, clipSeconds: timelinePosition })

        if (sourceTime < 0 || sourceTime > sourceDuration || sampleRate <= 0) {
          continue
        }

        const peakIndex = Math.min(peakSampleCount - 1, Math.floor(sourceTime * sampleRate))
        if (peakIndex < 0 || peakIndex >= peakSampleCount) {
          continue
        }

        const nextSourceTime = drawnSourceSeconds({
          ...mapping,
          clipSeconds: timelinePosition + 1 / currentPps,
        })
        const pointWindowSeconds = Math.max(
          1 / sampleRate,
          Math.abs(nextSourceTime - sourceTime) * 0.5,
        )
        const samplesPerPoint = Math.max(1, Math.ceil(pointWindowSeconds * sampleRate))
        const halfWindow = Math.floor(samplesPerPoint / 2)
        const windowStart = Math.max(0, peakIndex - halfWindow)
        const windowEnd = Math.min(peakSampleCount, peakIndex + halfWindow + 1)

        let windowPeak = 0
        let windowSum = 0
        let sampleCount = 0
        for (let i = windowStart; i < windowEnd; i++) {
          const value = stereo
            ? Math.max(peaks[i * 2] ?? 0, peaks[i * 2 + 1] ?? 0)
            : (peaks[i] ?? 0)
          if (value > windowPeak) {
            windowPeak = value
          }
          windowSum += value
          sampleCount++
        }

        if (sampleCount === 0) {
          continue
        }

        amplitudes[x] =
          computeWaveformAmplitude(windowPeak, windowSum, sampleCount, normalizationPeak) *
          maxWaveHeight
      }

      for (let x = 0; x < amplitudeCount; x++) {
        ctx.lineTo(x, centerY - amplitudes[x]!)
      }
      for (let x = amplitudeCount - 1; x >= 0; x--) {
        ctx.lineTo(x, centerY + amplitudes[x]!)
      }
      ctx.closePath()

      const ink = getComputedStyle(document.documentElement).getPropertyValue('--waveform').trim()
      ctx.fillStyle = `color-mix(in srgb, ${ink} 65%, transparent)`
      ctx.fill()

      ctx.strokeStyle = ink
      ctx.lineWidth = 0.75
      ctx.stroke()
    },
    [
      peaks,
      peakSampleCount,
      duration,
      sampleRate,
      sourceStart,
      sourceEnd,
      trimStart,
      speed,
      sourceOffsetAt,
      isReversed,
      sourceDuration,
      height,
      normalizationPeak,
      stereo,
      liveTimelineZoom,
      clipTimelineDuration,
    ],
  )

  const themeKey = useUiThemeStore((s) => `${s.presetId}:${s.customBackground ?? ''}:${s.customAccent ?? ''}`)
  const renderVersion = `${loadedSamples}:${height}:e${Math.round(
    renderPixelsPerSecond * 1000,
  )}:w${Math.round(settledRenderClipWidth)}:${themeKey}`

  if (!audioCodecSupported || !!error) {
    return (
      <div ref={containerRef} className="absolute inset-0 flex items-center">
        {/* Flat line to indicate no waveform available */}
        <div className="w-full h-[1px] bg-foreground/20" style={{ marginTop: 0 }} />
      </div>
    )
  }

  if (!peaks || peaks.length === 0 || height === 0) {
    if (!isLoading && height > 0) {
      return (
        <div ref={containerRef} className="absolute inset-0 flex items-center">
          <div className="w-full h-[1px] bg-foreground/20" style={{ marginTop: 0 }} />
        </div>
      )
    }
    return (
      <div ref={containerRef} className="absolute inset-0">
        <WaveformSkeleton clipWidth={clipWidth} height={height || 24} />
      </div>
    )
  }

  return (
    <div ref={containerRef} className="absolute inset-0">
      <VisibleWaveformCanvas
        width={settledRenderClipWidth}
        height={height}
        contentVersion={loadedSamples}
        liveTimelineViewport={liveTimelineZoom}
        liveViewportOverscanPx={CLIP_VISIBILITY_PREFETCH_MARGIN_PX}
        renderWindow={renderWindow}
        version={renderVersion}
        visibleStartPx={visibleStartPx}
        visibleEndPx={visibleEndPx}
        viewportVersion={`${viewportWidth}:${visibleStartRatio.toFixed(4)}:${visibleEndRatio.toFixed(4)}`}
      />
    </div>
  )
})
