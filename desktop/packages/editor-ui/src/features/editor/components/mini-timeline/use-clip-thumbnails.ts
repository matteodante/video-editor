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
  getExactClipStartFrameUrl,
  pickFallbackStartFrameIndex,
  resolveClipStartTileTimestamp,
} from './clip-start-frame-cache'
import type { MiniFilmTileClip } from './types'

export function useMediaPosterUrls(mediaIds: readonly string[]): Map<string, string> {
  const [posterUrls, setPosterUrls] = useState<Map<string, string>>(() => new Map())

  const thumbnailIds = useMediaLibraryStore(
    useShallow((s) => {
      const out: Record<string, string | undefined> = {}
      for (const id of mediaIds) {
        out[id] = s.mediaById[id]?.thumbnailId
      }
      return out
    }),
  )

  useEffect(() => {
    const missing = Object.entries(thumbnailIds)
      .filter(([id, thumbnailId]) => thumbnailId && !posterUrls.has(id))
      .map(([id]) => id)
    if (missing.length === 0) return

    let cancelled = false
    void importMediaLibraryService().then(async ({ mediaLibraryService }) => {
      if (cancelled) return
      const settled = await Promise.allSettled(
        missing.map(async (id) => [id, await mediaLibraryService.getThumbnailBlobUrl(id)] as const),
      )
      if (cancelled) return
      const entries = settled.flatMap((result) =>
        result.status === 'fulfilled' ? [result.value] : [],
      )
      setPosterUrls((prev) => {
        let changed = false
        const next = new Map(prev)
        for (const [id, url] of entries) {
          if (url && !next.has(id)) {
            next.set(id, url)
            changed = true
          }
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

  const sourceFps = clip.sourceFps > 0 ? clip.sourceFps : mediaFps > 0 ? mediaFps : 30
  const sourceDurationSeconds =
    mediaDuration > 0 ? mediaDuration : clip.sourceDurationFrames / sourceFps
  const sourceStartSeconds =
    mediaDuration > 0
      ? (clip.sourceStartFrames / Math.max(1, clip.sourceDurationFrames)) * mediaDuration
      : clip.sourceStartFrames / sourceFps
  const startSeconds = Math.max(
    0,
    sourceStartSeconds + clip.trimStartFrames / Math.max(1, projectFps),
  )
  const clipEndSeconds =
    startSeconds + clip.durationInFrames / Math.max(1, projectFps)
  const exactTimestamp = resolveClipStartTileTimestamp(startSeconds, sourceDurationSeconds)
  const canUseExactNative =
    isVideo &&
    Boolean(mediaFilePath) &&
    typeof window !== 'undefined' &&
    Boolean(window.editorHost?.media?.extractFilmstrip)

  const [exactTile, setExactTile] = useState<{ key: string; url: string } | null>(null)
  const exactKey = `${mediaId}:${Math.round(exactTimestamp * 1000)}`
  const exactUrl = exactTile?.key === exactKey ? exactTile.url : null

  useEffect(() => {
    if (!canUseExactNative || !mediaFilePath) return
    let cancelled = false
    void getExactClipStartFrameUrl(mediaId, mediaFilePath, startSeconds, sourceDurationSeconds).then(
      (url) => {
        if (!cancelled && url) {
          setExactTile({ key: exactKey, url })
        }
      },
    )
    return () => {
      cancelled = true
    }
  }, [canUseExactNative, mediaId, mediaFilePath, startSeconds, sourceDurationSeconds, exactKey])

  const useFallbackStrip = isVideo && !canUseExactNative
  const [resolved, setResolved] = useState<{ mediaId: string; url: string } | null>(null)
  const blobUrl = resolved?.mediaId === mediaId ? resolved.url : null

  useEffect(() => {
    if (!useFallbackStrip || !mediaId || blobUrl) return
    let cancelled = false
    void resolveMediaUrl(mediaId)
      .then((url) => {
        if (!cancelled && url) setResolved({ mediaId, url })
      })
      .catch(() => {
        /* extraction simply stays unavailable; poster fallback remains */
      })
    return () => {
      cancelled = true
    }
  }, [useFallbackStrip, mediaId, blobUrl])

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
    if (!frames || frames.length === 0) return null
    let best: FilmstripFrame | null = null
    for (const frame of frames) {
      if (!best || Math.abs(frame.index - startIndex) < Math.abs(best.index - startIndex)) {
        best = frame
      }
    }
    return best?.url ?? null
  }, [exactUrl, frames, startIndex])
}
