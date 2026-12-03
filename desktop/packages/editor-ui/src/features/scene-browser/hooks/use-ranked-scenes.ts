import { useEffect, useMemo, useState } from 'react'
import { createLogger } from '@/shared/logging/logger'
import { clipProvider, embeddingsProvider } from '../deps/analysis'
import { useMediaLibraryStore } from '../deps/media-library'
import { useSettingsStore } from '../deps/settings'
import { useSceneBrowserStore } from '../stores/scene-browser-store'
import {
  getEmbeddingsSnapshot,
  getImageEmbeddingsSnapshot,
  getPalettesSnapshot,
} from '../utils/embeddings-cache'
import { parseColorQuery } from '../utils/color-boost'
import { rankScenes, type RankableScene, type ScoredScene } from '../utils/rank'
import { semanticRank } from '../utils/semantic-rank'

const log = createLogger('SceneBrowser:RankedScenes')

export interface RankedScenesResult {
  scenes: ScoredScene[]
  totalScenes: number
  totalClips: number
  clipsWithCaptions: number
  reanalyzingMedia: Array<{ id: string; fileName: string }>
  activeMode: 'keyword' | 'semantic'
  isQuerying: boolean
  sceneTextIndexed: number
  sceneImageIndexed: number
  queryTextEmbedding: 'idle' | 'embedding' | 'ready'
  queryImageEmbedding: 'idle' | 'embedding' | 'ready'
}

export function useRankedScenes(): RankedScenesResult {
  const mediaItems = useMediaLibraryStore((s) => s.mediaItems)
  const taggingMediaIds = useMediaLibraryStore((s) => s.taggingMediaIds)
  const query = useSceneBrowserStore((s) => s.query)
  const scope = useSceneBrowserStore((s) => s.scope)
  const sortMode = useSceneBrowserStore((s) => s.sortMode)
  const reference = useSceneBrowserStore((s) => s.reference)
  const captionSearchMode = useSettingsStore((s) => s.captionSearchMode)
  const colorQuery = useMemo(() => parseColorQuery(query), [query])

  const [queryEmbedding, setQueryEmbedding] = useState<Float32Array | null>(null)
  const [queryImageEmbedding, setQueryImageEmbedding] = useState<Float32Array | null>(null)
  const [queryTextState, setQueryTextState] = useState<'idle' | 'embedding' | 'ready'>('idle')
  const [queryImageState, setQueryImageState] = useState<'idle' | 'embedding' | 'ready'>('idle')

  useEffect(() => {
    if (captionSearchMode !== 'semantic' || query.trim().length === 0) {
      setQueryEmbedding(null)
      setQueryTextState('idle')
      return
    }
    if (colorQuery.paletteOnly) {
      setQueryEmbedding(new Float32Array(0))
      setQueryTextState('ready')
      return
    }
    let cancelled = false
    setQueryTextState('embedding')
    void embeddingsProvider
      .embed(query.trim())
      .then((vector) => {
        if (cancelled) return
        setQueryEmbedding(vector)
        setQueryTextState('ready')
      })
      .catch((error) => {
        if (!cancelled) {
          log.warn('Query text embedding failed — falling back to keyword', { query, error })
          setQueryEmbedding(null)
          setQueryTextState('idle')
        }
      })
    return () => {
      cancelled = true
    }
  }, [captionSearchMode, query, colorQuery.paletteOnly])

  useEffect(() => {
    if (captionSearchMode !== 'semantic' || query.trim().length === 0 || colorQuery.paletteOnly) {
      setQueryImageEmbedding(null)
      setQueryImageState('idle')
      return
    }
    let cancelled = false
    setQueryImageState('embedding')
    void clipProvider
      .embedQueryForImages(query.trim())
      .then((vector) => {
        if (cancelled) return
        if (vector) {
          setQueryImageEmbedding(vector)
          setQueryImageState('ready')
        } else {
          setQueryImageState('idle')
        }
      })
      .catch((error) => {
        if (!cancelled) {
          log.warn('CLIP query embedding failed — skipping visual ranking', { query, error })
          setQueryImageEmbedding(null)
          setQueryImageState('idle')
        }
      })
    return () => {
      cancelled = true
    }
  }, [captionSearchMode, query, colorQuery.paletteOnly])

  return useMemo<RankedScenesResult>(() => {
    const allScenes: RankableScene[] = []
    const reanalyzingMedia: Array<{ id: string; fileName: string }> = []
    let clipsWithCaptions = 0

    for (const media of mediaItems) {
      if (scope && media.id !== scope) continue
      if (taggingMediaIds.has(media.id)) {
        if (media.aiCaptions && media.aiCaptions.length > 0) {
          reanalyzingMedia.push({ id: media.id, fileName: media.fileName })
        }
        continue
      }
      const captions = media.aiCaptions
      if (!captions || captions.length === 0) continue
      clipsWithCaptions += 1
      captions.forEach((caption, captionIndex) => {
        allScenes.push({
          id: `${media.id}:${captionIndex}`,
          mediaId: media.id,
          mediaFileName: media.fileName,
          timeSec: caption.timeSec,
          text: caption.text,
          thumbRelPath: caption.thumbRelPath,
          palette: caption.palette,
        })
      })
    }

    const isSemanticActive =
      captionSearchMode === 'semantic' && query.trim().length > 0 && queryEmbedding !== null

    const textEmbeddings = getEmbeddingsSnapshot()
    const imageEmbeddings = getImageEmbeddingsSnapshot()
    const paletteSnapshot = getPalettesSnapshot()

    let ranked
    if (reference) {
      ranked = semanticRank(new Float32Array(0), allScenes, textEmbeddings, {
        palettes: paletteSnapshot,
        referencePalette: reference.palette,
      })
    } else if (isSemanticActive) {
      ranked = semanticRank(queryEmbedding!, allScenes, textEmbeddings, {
        queryImageEmbedding,
        imageEmbeddings,
        query,
        palettes: paletteSnapshot,
      })
    } else {
      ranked = rankScenes(query, allScenes)
    }

    let sceneTextIndexed = 0
    let sceneImageIndexed = 0
    for (const scene of allScenes) {
      if (textEmbeddings.has(scene.id)) sceneTextIndexed += 1
      if (imageEmbeddings.has(scene.id)) sceneImageIndexed += 1
    }

    const hasRankingSignal = query.trim().length > 0 || !!reference
    if (!hasRankingSignal || sortMode === 'time' || sortMode === 'name') {
      ranked.sort((a, b) => {
        if (a.mediaFileName !== b.mediaFileName) {
          return a.mediaFileName.localeCompare(b.mediaFileName)
        }
        return a.timeSec - b.timeSec
      })
    }

    return {
      scenes: ranked,
      totalScenes: allScenes.length,
      totalClips: mediaItems.length,
      clipsWithCaptions,
      reanalyzingMedia,
      activeMode: isSemanticActive || reference ? 'semantic' : 'keyword',
      isQuerying: hasRankingSignal,
      sceneTextIndexed,
      sceneImageIndexed,
      queryTextEmbedding: queryTextState,
      queryImageEmbedding: queryImageState,
    }
  }, [
    mediaItems,
    taggingMediaIds,
    query,
    scope,
    sortMode,
    captionSearchMode,
    queryEmbedding,
    queryImageEmbedding,
    queryTextState,
    queryImageState,
    reference,
  ])
}
