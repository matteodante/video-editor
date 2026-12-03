import { useCallback, useEffect, useRef, useState, type MutableRefObject } from 'react'
import { blobUrlManager, useBlobUrlVersion } from '@/_legacy/infrastructure/browser/blob-url-manager'

interface UseMediaBlobUrlResult {
  blobUrl: string | null
  setBlobUrl: (nextUrl: string | null) => void
  hasStartedLoadingRef: MutableRefObject<boolean>
  blobUrlVersion: number
}

export function useMediaBlobUrl(mediaId: string): UseMediaBlobUrlResult {
  const initialBlobUrl = blobUrlManager.get(mediaId)
  const [blobUrlState, setBlobUrlState] = useState<string | null>(initialBlobUrl)
  const hasStartedLoadingRef = useRef(false)
  const lastMediaIdRef = useRef<string | null>(null)
  const lastBlobUrlRef = useRef<string | null>(initialBlobUrl)
  const blobUrlVersion = useBlobUrlVersion()

  const setBlobUrl = useCallback((nextUrl: string | null) => {
    lastBlobUrlRef.current = nextUrl
    setBlobUrlState(nextUrl)
  }, [])

  useEffect(() => {
    if (lastMediaIdRef.current !== null && lastMediaIdRef.current !== mediaId) {
      hasStartedLoadingRef.current = false
      const nextUrl = blobUrlManager.get(mediaId)
      lastBlobUrlRef.current = nextUrl
      setBlobUrlState(nextUrl)
    }
    lastMediaIdRef.current = mediaId
  }, [mediaId])

  useEffect(() => {
    const cached = blobUrlManager.get(mediaId)
    if (cached !== lastBlobUrlRef.current) {
      lastBlobUrlRef.current = cached
      setBlobUrlState(cached)
    }
    if (cached === null) {
      hasStartedLoadingRef.current = false
    }
  }, [mediaId, blobUrlVersion])

  return {
    blobUrl: blobUrlState,
    setBlobUrl,
    hasStartedLoadingRef,
    blobUrlVersion,
  }
}
