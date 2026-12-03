import { useState, useEffect, useRef, useEffectEvent, useMemo } from 'react'
import { filmstripCache, type Filmstrip, type FilmstripFrame } from '../services/filmstrip-cache'
import {
  getPreviewStartupDelayMs,
  PREVIEW_IMMEDIATE_IDLE_TIMEOUT_MS,
  schedulePreviewWork,
} from './preview-work-budget'

export type { FilmstripFrame }

interface UseFilmstripOptions {
  mediaId: string
  blobUrl: string | null
  duration: number
  isVisible: boolean
  enabled?: boolean
  priorityWindow?: { startTime: number; endTime: number } | null
  targetFrameCount?: number
  targetFrameIndices?: number[]
}

interface UseFilmstripResult {
  frames: FilmstripFrame[] | null
  isLoading: boolean
  isComplete: boolean
  progress: number
  error: string | null
}

export function useFilmstrip({
  mediaId,
  blobUrl,
  duration,
  isVisible,
  enabled = true,
  priorityWindow = null,
  targetFrameCount,
  targetFrameIndices,
}: UseFilmstripOptions): UseFilmstripResult {
  const [filmstrip, setFilmstrip] = useState<Filmstrip | null>(() => {
    return filmstripCache.getFromCacheSync(mediaId)
  })
  const [isLoading, setIsLoading] = useState(false)
  const [progress, setProgress] = useState(() => {
    const cached = filmstripCache.getFromCacheSync(mediaId)
    return cached?.isComplete ? 100 : (cached?.progress ?? 0)
  })
  const [error, setError] = useState<string | null>(null)

  const isGeneratingRef = useRef(false)
  const hasPendingStartRef = useRef(false)
  const lastMediaIdRef = useRef<string>(mediaId)

  useEffect(() => {
    if (lastMediaIdRef.current !== mediaId) {
      lastMediaIdRef.current = mediaId
      isGeneratingRef.current = false
      hasPendingStartRef.current = false
      const cached = filmstripCache.getFromCacheSync(mediaId)
      setFilmstrip(cached)
      setIsLoading(false)
      setProgress(cached?.isComplete ? 100 : (cached?.progress ?? 0))
      setError(null)
    }
  }, [mediaId])

  const onProgress = useEffectEvent((nextProgress: number) => {
    setProgress(nextProgress)
  })

  useEffect(() => {
    if (!enabled || !isVisible || !blobUrl || !duration || duration <= 0) {
      return
    }
    return filmstripCache.acquireConsumer(mediaId)
  }, [mediaId, enabled, isVisible, blobUrl, duration])

  const priorityRange = useMemo(() => {
    if (!priorityWindow) return null

    const startIndex = Math.max(0, Math.floor(priorityWindow.startTime))
    const endIndex = Math.max(startIndex + 1, Math.ceil(priorityWindow.endTime))
    return { startIndex, endIndex }
  }, [priorityWindow])

  const normalizedTargetFrameCount = useMemo(() => {
    if (
      typeof targetFrameCount !== 'number' ||
      !Number.isFinite(targetFrameCount) ||
      targetFrameCount <= 0
    ) {
      return undefined
    }
    return Math.max(1, Math.ceil(targetFrameCount))
  }, [targetFrameCount])

  const normalizedTargetFrameIndices = useMemo(() => {
    if (!Array.isArray(targetFrameIndices) || targetFrameIndices.length === 0) {
      return undefined
    }

    const indices = new Set<number>()
    for (const index of targetFrameIndices) {
      if (typeof index !== 'number' || !Number.isFinite(index)) {
        continue
      }
      indices.add(Math.max(0, Math.round(index)))
    }

    const normalized = Array.from(indices).sort((a, b) => a - b)
    return normalized.length > 0 ? normalized : undefined
  }, [targetFrameIndices])

  useEffect(() => {
    if (!enabled || !duration || duration <= 0) {
      return
    }

    const unsubscribe = filmstripCache.subscribe(mediaId, (updated) => {
      setFilmstrip(updated)
      setProgress(updated.progress)
      setIsLoading(updated.isExtracting)
    })

    return unsubscribe
  }, [mediaId, enabled, duration])

  const hasInMemoryFrames = (filmstrip?.frames?.length ?? 0) > 0
  useEffect(() => {
    if (!enabled || !duration || duration <= 0) return
    if (filmstrip?.isComplete) return
    if (hasInMemoryFrames) return

    void filmstripCache.loadFromDisk(mediaId, duration).catch(() => {
      // Swallow: extraction path below is the fallback once blobUrl arrives.
    })
  }, [mediaId, enabled, duration, filmstrip?.isComplete, hasInMemoryFrames])

  useEffect(() => {
    if (enabled && blobUrl && duration > 0 && isVisible) {
      return
    }

    isGeneratingRef.current = false
    hasPendingStartRef.current = false
    setIsLoading(false)
  }, [mediaId, enabled, blobUrl, duration, isVisible])

  useEffect(() => {
    if (!enabled || !blobUrl || !duration || duration <= 0) {
      return
    }

    if (!isVisible && !isGeneratingRef.current && !hasPendingStartRef.current) {
      return
    }

    const needsPriorityRefinement = filmstripCache.needsPriorityRefinement(
      mediaId,
      duration,
      priorityRange,
      normalizedTargetFrameCount,
      normalizedTargetFrameIndices,
    )

    if (filmstrip?.isComplete && !needsPriorityRefinement) {
      return
    }

    if (isGeneratingRef.current || hasPendingStartRef.current) {
      return
    }

    hasPendingStartRef.current = true
    setIsLoading(true)
    setError(null)

    let cancelled = false
    const requestMediaId = mediaId
    const shouldStartImmediately = !filmstrip?.frames?.length
    const cancelScheduledStart = schedulePreviewWork(
      () => {
        if (cancelled || lastMediaIdRef.current !== requestMediaId) {
          hasPendingStartRef.current = false
          return
        }

        hasPendingStartRef.current = false
        isGeneratingRef.current = true

        filmstripCache
          .getFilmstrip(mediaId, blobUrl, duration, onProgress, priorityRange ?? undefined, {
            targetFrameCount: normalizedTargetFrameCount,
            targetFrameIndices: normalizedTargetFrameIndices,
          })
          .then((result) => {
            if (cancelled || lastMediaIdRef.current !== requestMediaId) {
              return
            }
            setFilmstrip(result)
            setProgress(result.progress)
            setIsLoading(result.isExtracting)
          })
          .catch((err) => {
            if (cancelled || lastMediaIdRef.current !== requestMediaId) {
              return
            }
            if (err.message !== 'Aborted') {
              setError(err.message || 'Failed to generate filmstrip')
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
        delayMs: shouldStartImmediately ? 0 : getPreviewStartupDelayMs(duration),
        idleTimeoutMs: shouldStartImmediately ? PREVIEW_IMMEDIATE_IDLE_TIMEOUT_MS : undefined,
        ignoreAudioStartupHold: true,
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
    duration,
    isVisible,
    enabled,
    filmstrip?.frames?.length,
    filmstrip?.isComplete,
    priorityRange,
    normalizedTargetFrameCount,
    normalizedTargetFrameIndices,
  ])

  return {
    frames: filmstrip?.frames || null,
    isLoading: isLoading || (filmstrip?.isExtracting ?? false),
    isComplete: filmstrip?.isComplete ?? false,
    progress,
    error,
  }
}
