import { useEffect, useRef, useState } from 'react'
import { getCaptionThumbnailBlob } from '../deps/storage'
import { requestLazyCaptionThumbnail } from '../utils/lazy-thumb'

const blobUrlCache = new Map<string, string>()
const pendingLoads = new Map<string, Promise<string | null>>()
const versionByKey = new Map<string, number>()

function bumpVersion(key: string): number {
  const next = (versionByKey.get(key) ?? 0) + 1
  versionByKey.set(key, next)
  return next
}

export function invalidateMediaCaptionThumbBlobs(
  mediaId: string,
  thumbRelPaths: readonly (string | undefined)[] = [],
): void {
  const prefix = `media/${mediaId}/cache/ai/captions-thumbs/`
  const explicitKeys = new Set(
    thumbRelPaths.filter((path): path is string => typeof path === 'string' && path.length > 0),
  )
  for (const [key, url] of blobUrlCache) {
    if (key.startsWith(prefix) || explicitKeys.has(key)) {
      URL.revokeObjectURL(url)
      blobUrlCache.delete(key)
      bumpVersion(key)
    }
  }
  for (const key of pendingLoads.keys()) {
    if (key.startsWith(prefix) || explicitKeys.has(key)) {
      pendingLoads.delete(key)
      bumpVersion(key)
    }
  }
}

async function loadBlobUrl(relPath: string): Promise<string | null> {
  const cached = blobUrlCache.get(relPath)
  if (cached) return cached
  const pending = pendingLoads.get(relPath)
  if (pending) return pending

  const startVersion = versionByKey.get(relPath) ?? 0
  const promise = (async () => {
    const blob = await getCaptionThumbnailBlob(relPath)
    if (!blob) return null
    if ((versionByKey.get(relPath) ?? 0) !== startVersion) return null
    const url = URL.createObjectURL(blob)
    if ((versionByKey.get(relPath) ?? 0) !== startVersion) {
      URL.revokeObjectURL(url)
      return null
    }
    blobUrlCache.set(relPath, url)
    return url
  })()
  pendingLoads.set(relPath, promise)
  try {
    return await promise
  } finally {
    pendingLoads.delete(relPath)
  }
}

interface LazyRequest {
  mediaId: string
  captionIndex: number
  timeSec: number
}

export function useCaptionThumbnail(
  thumbRelPath: string | undefined,
  lazy?: LazyRequest,
): string | null {
  const [url, setUrl] = useState<string | null>(() =>
    thumbRelPath ? (blobUrlCache.get(thumbRelPath) ?? null) : null,
  )
  const latestPath = useRef(thumbRelPath)
  latestPath.current = thumbRelPath

  useEffect(() => {
    if (thumbRelPath) {
      const cached = blobUrlCache.get(thumbRelPath)
      if (cached) {
        setUrl(cached)
        return
      }
      setUrl(null)
      void loadBlobUrl(thumbRelPath).then((loaded) => {
        if (latestPath.current === thumbRelPath) {
          setUrl(loaded)
        }
      })
      return
    }

    setUrl(null)
    if (!lazy) return
    let cancelled = false
    void requestLazyCaptionThumbnail(lazy.mediaId, lazy.captionIndex, lazy.timeSec).then(
      (relPath) => {
        if (cancelled || !relPath) return
        void loadBlobUrl(relPath).then((loaded) => {
          if (!cancelled && latestPath.current === undefined) {
            setUrl(loaded)
          }
        })
      },
    )
    return () => {
      cancelled = true
    }
  }, [thumbRelPath, lazy])

  return url
}
