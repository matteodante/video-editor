import { useCallback, useEffect, useMemo, useState } from 'react'
import { useShallow } from 'zustand/react/shallow'
import {
  importMediaLibraryService,
  resolveMediaUrl,
  useMediaLibraryStore,
} from '@/features/editor/deps/media-library'
import { useFilmstrip, type FilmstripFrame } from '@/features/editor/deps/timeline-hooks'
import { getWorkspaceRoot } from '@/infrastructure/storage/workspace-fs/root'
import { mediaSourceByFileName } from '@/infrastructure/storage/workspace-fs/paths'
import {
  clipFrameSourceKey,
  clipStartFrameRange,
  getExactClipStartFrameUrl,
  pickFallbackStartFrameIndex,
  resolveClipStartTileTimestamp,
} from './clip-start-frame-cache'
import type { MiniFilmTileClip } from './types'

export function useMediaPosterUrls(mediaIds: readonly string[]): Map<string, string> {
  const [posters, setPosters] = useState<Map<string, { marker: string; url: string }>>(() => new Map())

  const thumbnailIds = useMediaLibraryStore(
    useShallow((s) => {
      const out: Record<string, string | undefined> = {}
      for (const id of mediaIds) {
        out[id] = s.mediaById[id]?.thumbnailId
      }
      return out
    }),
  )

  const posterUrls = useMemo(() => {
    const urls = new Map<string, string>()
    for (const [id, marker] of Object.entries(thumbnailIds)) {
      const poster = posters.get(id)
      if (poster && poster.marker === marker) urls.set(id, poster.url)
    }
    return urls
  }, [thumbnailIds, posters])

  useEffect(() => {
    const missing = Object.entries(thumbnailIds).filter(
      (entry): entry is [string, string] => !!entry[1] && !posterUrls.has(entry[0]),
    )
    if (missing.length === 0) return

    let cancelled = false
    void importMediaLibraryService().then(async ({ mediaLibraryService }) => {
      if (cancelled) return
      const settled = await Promise.allSettled(
        missing.map(async ([id, marker]) => ({
          id, marker, url: await mediaLibraryService.getThumbnailBlobUrl(id, marker),
        })),
      )
      if (cancelled) return
      setPosters((prev) => {
        const next = new Map(prev)
        let changed = false
        for (const result of settled) {
          if (result.status !== 'fulfilled') continue
          const { id, marker, url } = result.value
          if (!url) continue
          next.set(id, { marker, url })
          changed = true
        }
        return changed ? next : prev
      })
    })

    return () => {
      cancelled = true
    }
  }, [thumbnailIds, posterUrls])

  return posterUrls
}

export function useClipStartFrameUrl(clip: MiniFilmTileClip, projectFps: number): string | null {
  const isVideo = clip.type === 'video' && Boolean(clip.mediaId)
  const mediaId = clip.mediaId ?? ''

  const mediaDuration = useMediaLibraryStore(
    useCallback((s) => s.mediaById[mediaId]?.duration ?? 0, [mediaId]),
  )
  const mediaFps = useMediaLibraryStore(
    useCallback((s) => s.mediaById[mediaId]?.fps ?? 0, [mediaId]),
  )
  const mediaFilePath = useMediaLibraryStore(
    useCallback((s) => {
      const m = s.mediaById[mediaId]
      if (!m) return null
      if (m.filePath) return m.filePath
      if (m.storageType === 'workspace' && m.fileName) {
        const root = getWorkspaceRoot()
        if (root) {
          const cleanRoot = root.replace(/[/\\]+$/, '')
          return `${cleanRoot}/${mediaSourceByFileName(mediaId, m.fileName).join('/')}`
        }
      }
      return null
    }, [mediaId]),
  )

  const revision = useMediaLibraryStore((s) => {
    const m = s.mediaById[mediaId]
    return JSON.stringify([m?.contentHash, m?.fileLastModified, m?.fileSize, m?.thumbnailId])
  })
  const sourceKey = clipFrameSourceKey(mediaId, mediaFilePath ?? '', revision)
  const { startSeconds, clipEndSeconds, sourceDurationSeconds } = clipStartFrameRange(
    clip, projectFps, mediaDuration, mediaFps,
  )
  const exactTimestamp = resolveClipStartTileTimestamp(startSeconds, sourceDurationSeconds, clipEndSeconds)
  const canUseExactNative =
    isVideo &&
    Boolean(mediaFilePath) &&
    typeof window !== 'undefined' &&
    Boolean(window.editorHost?.media?.extractFilmstrip)

  const [exactTile, setExactTile] = useState<{ key: string; url: string } | null>(null)
  const exactKey = `${sourceKey}:${exactTimestamp}`
  const exactUrl = exactTile?.key === exactKey ? exactTile.url : null

  useEffect(() => {
    if (!canUseExactNative || !mediaFilePath) return
    let cancelled = false
    void getExactClipStartFrameUrl(
      mediaId, mediaFilePath, startSeconds, sourceDurationSeconds, clipEndSeconds, revision,
    ).then(
      (url) => {
        if (!cancelled && url) {
          setExactTile({ key: exactKey, url })
        }
      },
    )
    return () => {
      cancelled = true
    }
  }, [canUseExactNative, mediaId, mediaFilePath, startSeconds, sourceDurationSeconds, clipEndSeconds, revision, exactKey])

  const useFallbackStrip = isVideo && !canUseExactNative
  const [resolved, setResolved] = useState<{ sourceKey: string; url: string } | null>(null)
  const blobUrl = resolved?.sourceKey === sourceKey ? resolved.url : null

  useEffect(() => {
    if (!useFallbackStrip || !mediaId || blobUrl) return
    let cancelled = false
    void resolveMediaUrl(mediaId)
      .then((url) => {
        if (!cancelled && url) setResolved({ sourceKey, url })
      })
      .catch(() => {
        /* extraction simply stays unavailable; poster fallback remains */
      })
    return () => {
      cancelled = true
    }
  }, [useFallbackStrip, mediaId, blobUrl, sourceKey])

  const startIndex = pickFallbackStartFrameIndex(
    startSeconds,
    clipEndSeconds,
    sourceDurationSeconds,
  )

  const targetFrameIndices = useMemo(() => [startIndex], [startIndex])
  const priorityWindow = useMemo(
    () => ({ startTime: startSeconds, endTime: startSeconds + 1 }),
    [startSeconds],
  )

  const { frames } = useFilmstrip({
    mediaId,
    blobUrl,
    duration: sourceDurationSeconds,
    isVisible: useFallbackStrip,
    enabled: useFallbackStrip,
    priorityWindow,
    targetFrameIndices,
  })

  return useMemo(() => {
    if (exactUrl) return exactUrl
    if (!useFallbackStrip || !blobUrl || !frames || frames.length === 0) return null
    let best: FilmstripFrame | null = null
    for (const frame of frames) {
      if (!best || Math.abs(frame.index - startIndex) < Math.abs(best.index - startIndex)) {
        best = frame
      }
    }
    return best?.url ?? null
  }, [exactUrl, useFallbackStrip, blobUrl, frames, startIndex])
}
