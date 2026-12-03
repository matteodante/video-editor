import { useState, useEffect, useRef, useCallback, useMemo, useEffectEvent } from 'react'
import { gifFrameCache, type CachedGifFrames } from '../services/gif-frame-cache'

interface UseGifFramesOptions {
  mediaId: string
  blobUrl: string | null
  isVisible: boolean
  enabled?: boolean
  format?: 'gif' | 'webp'
}

interface UseGifFramesResult {
  frames: ImageBitmap[] | null
  durations: number[] | null
  totalDuration: number | null
  isLoading: boolean
  isComplete: boolean
  progress: number
  error: string | null
  getFrameAtTime: (timeMs: number) => ImageBitmap | null
}

export function useGifFrames({
  mediaId,
  blobUrl,
  isVisible,
  enabled = true,
  format = 'gif',
}: UseGifFramesOptions): UseGifFramesResult {
  const [gifData, setGifData] = useState<CachedGifFrames | null>(null)
  const [isLoading, setIsLoading] = useState(false)
  const [progress, setProgress] = useState(0)
  const [error, setError] = useState<string | null>(null)

  const isExtractingRef = useRef(false)

  const onProgress = useEffectEvent((p: number) => {
    setProgress(p)
  })

  useEffect(() => {
    if (!enabled || !blobUrl) {
      return
    }

    const unsubscribe = gifFrameCache.subscribe(mediaId, (updated) => {
      setGifData(updated)
      if (updated.isComplete) {
        setIsLoading(false)
        setProgress(100)
      }
    })

    return unsubscribe
  }, [mediaId, enabled, blobUrl])

  useEffect(() => {
    if (!enabled || !blobUrl) {
      return
    }

    if (!isVisible && !isExtractingRef.current) {
      return
    }

    if (gifData?.isComplete) {
      return
    }

    isExtractingRef.current = true
    setIsLoading(true)
    setProgress(0)
    setError(null)

    const framePromise =
      format === 'webp'
        ? gifFrameCache.getWebpFrames(mediaId, blobUrl, onProgress)
        : gifFrameCache.getGifFrames(mediaId, blobUrl, onProgress)

    framePromise
      .then((result) => {
        setGifData(result)
        setIsLoading(false)
        setProgress(100)
      })
      .catch((err) => {
        if (err.message !== 'Aborted') {
          setError(err.message || 'Failed to extract GIF frames')
        }
        setIsLoading(false)
      })
      .finally(() => {
        isExtractingRef.current = false
      })

  }, [mediaId, blobUrl, isVisible, enabled, format, gifData?.isComplete])

  const getFrameAtTime = useCallback(
    (timeMs: number): ImageBitmap | null => {
      if (!gifData || !gifData.frames || gifData.frames.length === 0) {
        return null
      }
      try {
        return gifFrameCache.getFrameAtTime(gifData, timeMs).frame
      } catch {
        return null
      }
    },
    [gifData],
  )

  return useMemo(
    () => ({
      frames: gifData?.frames ?? null,
      durations: gifData?.durations ?? null,
      totalDuration: gifData?.totalDuration ?? null,
      isLoading,
      isComplete: gifData?.isComplete ?? false,
      progress,
      error,
      getFrameAtTime,
    }),
    [gifData, isLoading, progress, error, getFrameAtTime],
  )
}
