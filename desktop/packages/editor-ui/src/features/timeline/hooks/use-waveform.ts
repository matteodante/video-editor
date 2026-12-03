import { useState, useEffect, useRef, useEffectEvent } from 'react'
import {
  waveformCache,
  type CachedWaveform,
  type CachedWaveformLevel,
} from '../services/waveform-cache'
import { chooseDisplayLevelForZoom } from '../services/waveform-opfs-storage'
import { getPreviewStartupDelayMs, schedulePreviewWork } from './preview-work-budget'
import { createLogger } from '@/shared/logging/logger'

const logger = createLogger('useWaveform')
const RANGE_FIRST_MIN_DURATION_SEC = 5 * 60

interface UseWaveformOptions {
  mediaId: string
  blobUrl: string | null
  isVisible: boolean
  enabled?: boolean
  deferDurationSec?: number
  pixelsPerSecond?: number
  visibleSourceStartSec?: number
  visibleSourceEndSec?: number
}

interface UseWaveformResult {
  peaks: Float32Array | null
  duration: number
  sampleRate: number
  channels: number
  stereo: boolean
  maxPeak: number
  loadedSamples: number
  isLoading: boolean
  progress: number
  error: string | null
}

export function useWaveform({
  mediaId,
  blobUrl,
  isVisible,
  enabled = true,
  deferDurationSec = 0,
  pixelsPerSecond,
  visibleSourceStartSec,
  visibleSourceEndSec,
}: UseWaveformOptions): UseWaveformResult {
  const useLevels = pixelsPerSecond !== undefined
  const levelIndex = chooseDisplayLevelForZoom(pixelsPerSecond ?? 0)

  const [displayLevel, setDisplayLevel] = useState<CachedWaveformLevel | null>(() =>
    useLevels && enabled ? waveformCache.getDisplayLevelSync(mediaId, levelIndex) : null,
  )
  const [levelProbed, setLevelProbed] = useState<boolean>(
    () =>
      !useLevels || (enabled && waveformCache.getDisplayLevelSync(mediaId, levelIndex) !== null),
  )

  const [waveform, setWaveform] = useState<CachedWaveform | null>(() => {
    return waveformCache.getFromMemoryCacheSync(mediaId)
  })
  const [isLoading, setIsLoading] = useState(false)
  const [progress, setProgress] = useState(() => {
    const cached = waveformCache.getFromMemoryCacheSync(mediaId)
    return cached?.isComplete ? 100 : 0
  })
  const [error, setError] = useState<string | null>(null)

  const isGeneratingRef = useRef(false)
  const hasPendingStartRef = useRef(false)
  const rangeRequestKeyRef = useRef<string | null>(null)
  const lastMediaIdRef = useRef<string>(mediaId)
  const pixelsPerSecondRef = useRef(pixelsPerSecond ?? 0)
  pixelsPerSecondRef.current = pixelsPerSecond ?? 0

  useEffect(() => {
    if (lastMediaIdRef.current !== mediaId) {
      lastMediaIdRef.current = mediaId
      isGeneratingRef.current = false
      hasPendingStartRef.current = false
      rangeRequestKeyRef.current = null
      setWaveform(waveformCache.getFromMemoryCacheSync(mediaId))
      setIsLoading(false)
      setProgress(waveformCache.getFromMemoryCacheSync(mediaId)?.isComplete ? 100 : 0)
      setError(null)
      const seededLevel =
        useLevels && enabled ? waveformCache.getDisplayLevelSync(mediaId, levelIndex) : null
      setDisplayLevel(seededLevel)
      setLevelProbed(!useLevels || seededLevel !== null)
    }
  }, [mediaId, useLevels, enabled, levelIndex])

  useEffect(() => {
    if (!useLevels || !enabled || !isVisible) {
      return
    }

    const sync = waveformCache.getDisplayLevelSync(mediaId, levelIndex)
    if (sync) {
      setDisplayLevel(sync)
      setLevelProbed(true)
      return
    }

    let cancelled = false
    const requestMediaId = mediaId
    waveformCache
      .getDisplayLevel(mediaId, levelIndex)
      .then((level) => {
        if (cancelled || lastMediaIdRef.current !== requestMediaId) return
        setDisplayLevel(level)
        setLevelProbed(true)
      })
      .catch((err) => {
        if (cancelled || lastMediaIdRef.current !== requestMediaId) return
        logger.warn(`Failed to load waveform display level for ${mediaId}`, err)
        setLevelProbed(true)
      })

    return () => {
      cancelled = true
    }
  }, [mediaId, levelIndex, isVisible, enabled, useLevels])

  const onProgress = useEffectEvent((nextProgress: number) => {
    setProgress(nextProgress)
  })

  useEffect(() => {
    if (!enabled) {
      return
    }

    const unsubscribeUpdate = waveformCache.subscribe(mediaId, (updated) => {
      setWaveform(updated)
      if (updated.isComplete) {
        setIsLoading(false)
        setProgress(100)
      }
    })
    const unsubscribeClear = waveformCache.subscribeClear(mediaId, () => {
      isGeneratingRef.current = false
      hasPendingStartRef.current = false
      rangeRequestKeyRef.current = null
      setDisplayLevel(null)
      setLevelProbed(!useLevels)
      setWaveform(null)
      setIsLoading(false)
      setProgress(0)
      setError(null)
    })

    return () => {
      unsubscribeUpdate()
      unsubscribeClear()
    }
  }, [mediaId, enabled, useLevels])

  useEffect(() => {
    if (!enabled || !isVisible) {
      isGeneratingRef.current = false
      hasPendingStartRef.current = false
      setIsLoading(false)
      return
    }
    return waveformCache.acquireConsumer(mediaId)
  }, [mediaId, enabled, isVisible])

  const needsFullRes = !useLevels || (levelProbed && !displayLevel)
  const hasWaveform = waveform !== null
  const isWaveformComplete = Boolean(waveform?.isComplete)
  const canUseVisibleRange =
    useLevels &&
    enabled &&
    isVisible &&
    !!blobUrl &&
    needsFullRes &&
    deferDurationSec >= RANGE_FIRST_MIN_DURATION_SEC &&
    typeof visibleSourceStartSec === 'number' &&
    typeof visibleSourceEndSec === 'number' &&
    Number.isFinite(visibleSourceStartSec) &&
    Number.isFinite(visibleSourceEndSec) &&
    visibleSourceEndSec > visibleSourceStartSec

  const requestStart = canUseVisibleRange ? Math.max(0, visibleSourceStartSec as number) : 0
  const requestEnd = canUseVisibleRange
    ? Math.max(requestStart + 0.25, visibleSourceEndSec as number)
    : 0
  const rangeRequestKey = canUseVisibleRange
    ? `${mediaId}:${levelIndex}:${Math.floor(requestStart * 10)}:${Math.ceil(requestEnd * 10)}`
    : null

  useEffect(() => {
    if (!canUseVisibleRange || !blobUrl || !rangeRequestKey) {
      return
    }

    if (isWaveformComplete) {
      return
    }

    if (rangeRequestKeyRef.current === rangeRequestKey && hasWaveform) {
      return
    }

    rangeRequestKeyRef.current = rangeRequestKey
    setIsLoading(true)
    setError(null)

    let cancelled = false
    const requestMediaId = mediaId
    const cancelScheduledStart = schedulePreviewWork(
      () => {
        waveformCache
          .prepareVisibleWaveformRange(
            mediaId,
            blobUrl,
            requestStart,
            requestEnd,
            pixelsPerSecondRef.current,
            onProgress,
          )
          .then((result) => {
            if (cancelled || lastMediaIdRef.current !== requestMediaId) {
              return
            }
            if (!result) {
              setIsLoading(false)
              return
            }
            setWaveform(result)
            setIsLoading(false)
            setProgress(100)
          })
          .catch((err) => {
            if (cancelled || lastMediaIdRef.current !== requestMediaId) {
              return
            }
            logger.warn(`Visible waveform range failed for ${mediaId}`, err)
            setError(err.message || 'Failed to generate waveform range')
            setIsLoading(false)
          })
      },
      {
        delayMs: getPreviewStartupDelayMs(deferDurationSec),
      },
    )

    return () => {
      cancelled = true
      cancelScheduledStart()
    }
  }, [
    mediaId,
    blobUrl,
    canUseVisibleRange,
    rangeRequestKey,
    requestStart,
    requestEnd,
    deferDurationSec,
    hasWaveform,
    isWaveformComplete,
  ])

  useEffect(() => {
    if (!enabled || !needsFullRes) {
      return
    }

    if (canUseVisibleRange) {
      return
    }

    if (isGeneratingRef.current || hasPendingStartRef.current) {
      return
    }

    if (!isVisible) {
      return
    }

    if (isWaveformComplete) {
      return
    }

    hasPendingStartRef.current = true
    setIsLoading(true)
    setError(null)

    let cancelled = false
    const requestMediaId = mediaId
    const cancelScheduledStart = schedulePreviewWork(
      () => {
        if (cancelled || lastMediaIdRef.current !== requestMediaId) {
          hasPendingStartRef.current = false
          return
        }

        hasPendingStartRef.current = false
        isGeneratingRef.current = true

        waveformCache
          .getCachedWaveform(mediaId)
          .then((result) => {
            if (cancelled || lastMediaIdRef.current !== requestMediaId) {
              return null
            }
            if (result?.isComplete) {
              setWaveform(result)
              setIsLoading(false)
              setProgress(100)
              return null
            }
            if (result) {
              setWaveform(result)
            }
            if (!blobUrl) {
              setIsLoading(false)
              setProgress(0)
              return null
            }

            setProgress(0)
            return waveformCache.getWaveform(mediaId, blobUrl, onProgress)
          })
          .then((result) => {
            if (!result || cancelled || lastMediaIdRef.current !== requestMediaId) {
              return
            }
            setWaveform(result)
            setIsLoading(false)
            setProgress(100)
          })
          .catch((err) => {
            if (cancelled || lastMediaIdRef.current !== requestMediaId) {
              return
            }
            if (err.message !== 'Aborted') {
              logger.warn(`Waveform generation failed for ${mediaId}`, err)
              setError(err.message || 'Failed to generate waveform')
            }
            setIsLoading(false)
          })
          .finally(() => {
            if (lastMediaIdRef.current === requestMediaId) {
              isGeneratingRef.current = false
              hasPendingStartRef.current = false
            }
          })
      },
      {
        delayMs: getPreviewStartupDelayMs(deferDurationSec),
      },
    )

    return () => {
      cancelled = true
      if (!isGeneratingRef.current) {
        hasPendingStartRef.current = false
      }
      cancelScheduledStart()
    }
  }, [
    mediaId,
    blobUrl,
    isVisible,
    enabled,
    isWaveformComplete,
    deferDurationSec,
    needsFullRes,
    canUseVisibleRange,
  ])

  if (displayLevel) {
    return {
      peaks: displayLevel.peaks,
      duration: displayLevel.duration,
      sampleRate: displayLevel.sampleRate,
      channels: displayLevel.channels,
      stereo: displayLevel.stereo,
      maxPeak: displayLevel.maxPeak,
      loadedSamples: displayLevel.loadedSamples,
      isLoading: false,
      progress: 100,
      error: null,
    }
  }

  const loadingUntilResolved = useLevels && !levelProbed && isVisible && enabled && !waveform
  return {
    peaks: waveform?.peaks ?? null,
    duration: waveform?.duration || 0,
    sampleRate: waveform?.sampleRate || 100,
    channels: waveform?.channels || 1,
    stereo: waveform?.stereo ?? false,
    maxPeak: waveform?.maxPeak ?? 1,
    loadedSamples: waveform?.loadedSamples ?? 0,
    isLoading: isLoading || loadingUntilResolved,
    progress,
    error,
  }
}
